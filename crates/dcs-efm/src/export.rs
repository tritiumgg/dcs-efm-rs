//! The export list and `export_efm!`.
//!
//! `__dcs_efm_exports!` holds the one list of ED's 52 `ed_fm_*` functions, in the order
//! of ED's implementation header. `list` mode makes [`EXPORTS`](crate::EXPORTS) and
//! [`Export`](crate::Export); `define` mode makes the C exports. Both read the same
//! list, so they cannot drift.

/// Defines the 52 `ed_fm_*` C exports of ED's EFM API header for an [`Efm`](crate::Efm)
/// type. Use it once, in the DLL crate:
///
/// ```ignore
/// dcs_efm::export_efm!(MyEfm);
/// ```
///
/// Each export calls the matching [`Host`](crate::Host) entry point inside a panic
/// barrier. The generated items allow `unsafe_code`, so the DLL crate may
/// `#![deny(unsafe_code)]`.
#[macro_export]
macro_rules! export_efm {
    ($t:ty) => {
        #[doc(hidden)]
        static __DCS_EFM_HOST: $crate::Host<$t> = $crate::Host::new();
        $crate::__dcs_efm_exports!(define __DCS_EFM_HOST);
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __dcs_efm_exports {
    ($($mode:tt)*) => {
        $crate::__dcs_efm_expand! { [$($mode)*]
            AddLocalForce fn ed_fm_add_local_force(x: *mut f64, y: *mut f64, z: *mut f64, pos_x: *mut f64, pos_y: *mut f64, pos_z: *mut f64);
            AddGlobalForce fn ed_fm_add_global_force(x: *mut f64, y: *mut f64, z: *mut f64, pos_x: *mut f64, pos_y: *mut f64, pos_z: *mut f64);
            AddLocalForceComponent fn ed_fm_add_local_force_component(x: *mut f64, y: *mut f64, z: *mut f64, pos_x: *mut f64, pos_y: *mut f64, pos_z: *mut f64) -> bool;
            AddGlobalForceComponent fn ed_fm_add_global_force_component(x: *mut f64, y: *mut f64, z: *mut f64, pos_x: *mut f64, pos_y: *mut f64, pos_z: *mut f64) -> bool;
            AddLocalMoment fn ed_fm_add_local_moment(x: *mut f64, y: *mut f64, z: *mut f64);
            AddGlobalMoment fn ed_fm_add_global_moment(x: *mut f64, y: *mut f64, z: *mut f64);
            AddLocalMomentComponent fn ed_fm_add_local_moment_component(x: *mut f64, y: *mut f64, z: *mut f64) -> bool;
            AddGlobalMomentComponent fn ed_fm_add_global_moment_component(x: *mut f64, y: *mut f64, z: *mut f64) -> bool;
            Simulate fn ed_fm_simulate(dt: f64);
            SetSurface fn ed_fm_set_surface(h: f64, h_obj: f64, surface_type: u32, normal_x: f64, normal_y: f64, normal_z: f64);
            SetAtmosphere fn ed_fm_set_atmosphere(h: f64, t: f64, a: f64, ro: f64, p: f64, wind_vx: f64, wind_vy: f64, wind_vz: f64);
            SetCloudsDensity fn ed_fm_set_clouds_density(info: *const $crate::abi::AtmoCloudsAndPrecipitation);
            WindVectorFieldUpdateRequest fn ed_fm_wind_vector_field_update_request(in_out: *mut $crate::abi::WindVectorField);
            WindVectorFieldDone fn ed_fm_wind_vector_field_done();
            SetCurrentMassState fn ed_fm_set_current_mass_state(mass: f64, center_of_mass_x: f64, center_of_mass_y: f64, center_of_mass_z: f64, moment_of_inertia_x: f64, moment_of_inertia_y: f64, moment_of_inertia_z: f64);
            SetCurrentState fn ed_fm_set_current_state(ax: f64, ay: f64, az: f64, vx: f64, vy: f64, vz: f64, px: f64, py: f64, pz: f64, omegadotx: f64, omegadoty: f64, omegadotz: f64, omegax: f64, omegay: f64, omegaz: f64, quaternion_x: f64, quaternion_y: f64, quaternion_z: f64, quaternion_w: f64);
            SetCurrentStateBodyAxis fn ed_fm_set_current_state_body_axis(ax: f64, ay: f64, az: f64, vx: f64, vy: f64, vz: f64, wind_vx: f64, wind_vy: f64, wind_vz: f64, omegadotx: f64, omegadoty: f64, omegadotz: f64, omegax: f64, omegay: f64, omegaz: f64, yaw: f64, pitch: f64, roll: f64, common_angle_of_attack: f64, common_angle_of_slide: f64);
            SetCommand fn ed_fm_set_command(command: i32, value: f32);
            ChangeMass fn ed_fm_change_mass(delta_mass: *mut f64, delta_mass_pos_x: *mut f64, delta_mass_pos_y: *mut f64, delta_mass_pos_z: *mut f64, delta_mass_moment_of_inertia_x: *mut f64, delta_mass_moment_of_inertia_y: *mut f64, delta_mass_moment_of_inertia_z: *mut f64) -> bool;
            SetInternalFuel fn ed_fm_set_internal_fuel(fuel: f64);
            GetInternalFuel fn ed_fm_get_internal_fuel() -> f64;
            SetExternalFuel fn ed_fm_set_external_fuel(station: i32, fuel: f64, x: f64, y: f64, z: f64);
            GetExternalFuel fn ed_fm_get_external_fuel() -> f64;
            RefuelingAddFuel fn ed_fm_refueling_add_fuel(fuel: f64);
            SetDrawArgsV2 fn ed_fm_set_draw_args_v2(array: *mut f32, size: usize);
            SetFc3CockpitDrawArgsV2 fn ed_fm_set_fc3_cockpit_draw_args_v2(array: *mut f32, size: usize);
            SetDrawArgs fn ed_fm_set_draw_args(array: *mut $crate::abi::EdDrawArgument, size: usize);
            SetFc3CockpitDrawArgs fn ed_fm_set_fc3_cockpit_draw_args(array: *mut $crate::abi::EdDrawArgument, size: usize);
            GetShakeAmplitude fn ed_fm_get_shake_amplitude() -> f64;
            Configure fn ed_fm_configure(cfg_path: *const ::core::ffi::c_char);
            Release fn ed_fm_release();
            GetParam fn ed_fm_get_param(param_enum: u32) -> f64;
            ColdStart fn ed_fm_cold_start();
            HotStart fn ed_fm_hot_start();
            HotStartInAir fn ed_fm_hot_start_in_air();
            MakeBalance fn ed_fm_make_balance(ax: *mut f64, ay: *mut f64, az: *mut f64, vx: *mut f64, vy: *mut f64, vz: *mut f64, omegadotx: *mut f64, omegadoty: *mut f64, omegadotz: *mut f64, omegax: *mut f64, omegay: *mut f64, omegaz: *mut f64, yaw: *mut f64, pitch: *mut f64, roll: *mut f64) -> bool;
            EnableDebugInfo fn ed_fm_enable_debug_info() -> bool;
            DebugWatch fn ed_fm_debug_watch(level: i32, buffer: *mut ::core::ffi::c_char, maxlen: usize) -> usize;
            SetPluginDataInstallPath fn ed_fm_set_plugin_data_install_path(path: *const ::core::ffi::c_char);
            OnPlannedFailure fn ed_fm_on_planned_failure(failure: *const ::core::ffi::c_char);
            OnDamage fn ed_fm_on_damage(element: i32, element_integrity_factor: f64);
            Repair fn ed_fm_repair();
            NeedToBeRepaired fn ed_fm_need_to_be_repaired() -> bool;
            SetImmortal fn ed_fm_set_immortal(value: u8);
            UnlimitedFuel fn ed_fm_unlimited_fuel(value: u8);
            SetEasyFlight fn ed_fm_set_easy_flight(value: u8);
            SetPropertyNumeric fn ed_fm_set_property_numeric(property_name: *const ::core::ffi::c_char, value: f32);
            SetPropertyString fn ed_fm_set_property_string(property_name: *const ::core::ffi::c_char, value: *const ::core::ffi::c_char);
            PopSimulationEvent fn ed_fm_pop_simulation_event(out: *mut $crate::abi::EdFmSimulationEvent) -> bool;
            PushSimulationEvent fn ed_fm_push_simulation_event(event: *const $crate::abi::EdFmSimulationEvent) -> bool;
            SuspensionFeedback fn ed_fm_suspension_feedback(idx: i32, info: *const $crate::abi::EdFmSuspensionInfo);
            LerxVortexUpdate fn ed_fm_LERX_vortex_update(idx: u32, out: *mut $crate::abi::LerxVortex) -> bool;
        }
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __dcs_efm_expand {
    ([list] $($variant:ident fn $name:ident($($arg:ident : $ty:ty),*) $(-> $ret:ty)?;)*) => {
        /// The undecorated names of every export, in the order of ED's implementation
        /// header, for [`ED_HEADER_REVISION`].
        pub const EXPORTS: &[&str] = &[$(stringify!($name)),*];

        /// One of the exports in [`EXPORTS`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u8)]
        pub enum Export {
            $(
                #[doc = concat!("`", stringify!($name), "`")]
                $variant,
            )*
        }

        impl Export {
            /// Every export, in the order of [`EXPORTS`].
            pub const ALL: &[Export] = &[$(Export::$variant),*];

            /// The export's undecorated C name.
            pub const fn name(self) -> &'static str {
                EXPORTS[self as usize]
            }

            /// The export's position in [`EXPORTS`].
            pub const fn index(self) -> usize {
                self as usize
            }

            /// The export with this C name.
            pub fn from_name(name: &str) -> Option<Export> {
                Export::ALL.iter().copied().find(|e| e.name() == name)
            }
        }
    };
    ([define $host:ident] $($variant:ident fn $name:ident($($arg:ident : $ty:ty),*) $(-> $ret:ty)?;)*) => {
        $(
            #[doc = concat!("`", stringify!($name), "`, as ED's EFM API header declares it.")]
            #[doc = ""]
            #[doc = "# Safety"]
            #[doc = ""]
            #[doc = "Called by DCS with arguments that are null or valid as the header describes."]
            #[unsafe(no_mangle)]
            #[allow(unsafe_code, unused_unsafe, non_snake_case, clippy::too_many_arguments)]
            pub unsafe extern "C" fn $name($($arg: $ty),*) $(-> $ret)? {
                $crate::__private::barrier(|| {
                    // SAFETY: DCS passes each pointer null or valid for the call, as ED's
                    // header describes; the host entry point checks for null.
                    unsafe { $host.$name($($arg),*) }
                })
            }
        )*
    };
}
