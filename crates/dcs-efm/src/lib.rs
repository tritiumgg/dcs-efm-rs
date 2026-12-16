//! A safe Rust binding of Eagle Dynamics' External Flight Model (EFM) API for DCS
//! World, following ED's EFM API header revision [`ED_HEADER_REVISION`].
//!
//! An aircraft implements [`Efm`] in aerospace axes and SI units; its DLL crate calls
//! [`export_efm!`] once. The binding converts DCS's raw calls into typed calls,
//! answers DCS's loops, and keeps panics from crossing into DCS.
//!
//! DCS behavior the binding builds on is tagged in the docs: [ED header] for ED's
//! header, [seen in DCS] for a probe run or flight, \[unverified\] otherwise.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod abi;
pub mod axes;
mod efm;
mod export;
#[cfg(feature = "test-support")]
pub mod fake;
mod host;
#[cfg(feature = "test-support")]
pub mod replay;
pub mod trace;
pub mod types;

pub use abi::{ED_HEADER_REVISION, EXPORTS, Export};
pub use efm::Efm;
pub use host::{Host, HostStats};
pub use trace::{Arg, CallRecord};
pub use types::*;

/// This crate's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[doc(hidden)]
pub mod __private {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// The outer panic barrier of each C export. `Host` catches panics from the
    /// `Efm`; this catches anything left, so no unwind reaches DCS.
    #[inline]
    pub fn barrier<R: Default>(f: impl FnOnce() -> R) -> R {
        catch_unwind(AssertUnwindSafe(f)).unwrap_or_default()
    }
}

// The panic barrier needs unwinding: with `panic = "abort"`, `catch_unwind` catches
// nothing and a panic would end DCS. `dll-check` cannot see the panic strategy.
#[cfg(not(panic = "unwind"))]
compile_error!("dcs-efm needs `panic = \"unwind\"`; set it in the profile that builds the DLL");
