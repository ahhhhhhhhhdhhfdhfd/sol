#![allow(clippy::cargo_common_metadata)]

use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use mlua::prelude::*;

const TYPEDEFS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/types.d.luau"));

/// Returns a string containing type definitions for the `archive` library.
#[must_use]
pub fn typedefs() -> String {
    TYPEDEFS.to_string()
}

/// Creates the `archive` standard library module.
///
/// # Errors
///
/// Errors when out of memory.
pub fn module(lua: Lua) -> LuaResult<LuaTable> {
    let t = lua.create_table()?;
    t.set("version", "sol-archive")?;
    t.set("open", lua.create_function(lua_archive_open)?)?;
    t.set("create", lua.create_function(lua_archive_create)?)?;
    t.set("zip", lua.create_function(lua_archive_zip)?)?;
    t.set("unzip", lua.create_function(lua_archive_unzip)?)?;
    Ok(t)
}

// ---------------------------------------------------------------------------
// Lua entry points
// ---------------------------------------------------------------------------

fn lua_archive_open(lua: &Lua, path: String) -> LuaResult<LuaAnyUserData> {
    lua.create_userdata(Archive::open(&path)?)
}

fn lua_archive_create(lua: &Lua, (path, format): (String, String)) -> LuaResult<LuaAnyUserData> {
    lua.create_userdata(ArchiveWriter::new(path, &format)?)
}

fn lua_archive_zip(lua: &Lua, input: LuaValue) -> LuaResult<LuaString> {
    let entries = write_entries_from_lua(input)?;
    let bytes = write_zip(&entries).map_err(LuaError::RuntimeError)?;
    lua.create_string(bytes)
}

fn lua_archive_unzip(lua: &Lua, bytes: LuaValue) -> LuaResult<LuaValue> {
    let data = bytes_from_lua(bytes)?;
    let entries = load_zip(&data).map_err(LuaError::RuntimeError)?;
    let files: Vec<&Entry> = entries.iter().filter(|entry| !entry.is_dir).collect();
    if let [only] = files.as_slice() {
        return Ok(LuaValue::String(lua.create_string(&only.data)?));
    }
    let table = lua.create_table_with_capacity(files.len(), 0)?;
    for (index, entry) in files.iter().enumerate() {
        table.set(index + 1, lua.create_string(&entry.data)?)?;
        table.set(entry.name.as_str(), lua.create_string(&entry.data)?)?;
    }
    Ok(LuaValue::Table(table))
}

fn bytes_from_lua(value: LuaValue) -> LuaResult<Vec<u8>> {
    match value {
        LuaValue::String(string) => Ok(string.as_bytes().to_vec()),
        LuaValue::Buffer(buffer) => Ok(buffer.to_vec()),
        other => Err(LuaError::RuntimeError(format!(
            "expected a string or buffer, got {}",
            other.type_name()
        ))),
    }
}

fn write_entries_from_lua(value: LuaValue) -> LuaResult<Vec<WriteEntry>> {
    match value {
        LuaValue::Table(table) => {
            let mut entries = Vec::new();
            for pair in table.pairs::<LuaValue, LuaValue>() {
                let (key, value) = pair?;
                let name = match key {
                    LuaValue::String(string) => string.to_string_lossy(),
                    other => {
                        return Err(LuaError::RuntimeError(format!(
                            "expected entry names to be strings, got {}",
                            other.type_name()
                        )));
                    }
                };
                if name.ends_with('/') || name.ends_with('\\') {
                    entries.push(WriteEntry {
                        name,
                        is_dir: true,
                        data: Vec::new(),
                    });
                } else {
                    entries.push(WriteEntry {
                        name,
                        is_dir: false,
                        data: bytes_from_lua(value)?,
                    });
                }
            }
            entries.sort_by(|left, right| left.name.cmp(&right.name));
            Ok(entries)
        }
        LuaValue::String(string) => Ok(vec![WriteEntry {
            name: "data".to_string(),
            is_dir: false,
            data: string.as_bytes().to_vec(),
        }]),
        LuaValue::Buffer(buffer) => Ok(vec![WriteEntry {
            name: "data".to_string(),
            is_dir: false,
            data: buffer.to_vec(),
        }]),
        other => Err(LuaError::RuntimeError(format!(
            "expected a table of entries, a string or a buffer, got {}",
            other.type_name()
        ))),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> LuaResult<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| LuaError::RuntimeError("archive state lock is poisoned".to_string()))
}

// ---------------------------------------------------------------------------
// Archive reader
// ---------------------------------------------------------------------------

struct Archive {
    state: Mutex<ArchiveState>,
}

struct ArchiveState {
    entries: Vec<Entry>,
    closed: bool,
}

impl Archive {
    fn open(path: &str) -> LuaResult<Self> {
        let bytes = fs::read(path).map_err(|err| {
            LuaError::RuntimeError(format!("failed to open archive '{path}': {err}"))
        })?;
        let entries = load_entries(&bytes).map_err(|err| {
            LuaError::RuntimeError(format!("failed to open archive '{path}': {err}"))
        })?;
        Ok(Self {
            state: Mutex::new(ArchiveState {
                entries,
                closed: false,
            }),
        })
    }

    fn list(&self, lua: &Lua) -> LuaResult<LuaTable> {
        let state = lock(&self.state)?;
        let entries = open_entries(&state)?;
        let table = lua.create_table_with_capacity(entries.len(), 0)?;
        for (index, entry) in entries.iter().enumerate() {
            let item = lua.create_table_with_capacity(0, 3)?;
            item.set("name", entry.name.as_str())?;
            item.set("size", entry.size)?;
            item.set("isDir", entry.is_dir)?;
            table.set(index + 1, item)?;
        }
        Ok(table)
    }

    fn read(&self, lua: &Lua, name: String) -> LuaResult<LuaValue> {
        let state = lock(&self.state)?;
        let entries = open_entries(&state)?;
        let entry = find_entry(entries, &name)?;
        if entry.is_dir {
            return Err(LuaError::RuntimeError(format!(
                "archive entry '{}' is a directory",
                entry.name
            )));
        }
        Ok(LuaValue::Buffer(lua.create_buffer(&entry.data)?))
    }

    fn extract(&self, name: String, destination: String) -> LuaResult<()> {
        let state = lock(&self.state)?;
        let entries = open_entries(&state)?;
        let entry = find_entry(entries, &name)?;
        extract_entry(entry, Path::new(&destination)).map_err(LuaError::RuntimeError)
    }

    fn extract_all(&self, destination: String) -> LuaResult<()> {
        let state = lock(&self.state)?;
        let entries = open_entries(&state)?;
        extract_all(entries, Path::new(&destination)).map_err(LuaError::RuntimeError)
    }

    fn close(&self) -> LuaResult<()> {
        let mut state = lock(&self.state)?;
        state.closed = true;
        state.entries.clear();
        Ok(())
    }
}

fn open_entries(state: &ArchiveState) -> LuaResult<&[Entry]> {
    if state.closed {
        return Err(LuaError::RuntimeError("archive is closed".to_string()));
    }
    Ok(&state.entries)
}

fn find_entry<'a>(entries: &'a [Entry], name: &str) -> LuaResult<&'a Entry> {
    let wanted = normalize_name(name);
    entries
        .iter()
        .find(|entry| normalize_name(&entry.name) == wanted)
        .ok_or_else(|| LuaError::RuntimeError(format!("archive entry '{name}' not found")))
}

fn normalize_name(name: &str) -> String {
    name.replace('\\', "/").trim_end_matches('/').to_string()
}

impl LuaUserData for Archive {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("list", |lua, this, ()| this.list(lua));
        methods.add_method("read", |lua, this, name: String| this.read(lua, name));
        methods.add_method(
            "extract",
            |_, this, (name, destination): (String, String)| this.extract(name, destination),
        );
        methods.add_method("extractAll", |_, this, destination: String| {
            this.extract_all(destination)
        });
        methods.add_method("close", |_, this, ()| this.close());
    }
}

// ---------------------------------------------------------------------------
// Archive writer
// ---------------------------------------------------------------------------

struct ArchiveWriter {
    state: Mutex<WriterState>,
}

struct WriterState {
    path: PathBuf,
    format: ArchiveFormat,
    entries: Vec<WriteEntry>,
    finished: bool,
}

impl ArchiveWriter {
    fn new(path: String, format: &str) -> LuaResult<Self> {
        let format = ArchiveFormat::from_name(format)?;
        Ok(Self {
            state: Mutex::new(WriterState {
                path: PathBuf::from(path),
                format,
                entries: Vec::new(),
                finished: false,
            }),
        })
    }

    fn add(&self, name: String, data: LuaValue) -> LuaResult<()> {
        let data = bytes_from_lua(data)?;
        let mut state = lock(&self.state)?;
        writable(&state)?;
        state.entries.push(WriteEntry {
            name,
            is_dir: false,
            data,
        });
        Ok(())
    }

    fn add_dir(&self, name: String) -> LuaResult<()> {
        let mut state = lock(&self.state)?;
        writable(&state)?;
        state.entries.push(WriteEntry {
            name,
            is_dir: true,
            data: Vec::new(),
        });
        Ok(())
    }

    fn add_file(&self, name: String, local_path: String) -> LuaResult<()> {
        let data = fs::read(&local_path).map_err(|err| {
            LuaError::RuntimeError(format!("failed to read file '{local_path}': {err}"))
        })?;
        let mut state = lock(&self.state)?;
        writable(&state)?;
        state.entries.push(WriteEntry {
            name,
            is_dir: false,
            data,
        });
        Ok(())
    }

    fn finish(&self) -> LuaResult<()> {
        let mut state = lock(&self.state)?;
        if state.finished {
            return Ok(());
        }
        let bytes = write_archive(state.format, &state.entries).map_err(LuaError::RuntimeError)?;
        fs::write(&state.path, bytes).map_err(|err| {
            LuaError::RuntimeError(format!(
                "failed to write archive '{}': {err}",
                state.path.display()
            ))
        })?;
        state.finished = true;
        Ok(())
    }
}

fn writable(state: &WriterState) -> LuaResult<()> {
    if state.finished {
        return Err(LuaError::RuntimeError(
            "archive writer is already finished".to_string(),
        ));
    }
    Ok(())
}

impl LuaUserData for ArchiveWriter {
    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("add", |_, this, (name, data): (String, LuaValue)| {
            this.add(name, data)
        });
        methods.add_method("addDir", |_, this, name: String| this.add_dir(name));
        methods.add_method("addFile", |_, this, (name, path): (String, String)| {
            this.add_file(name, path)
        });
        methods.add_method("finish", |_, this, ()| this.finish());
    }
}

// ---------------------------------------------------------------------------
// Formats
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
}

impl ArchiveFormat {
    fn from_name(name: &str) -> LuaResult<Self> {
        match name.to_ascii_lowercase().as_str() {
            "zip" => Ok(Self::Zip),
            "tar" => Ok(Self::Tar),
            "tar.gz" | "tgz" => Ok(Self::TarGz),
            _ => Err(LuaError::RuntimeError(format!(
                "unsupported archive format '{name}' (expected \"zip\", \"tar\" or \"tar.gz\")"
            ))),
        }
    }

    fn detect(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"PK") {
            return Some(Self::Zip);
        }
        if bytes.starts_with(&[0x1f, 0x8b]) {
            return Some(Self::TarGz);
        }
        if bytes.len() >= 262 && &bytes[257..262] == b"ustar" {
            return Some(Self::Tar);
        }
        None
    }
}

// ---------------------------------------------------------------------------
// In-memory entries
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    size: u64,
    is_dir: bool,
    data: Vec<u8>,
}

impl Entry {
    fn new(name: &str, is_dir: bool, data: Vec<u8>) -> Self {
        let name = name.replace('\\', "/");
        Self {
            name,
            size: data.len() as u64,
            is_dir,
            data,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WriteEntry {
    name: String,
    is_dir: bool,
    data: Vec<u8>,
}

fn load_entries(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    match ArchiveFormat::detect(bytes) {
        Some(ArchiveFormat::Zip) => load_zip(bytes),
        Some(ArchiveFormat::Tar) => load_tar(Cursor::new(bytes)),
        Some(ArchiveFormat::TarGz) => {
            let mut decoder = flate2::read::GzDecoder::new(Cursor::new(bytes));
            let mut raw = Vec::new();
            decoder
                .read_to_end(&mut raw)
                .map_err(|err| format!("failed to decompress gzip data: {err}"))?;
            load_tar(Cursor::new(raw))
        }
        None => {
            Err("unrecognized archive format (expected zip, tar or tar.gz magic bytes)".to_string())
        }
    }
}

fn load_zip(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|err| format!("failed to read zip archive: {err}"))?;
    let mut entries = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|err| format!("failed to read zip entry {index}: {err}"))?;
        let raw_name = file.name_raw().to_vec();
        let name = match file.name() {
            Ok(name) => name.into_owned(),
            Err(_) => String::from_utf8_lossy(&raw_name).into_owned(),
        };
        let is_dir = file.is_dir();
        if !is_dir && file.is_symlink() {
            continue;
        }
        let mut data = Vec::new();
        if !is_dir {
            file.read_to_end(&mut data)
                .map_err(|err| format!("failed to read zip entry '{name}': {err}"))?;
        }
        entries.push(Entry::new(&name, is_dir, data));
    }
    Ok(entries)
}

fn load_tar<R: Read>(reader: R) -> Result<Vec<Entry>, String> {
    let mut archive = tar::Archive::new(reader);
    let iter = archive
        .entries()
        .map_err(|err| format!("failed to read tar archive: {err}"))?;
    let mut entries = Vec::new();
    for item in iter {
        let mut item = item.map_err(|err| format!("failed to read tar entry: {err}"))?;
        let name = item
            .path()
            .map_err(|err| format!("failed to read tar entry path: {err}"))?
            .to_string_lossy()
            .into_owned();
        let entry_type = item.header().entry_type();
        let is_dir = entry_type.is_dir();
        let mut data = Vec::new();
        if !is_dir {
            item.read_to_end(&mut data)
                .map_err(|err| format!("failed to read tar entry '{name}': {err}"))?;
        }
        if !is_dir && !entry_type.is_file() {
            continue;
        }
        entries.push(Entry::new(&name, is_dir, data));
    }
    Ok(entries)
}

fn write_archive(format: ArchiveFormat, entries: &[WriteEntry]) -> Result<Vec<u8>, String> {
    match format {
        ArchiveFormat::Zip => write_zip(entries),
        ArchiveFormat::Tar => write_tar(Vec::new(), entries),
        ArchiveFormat::TarGz => {
            let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            let encoder = write_tar(encoder, entries)?;
            encoder
                .finish()
                .map_err(|err| format!("failed to finish gzip stream: {err}"))
        }
    }
}

fn write_zip(entries: &[WriteEntry]) -> Result<Vec<u8>, String> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for entry in entries {
        let name = archive_name(&entry.name);
        if entry.is_dir {
            writer.add_directory(name, options).map_err(|err| {
                format!(
                    "failed to add directory '{}' to zip archive: {err}",
                    entry.name
                )
            })?;
        } else {
            writer
                .start_file(name, options)
                .map_err(|err| format!("failed to add '{}' to zip archive: {err}", entry.name))?;
            writer
                .write_all(&entry.data)
                .map_err(|err| format!("failed to write '{}' to zip archive: {err}", entry.name))?;
        }
    }
    let cursor = writer
        .finish()
        .map_err(|err| format!("failed to finish zip archive: {err}"))?;
    Ok(cursor.into_inner())
}

fn write_tar<W: Write>(writer: W, entries: &[WriteEntry]) -> Result<W, String> {
    let mut builder = tar::Builder::new(writer);
    for entry in entries {
        let name = archive_name(&entry.name);
        let mut header = tar::Header::new_gnu();
        header.set_mtime(0);
        if entry.is_dir {
            header.set_entry_type(tar::EntryType::Directory);
            header.set_mode(0o755);
            header.set_size(0);
            builder
                .append_data(&mut header, dir_archive_name(&name), std::io::empty())
                .map_err(|err| {
                    format!(
                        "failed to add directory '{}' to tar archive: {err}",
                        entry.name
                    )
                })?;
        } else {
            header.set_entry_type(tar::EntryType::Regular);
            header.set_mode(0o644);
            header.set_size(entry.data.len() as u64);
            builder
                .append_data(&mut header, name, entry.data.as_slice())
                .map_err(|err| format!("failed to add '{}' to tar archive: {err}", entry.name))?;
        }
    }
    builder
        .into_inner()
        .map_err(|err| format!("failed to finish tar archive: {err}"))
}

fn archive_name(name: &str) -> String {
    name.replace('\\', "/")
}

fn dir_archive_name(name: &str) -> String {
    if name.ends_with('/') || name.ends_with('\\') {
        name.to_string()
    } else {
        format!("{name}/")
    }
}

// ---------------------------------------------------------------------------
// Extraction
// ---------------------------------------------------------------------------

fn safe_entry_path(name: &str) -> Result<PathBuf, String> {
    let unsafe_entry = || format!("unsafe archive entry '{name}'");
    if name.is_empty() || name.contains('\0') {
        return Err(unsafe_entry());
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(unsafe_entry());
    }
    if name.len() >= 2 && name.as_bytes()[1] == b':' {
        return Err(unsafe_entry());
    }
    let mut relative = PathBuf::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return Err(unsafe_entry()),
            other => relative.push(other),
        }
    }
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(unsafe_entry());
    }
    Ok(relative)
}

fn extract_entry(entry: &Entry, destination: &Path) -> Result<(), String> {
    if entry.is_dir {
        fs::create_dir_all(destination).map_err(|err| {
            format!(
                "failed to create directory '{}': {err}",
                destination.display()
            )
        })
    } else {
        if let Some(parent) = destination.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|err| {
                format!("failed to create directory '{}': {err}", parent.display())
            })?;
        }
        fs::write(destination, &entry.data)
            .map_err(|err| format!("failed to write '{}': {err}", destination.display()))
    }
}

fn extract_all(entries: &[Entry], destination: &Path) -> Result<(), String> {
    let mut planned = Vec::with_capacity(entries.len());
    for entry in entries {
        planned.push((safe_entry_path(&entry.name)?, entry));
    }
    fs::create_dir_all(destination).map_err(|err| {
        format!(
            "failed to create directory '{}': {err}",
            destination.display()
        )
    })?;
    for (relative, entry) in planned {
        extract_entry(entry, &destination.join(relative))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entries() -> Vec<WriteEntry> {
        vec![
            WriteEntry {
                name: "hello.txt".to_string(),
                is_dir: false,
                data: b"hello world".to_vec(),
            },
            WriteEntry {
                name: "nested".to_string(),
                is_dir: true,
                data: Vec::new(),
            },
            WriteEntry {
                name: "nested/data.bin".to_string(),
                is_dir: false,
                data: vec![0, 1, 2, 255],
            },
        ]
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let unique = format!(
            "sol_archive_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        );
        let dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn assert_sample(entries: &[Entry]) {
        assert_eq!(entries.len(), 3);
        let hello = entries
            .iter()
            .find(|entry| entry.name == "hello.txt")
            .unwrap();
        assert_eq!(hello.data, b"hello world".to_vec());
        assert_eq!(hello.size, 11);
        assert!(!hello.is_dir);
        let nested = entries
            .iter()
            .find(|entry| entry.name == "nested/")
            .unwrap();
        assert!(nested.is_dir);
        let bin = entries
            .iter()
            .find(|entry| entry.name == "nested/data.bin")
            .unwrap();
        assert_eq!(bin.data, vec![0, 1, 2, 255]);
    }

    #[test]
    fn zip_roundtrip_in_memory() {
        let entries = sample_entries();
        let bytes = write_zip(&entries).unwrap();
        assert_eq!(ArchiveFormat::detect(&bytes), Some(ArchiveFormat::Zip));
        let loaded = load_entries(&bytes).unwrap();
        assert_sample(&loaded);
    }

    #[test]
    fn tar_roundtrip_in_memory() {
        let entries = sample_entries();
        let bytes = write_archive(ArchiveFormat::Tar, &entries).unwrap();
        assert_eq!(ArchiveFormat::detect(&bytes), Some(ArchiveFormat::Tar));
        let loaded = load_entries(&bytes).unwrap();
        assert_sample(&loaded);
    }

    #[test]
    fn tar_gz_roundtrip_in_memory() {
        let entries = sample_entries();
        let bytes = write_archive(ArchiveFormat::TarGz, &entries).unwrap();
        assert_eq!(ArchiveFormat::detect(&bytes), Some(ArchiveFormat::TarGz));
        let loaded = load_entries(&bytes).unwrap();
        assert_sample(&loaded);
    }

    #[test]
    fn rejects_unknown_magic() {
        assert!(load_entries(b"definitely not an archive").is_err());
    }

    #[test]
    fn rejects_unsafe_entry_names() {
        for name in [
            "../evil.txt",
            "/etc/passwd",
            "C:\\windows\\evil",
            "..\\evil",
            "a/../../b",
            "a/../b",
            "",
            ".",
        ] {
            assert!(safe_entry_path(name).is_err(), "{name} should be rejected");
        }
        for name in ["ok.txt", "nested/ok.txt", "./ok.txt", "nested\\ok.txt"] {
            assert!(safe_entry_path(name).is_ok(), "{name} should be accepted");
        }
    }

    #[test]
    fn extract_all_rejects_unsafe_entries_before_writing() {
        let root = scratch_dir("unsafe");
        let destination = root.join("out");
        let entries = vec![
            Entry::new("ok.txt", false, b"ok".to_vec()),
            Entry::new("../escape.txt", false, b"bad".to_vec()),
        ];
        let error = extract_all(&entries, &destination).unwrap_err();
        assert_eq!(error, "unsafe archive entry '../escape.txt'");
        assert!(!root.join("escape.txt").exists());
        assert!(!destination.join("ok.txt").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn extract_all_writes_nested_entries() {
        let root = scratch_dir("extract");
        let destination = root.join("out");
        let entries = load_entries(&write_zip(&sample_entries()).unwrap()).unwrap();
        extract_all(&entries, &destination).unwrap();
        assert_eq!(
            fs::read(destination.join("hello.txt")).unwrap(),
            b"hello world".to_vec()
        );
        assert_eq!(
            fs::read(destination.join("nested/data.bin")).unwrap(),
            vec![0, 1, 2, 255]
        );
        assert!(destination.join("nested").is_dir());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn names_are_normalized_for_lookup() {
        assert_eq!(normalize_name("dir\\file.txt"), "dir/file.txt");
        assert_eq!(normalize_name("dir/"), "dir");
    }
}
