//! Which graphics adapter the craft windows draw with.
//!
//! eframe's default setup asks wgpu for one hardware adapter and nothing else.
//! On a machine with no usable GPU (a virtual machine with a basic display
//! adapter, a remote desktop session, a CI box) that either fails to start or
//! leaves a black window. This module picks the adapter itself: hardware first,
//! exactly as before, and a software rasterizer (Windows WARP, Mesa llvmpipe)
//! as the last resort instead of giving up.
//!
//! `CRAFT_RENDERER` overrides the choice: `auto` (default), `hardware` (never
//! use a software adapter) or `software` (prefer one, for GPU-less test VMs).

use eframe::egui_wgpu::{self, NativeAdapterSelectorMethod, WgpuConfiguration, WgpuSetup};
use eframe::wgpu::{Adapter, DeviceType};
use std::sync::Arc;

/// How the adapter is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderMode {
    /// Best hardware adapter; a software one only when nothing else exists.
    #[default]
    Auto,
    /// Hardware only. Starting fails when there is none.
    Hardware,
    /// Prefer a software adapter, whatever hardware exists.
    Software,
}

impl RenderMode {
    /// Parses `auto`, `hardware` or `software` (any case). `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Some(Self::Auto),
            "hardware" | "hw" | "gpu" => Some(Self::Hardware),
            "software" | "sw" | "cpu" | "warp" => Some(Self::Software),
            _ => None,
        }
    }

    /// The mode set by `CRAFT_RENDERER`; `Auto` when unset or not understood.
    pub fn from_env() -> Self {
        std::env::var("CRAFT_RENDERER")
            .ok()
            .and_then(|value| Self::parse(&value))
            .unwrap_or_default()
    }
}

/// Lower is better. `None` means this kind of adapter is not acceptable.
fn rank(mode: RenderMode, kind: DeviceType) -> Option<u8> {
    match mode {
        RenderMode::Auto => Some(match kind {
            DeviceType::DiscreteGpu => 0,
            DeviceType::IntegratedGpu => 1,
            DeviceType::VirtualGpu => 2,
            DeviceType::Other => 3,
            DeviceType::Cpu => 4,
        }),
        RenderMode::Hardware => match kind {
            DeviceType::Cpu => None,
            DeviceType::DiscreteGpu => Some(0),
            DeviceType::IntegratedGpu => Some(1),
            DeviceType::VirtualGpu => Some(2),
            DeviceType::Other => Some(3),
        },
        RenderMode::Software => Some(match kind {
            DeviceType::Cpu => 0,
            DeviceType::VirtualGpu => 1,
            DeviceType::Other => 2,
            DeviceType::IntegratedGpu => 3,
            DeviceType::DiscreteGpu => 4,
        }),
    }
}

/// Index of the adapter to use, given each adapter's kind and whether it can
/// draw to the window's surface. The first of the best rank wins, so the
/// enumeration order of wgpu breaks ties as it always did.
pub fn choose(mode: RenderMode, kinds: &[DeviceType], can_present: &[bool]) -> Option<usize> {
    kinds
        .iter()
        .enumerate()
        .filter(|(index, _)| can_present.get(*index).copied().unwrap_or(true))
        .filter_map(|(index, kind)| rank(mode, *kind).map(|rank| (rank, index)))
        .min()
        .map(|(_, index)| index)
}

/// What the adapters were, for the error when none can be used.
fn describe(adapters: &[Adapter]) -> String {
    if adapters.is_empty() {
        return "none found".to_string();
    }
    adapters
        .iter()
        .map(|adapter| {
            let info = adapter.get_info();
            format!("{} ({:?}, {:?})", info.name, info.device_type, info.backend)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// The wgpu adapter selector for `mode`.
pub fn selector(mode: RenderMode) -> NativeAdapterSelectorMethod {
    Arc::new(move |adapters, surface| {
        let kinds: Vec<DeviceType> = adapters
            .iter()
            .map(|adapter| adapter.get_info().device_type)
            .collect();
        let can_present: Vec<bool> = adapters
            .iter()
            .map(|adapter| surface.is_none_or(|surface| adapter.is_surface_supported(surface)))
            .collect();
        match choose(mode, &kinds, &can_present) {
            Some(index) => Ok(adapters[index].clone()),
            None => Err(format!(
                "no usable graphics adapter (renderer mode {mode:?}). Adapters: {}. \
                 Set CRAFT_RENDERER=software to allow a software renderer.",
                describe(adapters)
            )),
        }
    })
}

/// The wgpu options for a craft window: the defaults plus our adapter choice.
pub fn wgpu_options(mode: RenderMode) -> WgpuConfiguration {
    let mut options = egui_wgpu::WgpuConfiguration::default();
    if let WgpuSetup::CreateNew(create) = &mut options.wgpu_setup {
        create.native_adapter_selector = Some(selector(mode));
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;
    use DeviceType::{Cpu, DiscreteGpu, IntegratedGpu, Other, VirtualGpu};

    #[test]
    fn mode_parses_the_documented_words() {
        assert_eq!(RenderMode::parse("auto"), Some(RenderMode::Auto));
        assert_eq!(RenderMode::parse(" Software "), Some(RenderMode::Software));
        assert_eq!(RenderMode::parse("HARDWARE"), Some(RenderMode::Hardware));
        assert_eq!(RenderMode::parse("warp"), Some(RenderMode::Software));
        assert_eq!(RenderMode::parse("fastest"), None);
    }

    #[test]
    fn auto_prefers_the_gpu_and_keeps_wgpu_order_among_equals() {
        let kinds = [IntegratedGpu, DiscreteGpu, DiscreteGpu, Cpu];
        assert_eq!(choose(RenderMode::Auto, &kinds, &[true; 4]), Some(1));
    }

    #[test]
    fn auto_falls_back_to_software_when_it_is_all_there_is() {
        // The GPU-less VM: only the basic render driver.
        assert_eq!(choose(RenderMode::Auto, &[Cpu], &[true]), Some(0));
        assert_eq!(
            choose(RenderMode::Auto, &[Other, Cpu], &[true, true]),
            Some(0)
        );
    }

    #[test]
    fn hardware_mode_never_takes_a_software_adapter() {
        assert_eq!(choose(RenderMode::Hardware, &[Cpu], &[true]), None);
        assert_eq!(
            choose(RenderMode::Hardware, &[Cpu, VirtualGpu], &[true, true]),
            Some(1)
        );
    }

    #[test]
    fn software_mode_prefers_the_cpu_adapter() {
        let kinds = [DiscreteGpu, Cpu];
        assert_eq!(choose(RenderMode::Software, &kinds, &[true, true]), Some(1));
        // With no software adapter it still uses what exists.
        assert_eq!(
            choose(RenderMode::Software, &[DiscreteGpu], &[true]),
            Some(0)
        );
    }

    #[test]
    fn adapters_that_cannot_present_are_skipped() {
        let kinds = [DiscreteGpu, IntegratedGpu];
        assert_eq!(choose(RenderMode::Auto, &kinds, &[false, true]), Some(1));
        assert_eq!(choose(RenderMode::Auto, &kinds, &[false, false]), None);
    }
}
