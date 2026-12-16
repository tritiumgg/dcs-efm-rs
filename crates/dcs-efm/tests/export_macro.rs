//! `export_efm!` expands in a crate that denies `unsafe_code` and defines every export.

mod dll {
    #![deny(unsafe_code)]

    use dcs_efm::{DcsConfig, Efm, FmParam};

    pub struct Minimal;

    impl Efm for Minimal {
        fn configure(_cfg: &DcsConfig<'_>) -> Self {
            Minimal
        }
        fn param(&self, p: FmParam) -> f64 {
            f64::from(p.0) + 0.5
        }
    }

    dcs_efm::export_efm!(Minimal);
}

#[test]
fn exports_are_extern_c_functions_with_the_header_names() {
    let configure: unsafe extern "C" fn(*const core::ffi::c_char) = dll::ed_fm_configure;
    let get_param: unsafe extern "C" fn(u32) -> f64 = dll::ed_fm_get_param;
    let lerx: unsafe extern "C" fn(u32, *mut dcs_efm::abi::LerxVortex) -> bool =
        dll::ed_fm_LERX_vortex_update;
    let set_immortal: unsafe extern "C" fn(u8) = dll::ed_fm_set_immortal;
    // SAFETY: the arguments are valid as the header describes.
    unsafe {
        assert_eq!(get_param(8), 0.0, "no instance yet");
        configure(c"cfg".as_ptr());
        assert_eq!(get_param(8), 8.5);
        set_immortal(7);
        assert!(!lerx(0, core::ptr::null_mut()));
        dll::ed_fm_release();
        assert_eq!(get_param(8), 0.0);
    }
}
