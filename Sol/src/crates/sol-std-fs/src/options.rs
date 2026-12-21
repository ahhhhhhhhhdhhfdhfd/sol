use mlua::prelude::*;

#[derive(Debug, Clone, Copy)]
pub struct FsReadOptions {
    pub(crate) as_buffer: bool,
}

impl FromLua for FsReadOptions {
    fn from_lua(value: LuaValue, _: &Lua) -> LuaResult<Self> {
        Ok(match value {
            LuaValue::Nil => Self { as_buffer: false },
            LuaValue::Boolean(as_buffer) => Self { as_buffer },
            LuaValue::Table(t) => {
                let kind: Option<String> = t.get("as")?;
                Self {
                    as_buffer: match kind.as_deref() {
                        None | Some("string") => false,
                        Some("buffer") => true,
                        Some(other) => {
                            return Err(LuaError::RuntimeError(format!(
                                "Invalid read option 'as' - expected 'string' or 'buffer', got '{other}'"
                            )));
                        }
                    },
                }
            }
            _ => {
                return Err(LuaError::FromLuaConversionError {
                    from: value.type_name(),
                    to: "FsReadOptions".to_string(),
                    message: Some(format!(
                        "Invalid read options - expected boolean or table, got {}",
                        value.type_name()
                    )),
                });
            }
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct FsWriteOptions {
    pub(crate) overwrite: bool,
}

impl FromLua for FsWriteOptions {
    fn from_lua(value: LuaValue, _: &Lua) -> LuaResult<Self> {
        Ok(match value {
            LuaValue::Nil => Self { overwrite: false },
            LuaValue::Boolean(b) => Self { overwrite: b },
            LuaValue::Table(t) => {
                let overwrite: Option<bool> = t.get("overwrite")?;
                Self {
                    overwrite: overwrite.unwrap_or(false),
                }
            }
            _ => {
                return Err(LuaError::FromLuaConversionError {
                    from: value.type_name(),
                    to: "FsWriteOptions".to_string(),
                    message: Some(format!(
                        "Invalid write options - expected boolean or table, got {}",
                        value.type_name()
                    )),
                });
            }
        })
    }
}
