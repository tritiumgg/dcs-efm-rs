//! ED's EFM API, declared by hand.
//!
//! Source: ED's EFM API header, `wHumanCustomPhysicsAPI.h` and
//! `wHumanCustomPhysicsAPI_ImplementationDeclare.h`, revision [`ED_HEADER_REVISION`].
//! The header carries no version, so the revision is the first 8 hex digits of each
//! file's SHA-256 (API header, then implementation declarations). The newest dated
//! note in it is "from 2.7.1".
//!
//! The functions are declared once, in the list inside `__dcs_efm_exports!`
//! (`export.rs`). That list produces [`EXPORTS`], [`Export`] and the functions
//! [`export_efm!`](crate::export_efm) defines, so they cannot drift.
//!
//! ABI mapping: `double &` is `*mut f64`; `const T &` and `const T *` are `*const T`;
//! `unsigned` is `u32`; `int` is `i32`; `size_t` is `usize`; `float` is `f32`;
//! `const char *` is `*const c_char`. A C++ `bool` argument is taken as `u8` (non-zero
//! is true), so a byte other than 0 or 1 is not undefined behavior; a `bool` result is
//! returned as Rust `bool`, which has the same size and values as MSVC's `bool`.

use core::ffi::c_void;

/// ED's EFM API header revision this binding follows.
pub const ED_HEADER_REVISION: &str = "55c5380e-58e246ee";

crate::__dcs_efm_exports!(list);

/// Number of exports in [`EXPORTS`].
pub const EXPORT_COUNT: usize = EXPORTS.len();

/// `EdDrawArgument`: one draw argument, a union of `float`, `void *` and `int`.
/// DCS reads it as `float` [ED header].
#[repr(C)]
#[derive(Clone, Copy)]
pub union EdDrawArgument {
    /// The value as DCS reads it.
    pub f: f32,
    /// Pointer form; unused by this binding.
    pub p: *mut c_void,
    /// Integer form; unused by this binding.
    pub i: i32,
}

/// `ed_fm_simulation_event`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct EdFmSimulationEvent {
    /// One of the `ED_FM_EVENT_*` constants.
    pub event_type: u32,
    /// Optional text, NUL-terminated when shorter than the array.
    pub event_message: [u8; 512],
    /// Type-specific data.
    pub event_params: [f32; 16],
}

impl EdFmSimulationEvent {
    /// An event of type [`ED_FM_EVENT_INVALID`] with every byte zero.
    pub const ZERO: Self = Self {
        event_type: ED_FM_EVENT_INVALID,
        event_message: [0; 512],
        event_params: [0.0; 16],
    };
}

/// `ed_fm_simulation_event_type`: `ED_FM_EVENT_INVALID`.
pub const ED_FM_EVENT_INVALID: u32 = 0;
/// `ED_FM_EVENT_FAILURE`.
pub const ED_FM_EVENT_FAILURE: u32 = 1;
/// `ED_FM_EVENT_STRUCTURE_DAMAGE`.
pub const ED_FM_EVENT_STRUCTURE_DAMAGE: u32 = 2;
/// `ED_FM_EVENT_FIRE`.
pub const ED_FM_EVENT_FIRE: u32 = 3;
/// `ED_FM_EVENT_CARRIER_CATAPULT`.
pub const ED_FM_EVENT_CARRIER_CATAPULT: u32 = 4;
/// `ED_FM_EVENT_CARRIER_HOOKED`.
pub const ED_FM_EVENT_CARRIER_HOOKED: u32 = 5;
/// `ED_FM_EVENT_EFFECT`.
pub const ED_FM_EVENT_EFFECT: u32 = 6;

/// `ed_fm_suspension_info`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdFmSuspensionInfo {
    /// `acting_force`, DCS axes.
    pub acting_force: [f64; 3],
    /// `acting_force_point`, DCS axes.
    pub acting_force_point: [f64; 3],
    /// `integrity_factor`.
    pub integrity_factor: f64,
    /// `struct_compression`.
    pub struct_compression: f64,
    /// `wheel_speed_X`.
    pub wheel_speed_x: f64,
}

/// `WNDVF_SPACE`, an `enum class` with `int` storage.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WndvfSpace(pub i32);

impl WndvfSpace {
    /// `IN_BODY_SPACE`.
    pub const IN_BODY_SPACE: Self = Self(0);
    /// `IN_WORLD_SPACE`.
    pub const IN_WORLD_SPACE: Self = Self(1);
}

/// `wind_vector_field_component`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindVectorFieldComponent {
    /// `pos`, DCS axes.
    pub pos: [f64; 3],
    /// `wind`, DCS axes.
    pub wind: [f64; 3],
}

/// `wind_vector_field`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WindVectorField {
    /// `field`: the points DCS fills, or null for none.
    pub field: *mut WindVectorFieldComponent,
    /// `field_points_count`.
    pub field_points_count: u32,
    /// `field_point_size_in_bytes`.
    pub field_point_size_in_bytes: u32,
    /// `space`.
    pub space: WndvfSpace,
}

/// `atmo_clouds_and_precipation`. A negative value means invalid [ED header].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtmoCloudsAndPrecipitation {
    /// `density`.
    pub density: f32,
    /// `precipation` (ED's spelling).
    pub precipitation: f32,
}

/// `LERX_vortex_spline_point`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LerxVortexSplinePoint {
    /// `pos`, body frame.
    pub pos: [f32; 3],
    /// `vel`, body frame.
    pub vel: [f32; 3],
    /// `radius`.
    pub radius: f32,
    /// `opacity`.
    pub opacity: f32,
}

/// `LERX_vortex`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LerxVortex {
    /// `opacity`.
    pub opacity: f32,
    /// `explosion_start`.
    pub explosion_start: f32,
    /// `spline`.
    pub spline: *mut LerxVortexSplinePoint,
    /// `spline_points_count`.
    pub spline_points_count: u32,
    /// `spline_point_size_in_bytes`.
    pub spline_point_size_in_bytes: u32,
    /// `version`.
    pub version: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    #[test]
    fn struct_sizes_match_the_header_on_x86_64() {
        assert_eq!(size_of::<EdDrawArgument>(), 8);
        assert_eq!(size_of::<EdFmSimulationEvent>(), 580);
        assert_eq!(size_of::<EdFmSuspensionInfo>(), 72);
        assert_eq!(size_of::<WindVectorField>(), 24);
        assert_eq!(size_of::<WindVectorFieldComponent>(), 48);
        assert_eq!(size_of::<AtmoCloudsAndPrecipitation>(), 8);
        assert_eq!(size_of::<LerxVortex>(), 32);
        assert_eq!(size_of::<LerxVortexSplinePoint>(), 32);
        assert_eq!(size_of::<WndvfSpace>(), 4);
    }

    #[test]
    fn field_offsets_match_the_header_on_x86_64() {
        assert_eq!(offset_of!(EdFmSimulationEvent, event_type), 0);
        assert_eq!(offset_of!(EdFmSimulationEvent, event_message), 4);
        assert_eq!(offset_of!(EdFmSimulationEvent, event_params), 516);

        assert_eq!(offset_of!(EdFmSuspensionInfo, acting_force), 0);
        assert_eq!(offset_of!(EdFmSuspensionInfo, acting_force_point), 24);
        assert_eq!(offset_of!(EdFmSuspensionInfo, integrity_factor), 48);
        assert_eq!(offset_of!(EdFmSuspensionInfo, struct_compression), 56);
        assert_eq!(offset_of!(EdFmSuspensionInfo, wheel_speed_x), 64);

        assert_eq!(offset_of!(WindVectorField, field), 0);
        assert_eq!(offset_of!(WindVectorField, field_points_count), 8);
        assert_eq!(offset_of!(WindVectorField, field_point_size_in_bytes), 12);
        assert_eq!(offset_of!(WindVectorField, space), 16);

        assert_eq!(offset_of!(WindVectorFieldComponent, wind), 24);
        assert_eq!(offset_of!(AtmoCloudsAndPrecipitation, precipitation), 4);

        assert_eq!(offset_of!(LerxVortexSplinePoint, vel), 12);
        assert_eq!(offset_of!(LerxVortexSplinePoint, radius), 24);
        assert_eq!(offset_of!(LerxVortexSplinePoint, opacity), 28);

        assert_eq!(offset_of!(LerxVortex, explosion_start), 4);
        assert_eq!(offset_of!(LerxVortex, spline), 8);
        assert_eq!(offset_of!(LerxVortex, spline_points_count), 16);
        assert_eq!(offset_of!(LerxVortex, spline_point_size_in_bytes), 20);
        assert_eq!(offset_of!(LerxVortex, version), 24);
    }

    #[test]
    fn export_list_has_the_52_functions_of_the_header() {
        assert_eq!(EXPORT_COUNT, 52);
        assert_eq!(Export::ALL.len(), 52);
        for (i, e) in Export::ALL.iter().enumerate() {
            assert_eq!(e.index(), i);
            assert_eq!(e.name(), EXPORTS[i]);
            assert_eq!(Export::from_name(EXPORTS[i]), Some(*e));
        }
        let mut sorted = EXPORTS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 52, "duplicate export name");
        assert!(EXPORTS.iter().all(|n| n.starts_with("ed_fm_")));
    }

    #[test]
    fn simulation_event_type_values_follow_the_header() {
        assert_eq!(
            [
                ED_FM_EVENT_INVALID,
                ED_FM_EVENT_FAILURE,
                ED_FM_EVENT_STRUCTURE_DAMAGE,
                ED_FM_EVENT_FIRE,
                ED_FM_EVENT_CARRIER_CATAPULT,
                ED_FM_EVENT_CARRIER_HOOKED,
                ED_FM_EVENT_EFFECT,
            ],
            [0, 1, 2, 3, 4, 5, 6]
        );
    }
}
