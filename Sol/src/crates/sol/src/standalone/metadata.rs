use std::{env, path::PathBuf, sync::LazyLock};

use anyhow::{Result, bail};
use async_fs as fs;
use mlua::prelude::LuaCompiler;

pub static CURRENT_EXE: LazyLock<PathBuf> =
    LazyLock::new(|| env::current_exe().expect("failed to get current exe"));
const MAGIC: &[u8; 8] = b"cr3sc3nt";

/*
    TODO: Right now all we do is append the bytecode to the end
    of the binary, but we will need a more flexible solution in
    the future to store many files as well as their metadata.

    The best solution here is most likely to use a well-supported
    and rust-native binary serialization format with a stable
    specification, one that also supports byte arrays well without
    overhead, so the best solution seems to currently be Postcard:

    https://github.com/jamesmunns/postcard
    https://crates.io/crates/postcard
*/

/**
    Metadata for a standalone Sol executable. Can be used to
    discover and load the bytecode contained in a standalone binary.
*/
#[derive(Debug, Clone)]
pub struct Metadata {
    pub bytecode: Vec<u8>,
}

impl Metadata {
    /**
        Returns whether or not the currently executing Sol binary
        is a standalone binary, and if so, the bytes of the binary.
    */
    pub fn check_env() -> (bool, Vec<u8>) {
        // Fast path: read only the trailing metadata window (8-byte size +
        // 8-byte magic) instead of the whole executable on every startup.
        // The full read only happens for actual standalone binaries.
        //
        // Plain `std::fs` on purpose: this runs before any async work, and
        // `async_fs` would dispatch each of the four tiny operations
        // through the blocking thread pool (spawning its worker threads)
        // just to read 16 bytes.
        use std::io::{Read, Seek, SeekFrom};

        let Ok(mut file) = std::fs::File::open(&*CURRENT_EXE) else {
            return (false, Vec::new());
        };
        let Ok(meta) = file.metadata() else {
            return (false, Vec::new());
        };
        let len = meta.len();
        if len < 16 {
            return (false, Vec::new());
        }
        if file.seek(SeekFrom::Start(len - 16)).is_err() {
            return (false, Vec::new());
        }
        let mut tail = [0u8; 16];
        if file.read_exact(&mut tail).is_err() || !tail.ends_with(MAGIC) {
            return (false, Vec::new());
        }
        // Standalone binary: read the full file (bytecode extraction needs it).
        let contents = std::fs::read(&*CURRENT_EXE).unwrap_or_default();
        (true, contents)
    }

    /**
        Creates a patched standalone binary from the given script contents.
    */
    pub async fn create_env_patched_bin(
        base_exe_path: PathBuf,
        script_contents: impl Into<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let compiler = LuaCompiler::new()
            .set_optimization_level(2)
            .set_coverage_level(0)
            .set_debug_level(1);

        let contents = script_contents.into();
        let bytecode = compiler.compile(sol_utils::script_source(&contents))?;
        let mut patched_bin = fs::read(base_exe_path).await?;

        // Append the bytecode / metadata to the end
        let meta = Self { bytecode };
        patched_bin.extend_from_slice(&meta.to_bytes());

        Ok(patched_bin)
    }

    /**
        Tries to read a standalone binary from the given bytes.
    */
    pub fn from_bytes(bytes: impl AsRef<[u8]>) -> Result<Self> {
        let bytes = bytes.as_ref();
        if bytes.len() < 16 || !bytes.ends_with(MAGIC) {
            bail!("not a standalone binary")
        }

        // Extract bytecode size
        let bytecode_size_bytes = &bytes[bytes.len() - 16..bytes.len() - 8];
        let bytecode_size =
            usize::try_from(u64::from_be_bytes(bytecode_size_bytes.try_into().unwrap()))?;

        // Extract bytecode
        let bytecode = bytes[bytes.len() - 16 - bytecode_size..].to_vec();

        Ok(Self { bytecode })
    }

    /**
        Writes the metadata chunk to a byte vector, to later bet read using `from_bytes`.
    */
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&self.bytecode);
        bytes.extend_from_slice(&(self.bytecode.len() as u64).to_be_bytes());
        bytes.extend_from_slice(MAGIC);
        bytes
    }
}
