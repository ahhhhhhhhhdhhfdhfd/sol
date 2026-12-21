use std::process::Stdio;

use mlua::prelude::*;

use super::kind::ProcessSpawnOptionsStdioKind;

/**
    Stdin handling for a spawned process.

    `Unspecified` keeps the historical defaults: `process.exec` closes
    stdin, `process.create` pipes it. A plain string or buffer is data
    to write to the child. A table can name a mode explicitly:

    ```lua
    stdio = {
        stdin = { mode = "inherit" },
        -- or, for exec:
        stdin = { mode = "default", data = "hello" },
    }
    ```
*/
#[derive(Debug, Clone, Default)]
pub enum ProcessSpawnOptionsStdioIn {
    #[default]
    Unspecified,
    Kind(ProcessSpawnOptionsStdioKind),
    Data(Vec<u8>),
}

impl ProcessSpawnOptionsStdioIn {
    pub fn data(&self) -> Option<&[u8]> {
        match self {
            Self::Data(data) => Some(data.as_slice()),
            _ => None,
        }
    }

    /// Stdio for `process.exec`: unspecified and `none` close stdin,
    /// `inherit`/`forward` share the parent's, everything else is piped.
    pub fn as_stdio_for_exec(&self) -> Stdio {
        match self {
            Self::Unspecified | Self::Kind(ProcessSpawnOptionsStdioKind::None) => Stdio::null(),
            Self::Kind(
                ProcessSpawnOptionsStdioKind::Inherit | ProcessSpawnOptionsStdioKind::Forward,
            ) => Stdio::inherit(),
            Self::Kind(ProcessSpawnOptionsStdioKind::Default) | Self::Data(_) => Stdio::piped(),
        }
    }

    /// Stdio for `process.create`: everything that can back a writer is
    /// piped, `none` is closed, `inherit`/`forward` share the parent's.
    pub fn as_stdio_for_create(&self) -> Stdio {
        match self {
            Self::Unspecified
            | Self::Kind(ProcessSpawnOptionsStdioKind::Default)
            | Self::Data(_) => Stdio::piped(),
            Self::Kind(ProcessSpawnOptionsStdioKind::None) => Stdio::null(),
            Self::Kind(
                ProcessSpawnOptionsStdioKind::Inherit | ProcessSpawnOptionsStdioKind::Forward,
            ) => Stdio::inherit(),
        }
    }
}

impl FromLua for ProcessSpawnOptionsStdioIn {
    fn from_lua(value: LuaValue, lua: &Lua) -> LuaResult<Self> {
        match value {
            LuaValue::Nil => Ok(Self::Unspecified),
            value @ (LuaValue::String(_)
            | LuaValue::Buffer(_)
            | LuaValue::Integer(_)
            | LuaValue::Number(_)) => Ok(Self::Data(mlua::BString::from_lua(value, lua)?.to_vec())),
            LuaValue::Table(table) => {
                let mode: Option<ProcessSpawnOptionsStdioKind> = table.get("mode")?;
                let data: Option<mlua::BString> = table.get("data")?;
                match (mode, data) {
                    (None, None) => Err(LuaError::runtime(
                        "Invalid spawn options stdio - stdin table needs a 'mode' or 'data' value",
                    )),
                    (Some(mode), None) => Ok(Self::Kind(mode)),
                    (None, Some(data)) => Ok(Self::Data(data.to_vec())),
                    (Some(ProcessSpawnOptionsStdioKind::Default), Some(data)) => {
                        Ok(Self::Data(data.to_vec()))
                    }
                    (Some(mode), Some(_)) => Err(LuaError::runtime(format!(
                        "Invalid spawn options stdio - stdin data cannot be combined with mode '{mode}'"
                    ))),
                }
            }
            value => Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "ProcessSpawnOptionsStdioIn".to_string(),
                message: Some(format!(
                    "Invalid spawn options stdio - expected string, buffer or table, got {}",
                    value.type_name()
                )),
            }),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ProcessSpawnOptionsStdio {
    pub stdout: ProcessSpawnOptionsStdioKind,
    pub stderr: ProcessSpawnOptionsStdioKind,
    pub stdin: ProcessSpawnOptionsStdioIn,
}

impl From<ProcessSpawnOptionsStdioKind> for ProcessSpawnOptionsStdio {
    fn from(value: ProcessSpawnOptionsStdioKind) -> Self {
        Self {
            stdout: value,
            stderr: value,
            ..Default::default()
        }
    }
}

impl FromLua for ProcessSpawnOptionsStdio {
    fn from_lua(value: LuaValue, lua: &Lua) -> LuaResult<Self> {
        match value {
            LuaValue::Nil => Ok(Self::default()),
            LuaValue::String(s) => {
                Ok(ProcessSpawnOptionsStdioKind::from_lua(LuaValue::String(s), lua)?.into())
            }
            LuaValue::Table(t) => {
                let mut this = Self::default();

                if let Some(stdin) = t.get::<Option<ProcessSpawnOptionsStdioIn>>("stdin")? {
                    this.stdin = stdin;
                }

                if let Some(stdout) = t.get("stdout")? {
                    this.stdout = stdout;
                }

                if let Some(stderr) = t.get("stderr")? {
                    this.stderr = stderr;
                }

                Ok(this)
            }
            _ => Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "ProcessSpawnOptionsStdio".to_string(),
                message: Some(format!(
                    "Invalid spawn options stdio - expected string or table, got {}",
                    value.type_name()
                )),
            }),
        }
    }
}
