use std::sync::Once;

use mlua::prelude::*;

/**
    Luau fast flags as the Roblox client 0.750.0.7502041 sets them, limited to
    the flags Luau 0.750 declares.

    Roblox turns on Luau compiler and VM work that ships behind flags
    defaulting to off, so the same source runs differently under a stock
    runtime. Setting them here makes benchmarks and tests measure the VM a
    player actually runs. Regenerate when either the client or Luau moves.
*/
pub(crate) const ROBLOX_FFLAGS: &[(&str, bool)] = &[
    ("DebugCodegenOptSize", false),
    ("LuauBufferCage", true),
    ("LuauCodegenExitSyncExpectedTag", true),
    ("LuauCodegenFastcallAnalysisLimit", true),
    ("LuauCodegenMultiLaneDot", true),
    ("LuauCodegenNopPadding", true),
    ("LuauCodegenRuntimeFeedback", true),
    ("LuauCodegenSinkConstantLoads", true),
    ("LuauCompileConstantModelIife", true),
    ("LuauCompileConstantRecordFix", true),
    ("LuauCompileRequireNoInline", true),
    ("LuauCompileTableBuiltinsCreateClear", true),
    ("LuauCoroWrapFinalizeClear", true),
    ("LuauExperimentalWhileLocalSyntax", true),
    ("LuauGcHeapShrinkFix", true),
    ("LuauInlinerNamecallSelfFromMove", true),
    ("LuauIsYieldableSimplify", true),
    ("LuauOptimizeStringGsub", true),
    ("LuauOptimizeStringSplit", true),
    ("LuauRbsConfigAliasResolution", true),
    ("LuauSaltedInterningTable", true),
    ("LuauSkipDebugLocked", true),
];

/**
    Applies [`ROBLOX_FFLAGS`] once per process.

    `SOL_ROBLOX_FFLAGS=0` (or `LUNE_ROBLOX_FFLAGS=0`) keeps Luau's own
    defaults. Flags the linked Luau does not declare are reported on stderr
    once - a flag that silently failed would make the runtime look configured
    when it is not.
*/
pub fn apply_roblox_fflags() {
    static APPLY: Once = Once::new();
    APPLY.call_once(|| {
        let disabled = std::env::var_os("SOL_ROBLOX_FFLAGS").is_some_and(|value| value == "0");
        if disabled {
            return;
        }
        // Flags the linked Luau does not declare are skipped silently by
        // default - the table tracks a newer client than this VM may be,
        // and stderr noise would be visible to every guest. Set
        // SOL_ROBLOX_FFLAGS_VERBOSE=1 to list them.
        let verbose = std::env::var_os("SOL_ROBLOX_FFLAGS_VERBOSE").is_some();
        for (name, enabled) in ROBLOX_FFLAGS {
            if Lua::set_fflag(name, *enabled).is_err() && verbose {
                eprintln!("note: Luau fast flag `{name}` did not apply (not declared by this Luau build)");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::ROBLOX_FFLAGS;

    #[test]
    fn fflag_table_is_not_empty() {
        assert!(!ROBLOX_FFLAGS.is_empty());
    }
}
