use std::str::FromStr;

use mlua::prelude::*;

/**
    A standard global provided by Sol.
*/
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub enum SolStandardGlobal {
    GTable,
    #[cfg(feature = "luau")]
    Load,
    #[cfg(feature = "luau")]
    Loadstring,
    Print,
    Require,
    Version,
    Warn,
}

impl SolStandardGlobal {
    /**
        All available standard globals.
    */
    pub const ALL: &'static [Self] = &[
        Self::GTable,
        #[cfg(feature = "luau")]
        Self::Load,
        #[cfg(feature = "luau")]
        Self::Loadstring,
        Self::Print,
        Self::Require,
        Self::Version,
        Self::Warn,
    ];

    /**
        Gets the name of the global, such as `_G` or `require`.
    */
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::GTable => "_G",
            #[cfg(feature = "luau")]
            Self::Load => "load",
            #[cfg(feature = "luau")]
            Self::Loadstring => "loadstring",
            Self::Print => "print",
            Self::Require => "require",
            Self::Version => "_VERSION",
            Self::Warn => "warn",
        }
    }

    /**
        Creates the Lua value for the global.

        # Errors

        If the global could not be created.
    */
    #[rustfmt::skip]
    #[allow(unreachable_patterns)]
    pub fn create(&self, lua: Lua) -> LuaResult<LuaValue> {
        let res = match self {
            Self::GTable => crate::globals::g_table::create(lua),
            #[cfg(feature = "luau")]
            Self::Load => sol_std_luau::create_load_global(&lua).map(LuaValue::Function),
            #[cfg(feature = "luau")]
            Self::Loadstring => sol_std_luau::create_loadstring_global(&lua).map(LuaValue::Function),
            Self::Print => crate::globals::print::create(lua),
            Self::Require => crate::globals::require::create(lua),
            Self::Version => crate::globals::version::create(lua),
            Self::Warn => crate::globals::warn::create(lua),
        };
        match res {
            Ok(v) => Ok(v),
            Err(e) => Err(e.context(format!(
                "Failed to create standard global '{}'",
                self.name()
            ))),
        }
    }
}

impl FromStr for SolStandardGlobal {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let low = s.trim().to_ascii_lowercase();
        Ok(match low.as_str() {
            "_g" => Self::GTable,
            #[cfg(feature = "luau")]
            "load" => Self::Load,
            #[cfg(feature = "luau")]
            "loadstring" => Self::Loadstring,
            "print" => Self::Print,
            "require" => Self::Require,
            "_version" => Self::Version,
            "warn" => Self::Warn,
            _ => {
                return Err(format!(
                    "Unknown standard global '{low}'\nValid globals are: {}",
                    Self::ALL
                        .iter()
                        .map(Self::name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        })
    }
}
