//! `dll-check <dll>`: checks a built EFM DLL.
//!
//! - It is a PE32+ x86-64 DLL.
//! - Its export table names exactly `dcs_efm::EXPORTS` for `ED_HEADER_REVISION`.
//! - It imports (directly or delay-loaded) no dynamic C runtime (`VCRUNTIME*`,
//!   `MSVCP*`, `api-ms-win-crt-*`, `ucrtbase*`) and no socket library (`ws2_32`,
//!   `wsock32`, `mswsock`).
//!
//! Prints every problem and exits 1 if there is one.

#![deny(unsafe_code)]

use std::collections::BTreeSet;
use std::process::ExitCode;

use object::LittleEndian as LE;
use object::pe;
use object::read::pe::{ImageNtHeaders, PeFile64};
use object::{Object, ObjectKind};

/// Library name prefixes the DLL must not import, lower case.
const FORBIDDEN: [&str; 7] = [
    "vcruntime",
    "msvcp",
    "api-ms-win-crt-",
    "ucrtbase",
    "ws2_32",
    "wsock32",
    "mswsock",
];

fn forbidden(lib: &str) -> bool {
    let l = lib.to_ascii_lowercase();
    FORBIDDEN.iter().any(|p| l.starts_with(p))
}

/// The problems with a DLL file's bytes; empty if it passes.
fn check(data: &[u8], expected: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    let machine = pe::ImageDosHeader::parse(data)
        .ok()
        .and_then(|dos| {
            let mut off = dos.nt_headers_offset().into();
            pe::ImageNtHeaders64::parse(data, &mut off).ok()
        })
        .map(|(nt, _)| nt.file_header().machine.get(LE));
    if machine != Some(pe::IMAGE_FILE_MACHINE_AMD64) {
        return vec!["not a PE32+ x86-64 file".into()];
    }
    let file = match PeFile64::parse(data) {
        Ok(f) => f,
        Err(e) => return vec![format!("unreadable PE file: {e}")],
    };
    if file.kind() != ObjectKind::Dynamic {
        problems.push("not a DLL".into());
    }

    let exports: BTreeSet<String> = match file.exports() {
        Ok(e) => e
            .iter()
            .map(|x| String::from_utf8_lossy(x.name()).into_owned())
            .collect(),
        Err(e) => {
            problems.push(format!("unreadable export table: {e}"));
            BTreeSet::new()
        }
    };
    let expected: BTreeSet<String> = expected.iter().map(|s| (*s).to_owned()).collect();
    for m in expected.difference(&exports) {
        problems.push(format!("missing export: {m}"));
    }
    for x in exports.difference(&expected) {
        problems.push(format!("extra export: {x}"));
    }

    for lib in libraries(&file, data, &mut problems) {
        if forbidden(&lib) {
            problems.push(format!("forbidden import: {lib}"));
        }
    }
    problems
}

/// Every imported library, direct and delay-loaded.
fn libraries(file: &PeFile64<'_>, data: &[u8], problems: &mut Vec<String>) -> BTreeSet<String> {
    let mut libs = BTreeSet::new();
    match file.imports() {
        Ok(i) => libs.extend(
            i.iter()
                .map(|x| String::from_utf8_lossy(x.library()).into_owned()),
        ),
        Err(e) => problems.push(format!("unreadable import table: {e}")),
    }
    let delay = file
        .data_directories()
        .delay_load_import_table(data, &file.section_table());
    let r: object::read::Result<()> = (|| {
        if let Some(t) = delay? {
            let mut d = t.descriptors()?;
            while let Some(desc) = d.next()? {
                let name = t.name(desc.dll_name_rva.get(LE))?;
                libs.insert(String::from_utf8_lossy(name).into_owned());
            }
        }
        Ok(())
    })();
    if let Err(e) = r {
        problems.push(format!("unreadable delay-load import table: {e}"));
    }
    libs
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path] = args.as_slice() else {
        eprintln!("usage: dll-check <dll>");
        return ExitCode::from(2);
    };
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("dll-check: {path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let problems = check(&data, dcs_efm::EXPORTS);
    if problems.is_empty() {
        println!(
            "dll-check: {path}: ok ({} exports for ED header {}, no forbidden imports)",
            dcs_efm::EXPORTS.len(),
            dcs_efm::ED_HEADER_REVISION
        );
        ExitCode::SUCCESS
    } else {
        for p in &problems {
            eprintln!("dll-check: {path}: {p}");
        }
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_files_that_are_not_pe32_plus() {
        assert_eq!(check(b"not a dll", &[]), ["not a PE32+ x86-64 file"]);
        assert_eq!(check(&[], &[]), ["not a PE32+ x86-64 file"]);
    }

    #[test]
    fn reports_missing_and_extra_exports_of_a_built_dll() {
        // Runs after `mise run probe-dll` has built the probe; skipped otherwise.
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/x86_64-pc-windows-msvc/release/efm_probe.dll"
        );
        let Ok(data) = std::fs::read(path) else {
            return;
        };
        assert_eq!(check(&data, dcs_efm::EXPORTS), Vec::<String>::new());
        let mut fewer = dcs_efm::EXPORTS.to_vec();
        fewer.retain(|n| *n != "ed_fm_simulate");
        fewer.push("ed_fm_new_call");
        assert_eq!(
            check(&data, &fewer),
            [
                "missing export: ed_fm_new_call",
                "extra export: ed_fm_simulate"
            ]
        );
    }

    #[test]
    fn forbidden_names_match_case_insensitively() {
        for lib in [
            "VCRUNTIME140.dll",
            "vcruntime140_1.dll",
            "MSVCP140.dll",
            "api-ms-win-crt-runtime-l1-1-0.dll",
            "ucrtbase.dll",
            "WS2_32.dll",
            "wsock32.dll",
            "MSWSOCK.dll",
        ] {
            assert!(forbidden(lib), "{lib}");
        }
        for lib in ["KERNEL32.dll", "ntdll.dll", "bcryptprimitives.dll"] {
            assert!(!forbidden(lib), "{lib}");
        }
    }
}
