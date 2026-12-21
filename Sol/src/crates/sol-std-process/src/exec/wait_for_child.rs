use std::{
    io::{stderr, stdout},
    process::ExitStatus,
};

use mlua::prelude::*;

use async_process::{Child, ChildStdin};
use blocking::Unblock;
use futures_lite::{io, prelude::*};
use futures_util::try_join;

use super::tee_writer::AsyncTeeWriter;
use crate::options::ProcessSpawnOptionsStdioKind;

#[derive(Debug, Clone)]
pub(super) struct WaitForChildResult {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

async fn read_with_stdio_kind<R, W>(
    read_from: Option<R>,
    kind: ProcessSpawnOptionsStdioKind,
    mut tee_to: W,
) -> LuaResult<Vec<u8>>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    Ok(match kind {
        ProcessSpawnOptionsStdioKind::None | ProcessSpawnOptionsStdioKind::Forward => Vec::new(),
        ProcessSpawnOptionsStdioKind::Default => {
            let mut read_from =
                read_from.expect("read_from must be Some when stdio kind is Default");

            let mut buffer = Vec::new();

            io::copy(&mut read_from, &mut buffer).await.into_lua_err()?;

            buffer
        }
        ProcessSpawnOptionsStdioKind::Inherit => {
            let mut read_from =
                read_from.expect("read_from must be Some when stdio kind is Inherit");

            let mut tee = AsyncTeeWriter::new(&mut tee_to);

            io::copy(&mut read_from, &mut tee).await.into_lua_err()?;

            tee.into_vec()
        }
    })
}

/// Writes the buffered stdin, if any, concurrently with the output drains.
/// The handle is dropped when this future completes, closing the pipe so
/// the child sees EOF.
async fn write_stdin(stdin: Option<(ChildStdin, Vec<u8>)>) -> LuaResult<()> {
    if let Some((mut stdin, data)) = stdin {
        stdin.write_all(&data).await.into_lua_err()?;
    }
    Ok(())
}

pub(super) async fn wait_for_child(
    mut child: Child,
    stdin: Option<(ChildStdin, Vec<u8>)>,
    stdout_kind: ProcessSpawnOptionsStdioKind,
    stderr_kind: ProcessSpawnOptionsStdioKind,
) -> LuaResult<WaitForChildResult> {
    let stdout_opt = child.stdout.take();
    let stderr_opt = child.stderr.take();

    let (status, stdout, stderr, ()) = try_join!(
        async { child.status().await.into_lua_err() },
        read_with_stdio_kind(stdout_opt, stdout_kind, Unblock::new(stdout())),
        read_with_stdio_kind(stderr_opt, stderr_kind, Unblock::new(stderr())),
        write_stdin(stdin)
    )?;

    Ok(WaitForChildResult {
        status,
        stdout,
        stderr,
    })
}
