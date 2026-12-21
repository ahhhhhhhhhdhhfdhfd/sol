/**
    Whether Luau JIT compilation is enabled for a runtime.

    The default is enabled, matching both the Luau/mlua default and the
    CLI behaviour (JIT is on unless `LUNE_LUAU_JIT` disables it).
*/
#[derive(Debug, Clone, Copy)]
pub struct ProcessJitEnablement {
    enabled: bool,
}

impl Default for ProcessJitEnablement {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl ProcessJitEnablement {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self { enabled }
    }

    pub fn set_status(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    #[must_use]
    pub fn enabled(self) -> bool {
        self.enabled
    }
}

impl From<ProcessJitEnablement> for bool {
    fn from(val: ProcessJitEnablement) -> Self {
        val.enabled()
    }
}

impl From<bool> for ProcessJitEnablement {
    fn from(val: bool) -> Self {
        Self::new(val)
    }
}
