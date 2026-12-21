use std::{
    collections::HashMap,
    env::{self},
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use async_process::Command;
#[cfg(windows)]
use async_process::windows::CommandExt as _;
use directories::UserDirs;
use sol_utils::process::ProcessArgs;
use mlua::prelude::*;

use crate::env::EnvEdits;

mod kind;
mod stdio;

pub(super) use kind::*;
pub(super) use stdio::*;

/// Resolves a path that may start with `~` and must point at a directory.
pub(super) fn resolve_existing_dir(raw: &str, what: &str) -> LuaResult<PathBuf> {
    let mut path = PathBuf::from(raw);
    if let Ok(stripped) = path.strip_prefix("~") {
        let user_dirs = UserDirs::new().ok_or_else(|| {
            LuaError::runtime(format!(
                "Invalid value for {what} - failed to get home directory"
            ))
        })?;
        path = user_dirs.home_dir().join(stripped);
    }
    if !path.is_dir() {
        return Err(LuaError::runtime(format!(
            "Invalid value for {what} - path does not exist or is not a directory"
        )));
    }
    Ok(path)
}

/**
    Options shared by `process.exec` and `process.create`.

    * `cwd` - working directory for the child (`~` is expanded)
    * `env` - environment variables to set on top of the inherited ones
    * `env_clear` - start from an empty environment instead of inheriting
    * `env_remove` - inherited variable names to remove (string or array)
    * `shell` - `true` for the platform default shell, or a shell program
      name; the command and its arguments are concatenated into one line
      and passed with `-c` (`/c` for `cmd` on Windows)
    * `stdio` - stdin/stdout/stderr handling, see [`ProcessSpawnOptionsStdio`]
    * `detached` - Windows only: start with `DETACHED_PROCESS` and
      `CREATE_NEW_PROCESS_GROUP`
    * `creation_flags` - Windows only: extra `CreateProcess` flags, OR-ed
      with the flags set by `detached`
*/
#[derive(Debug, Clone, Default)]
pub(super) struct ProcessSpawnOptions {
    pub cwd: Option<PathBuf>,
    pub envs: HashMap<String, String>,
    pub env_clear: bool,
    pub env_remove: Vec<String>,
    pub shell: Option<String>,
    pub stdio: ProcessSpawnOptionsStdio,
    pub detached: bool,
    pub creation_flags: Option<u32>,
}

impl FromLua for ProcessSpawnOptions {
    fn from_lua(value: LuaValue, _: &Lua) -> LuaResult<Self> {
        let mut this = Self::default();
        let value = match value {
            LuaValue::Nil => return Ok(this),
            LuaValue::Table(t) => t,
            _ => {
                return Err(LuaError::FromLuaConversionError {
                    from: value.type_name(),
                    to: "ProcessSpawnOptions".to_string(),
                    message: Some(format!(
                        "Invalid spawn options - expected table, got {}",
                        value.type_name()
                    )),
                });
            }
        };

        /*
            If we got a working directory to use:

            1. Substitute leading tilde (~) for the users home dir
            2. Make sure it exists and is a directory
        */
        match value.get("cwd")? {
            LuaValue::Nil => {}
            LuaValue::String(s) => {
                let raw = s.to_str()?;
                this.cwd = Some(resolve_existing_dir(&raw, "option 'cwd'")?);
            }
            value => {
                return Err(LuaError::RuntimeError(format!(
                    "Invalid type for option 'cwd' - expected string, got '{}'",
                    value.type_name()
                )));
            }
        }

        /*
            If we got environment variables, make sure they are strings
        */
        match value.get("env")? {
            LuaValue::Nil => {}
            LuaValue::Table(e) => {
                for pair in e.pairs::<String, String>() {
                    let (k, v) = pair.context("Environment variables must be strings")?;
                    this.envs.insert(k, v);
                }
            }
            value => {
                return Err(LuaError::RuntimeError(format!(
                    "Invalid type for option 'env' - expected table, got '{}'",
                    value.type_name()
                )));
            }
        }

        /*
            Environment clearing and removal, applied before `env`
        */
        match value.get("env_clear")? {
            LuaValue::Nil => {}
            LuaValue::Boolean(clear) => this.env_clear = clear,
            value => {
                return Err(LuaError::RuntimeError(format!(
                    "Invalid type for option 'env_clear' - expected boolean, got '{}'",
                    value.type_name()
                )));
            }
        }
        match value.get("env_remove")? {
            LuaValue::Nil => {}
            LuaValue::String(s) => this.env_remove.push(s.to_str()?.to_string()),
            LuaValue::Table(t) => {
                for key in t.sequence_values::<String>() {
                    this.env_remove.push(key?);
                }
            }
            value => {
                return Err(LuaError::RuntimeError(format!(
                    "Invalid type for option 'env_remove' - expected string or table, got '{}'",
                    value.type_name()
                )));
            }
        }

        /*
            If we got a shell to use:

            1. When given as a string, use that literally
            2. When set to true, use a default shell for the platform
        */
        match value.get("shell")? {
            LuaValue::Nil => {}
            LuaValue::String(s) => this.shell = Some(s.to_string_lossy()),
            LuaValue::Boolean(true) => {
                this.shell = match env::consts::FAMILY {
                    "unix" => Some("/bin/sh".to_string()),
                    "windows" => Some("powershell".to_string()),
                    _ => None,
                };
            }
            value => {
                return Err(LuaError::RuntimeError(format!(
                    "Invalid type for option 'shell' - expected 'true' or 'string', got '{}'",
                    value.type_name()
                )));
            }
        }

        /*
            If we got options for stdio handling, parse those as well

            This may optionally contain configuration for any or all of: stdin, stdout, stderr
        */
        this.stdio = value.get("stdio")?;

        /*
            Windows-only process creation options
        */
        match value.get("detached")? {
            LuaValue::Nil => {}
            LuaValue::Boolean(detached) => this.detached = detached,
            value => {
                return Err(LuaError::RuntimeError(format!(
                    "Invalid type for option 'detached' - expected boolean, got '{}'",
                    value.type_name()
                )));
            }
        }
        this.creation_flags = lua_value_to_u32(value.get("creation_flags")?, "creation_flags")?;

        if !cfg!(windows) && (this.detached || this.creation_flags.is_some()) {
            return Err(LuaError::runtime(
                "Spawn options 'detached' and 'creation_flags' are only supported on Windows",
            ));
        }

        Ok(this)
    }
}

impl ProcessSpawnOptions {
    pub fn into_command(
        self,
        program: impl Into<OsString>,
        args: ProcessArgs,
        edits: &EnvEdits,
    ) -> Command {
        let Self {
            cwd,
            envs,
            env_clear,
            env_remove,
            shell,
            detached,
            creation_flags,
            ..
        } = self;

        let program = program.into();
        let args = args.into_iter().collect::<Vec<_>>();

        // Run a shell using the command param if wanted
        let (program, args) = if let Some(shell) = shell {
            let flag = shell_command_flag(&shell);
            let mut shell_command = program;
            for arg in args {
                shell_command.push(" ");
                shell_command.push(arg);
            }
            (
                OsString::from(shell),
                vec![OsString::from(flag), shell_command],
            )
        } else {
            (program, args)
        };

        // Create command with the wanted options
        let mut cmd = Command::new(program);
        cmd.args(args);

        // Set dir to run in
        if let Some(cwd) = cwd {
            cmd.current_dir(cwd);
        }

        // Edits made through `process.env` are replayed as a delta: the
        // child inherits the OS environment and only changed variables are
        // touched, instead of clearing and rebuilding the whole block.
        edits.apply(&mut cmd);

        // Explicit spawn options win over the inherited environment
        if env_clear {
            cmd.env_clear();
        }
        for key in env_remove {
            cmd.env_remove(key);
        }
        if !envs.is_empty() {
            cmd.envs(envs);
        }

        #[cfg(windows)]
        {
            let mut flags = creation_flags.unwrap_or(0);
            if detached {
                flags |= 0x0000_0008; // DETACHED_PROCESS
                flags |= 0x0000_0200; // CREATE_NEW_PROCESS_GROUP
            }
            if flags != 0 {
                cmd.creation_flags(flags);
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (detached, creation_flags);
        }

        cmd
    }
}

/// The flag a shell takes before a single command string.
fn shell_command_flag(shell: &str) -> &'static str {
    let name = Path::new(shell)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(shell)
        .to_ascii_lowercase();
    if cfg!(windows) && (name == "cmd" || name == "cmd.exe") {
        "/c"
    } else {
        "-c"
    }
}

fn lua_value_to_u32(value: LuaValue, what: &str) -> LuaResult<Option<u32>> {
    match value {
        LuaValue::Nil => Ok(None),
        LuaValue::Integer(n) => u32::try_from(n).map(Some).map_err(|_| {
            LuaError::runtime(format!(
                "Invalid value for option '{what}' - expected unsigned 32-bit integer"
            ))
        }),
        LuaValue::Number(n) if n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&n) => {
            Ok(Some(n as u32))
        }
        LuaValue::Number(_) => Err(LuaError::runtime(format!(
            "Invalid value for option '{what}' - expected unsigned 32-bit integer"
        ))),
        value => Err(LuaError::runtime(format!(
            "Invalid type for option '{what}' - expected number, got '{}'",
            value.type_name()
        ))),
    }
}
