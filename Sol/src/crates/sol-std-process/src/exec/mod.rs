use async_process::Child;

use mlua::prelude::*;

use sol_utils::TableBuilder;

use super::options::ProcessSpawnOptionsStdioKind;

mod tee_writer;
mod wait_for_child;

use self::wait_for_child::wait_for_child;

pub async fn exec(
    lua: Lua,
    mut child: Child,
    stdin: Option<Vec<u8>>,
    stdout: ProcessSpawnOptionsStdioKind,
    stderr: ProcessSpawnOptionsStdioKind,
) -> LuaResult<LuaTable> {
    // Take stdin unconditionally: with no data the write future drops the
    // handle right away (EOF), and with data it is written while stdout and
    // stderr are drained - writing it first deadlocks a child that fills
    // its output pipe before it reads all of its input.
    let stdin = child.stdin.take().zip(stdin);

    let res = wait_for_child(child, stdin, stdout, stderr).await?;

    /*
        NOTE: If an exit code was not given by the child process,
        we default to 1 if it yielded any error output, otherwise 0

        An exit code may be missing if the process was terminated by
        some external signal, which is the only time we use this default
    */
    let code = res
        .status
        .code()
        .unwrap_or(i32::from(!res.stderr.is_empty()));

    // Construct and return a readonly lua table with results
    let stdout = lua.create_string(&res.stdout)?;
    let stderr = lua.create_string(&res.stderr)?;
    TableBuilder::new(lua)?
        .with_value("ok", code == 0)?
        .with_value("code", code)?
        .with_value("stdout", stdout)?
        .with_value("stderr", stderr)?
        .build_readonly()
}
