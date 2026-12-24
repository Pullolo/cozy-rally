//! Render quality preset (kept free of game dependencies so tools/examples can use gpu.rs).

/// Render quality preset. `Low` draws straight to the screen (window MSAA, no shadow map,
/// no post-processing) and is the safe fallback for weak GPUs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    /// No shadow map, no post-processing
    Low,
    /// 1024 shadow map, bloom + grading + FXAA
    Medium,
    /// 3072 shadow map, bloom + grading, MSAA offscreen target when supported (FXAA otherwise)
    High,
    /// Everything: the detailed shader set (`shaders::*_MAX`), 4096 shadow map with
    /// contact-hardening edges plus a far cascade, mirrored water, ambient occlusion, sun
    /// shafts, a drawn cumulus sky with drifting cloud shadows, reflective paint, dense grass
    Max,
}

impl Quality {
    pub fn shadows(self) -> bool {
        self != Quality::Low
    }

    pub fn post(self) -> bool {
        self != Quality::Low
    }

    pub fn is_max(self) -> bool {
        self == Quality::Max
    }

    /// Wants the multisampled offscreen target
    pub fn msaa(self) -> bool {
        matches!(self, Quality::High | Quality::Max)
    }

    pub fn shadow_size(self) -> u32 {
        match self {
            Quality::Low => 0,
            Quality::Medium => 1024,
            Quality::High => 3072,
            Quality::Max => 4096,
        }
    }

    /// Second, wider sun shadow map (0 = none)
    pub fn far_shadow_size(self) -> u32 {
        if self.is_max() { 2048 } else { 0 }
    }
}
