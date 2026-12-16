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

    // Every name in the export name table, forwarders included: DCS looks each
    // function up by name, and a forwarder resolves by name too.
    let exports = (|| -> object::read::Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        if let Some(t) = file.export_table()? {
            for (ptr, _) in t.name_iter() {
                names.insert(String::from_utf8_lossy(t.name_from_pointer(ptr)?).into_owned());
            }
        }
        Ok(names)
    })()
    .unwrap_or_else(|e| {
        problems.push(format!("unreadable export table: {e}"));
        BTreeSet::new()
    });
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

    /// A minimal PE32+ x86-64 image with one `.rdata` section holding an export
    /// table for `exports` and an import table naming each of `imports` (one
    /// function each). `dll` sets `IMAGE_FILE_DLL`.
    fn pe_fixture(dll: bool, exports: &[&str], imports: &[&str]) -> Vec<u8> {
        use object::write::pe::{NtHeaders, Writer};

        // Section contents are laid out at relative offsets, then shifted by the
        // section's virtual address once it is known.
        struct Sec {
            data: Vec<u8>,
            fixups: Vec<usize>, // offsets of u32 RVAs relative to the section
        }
        impl Sec {
            fn here(&self) -> u32 {
                self.data.len() as u32
            }
            fn u32(&mut self, v: u32) {
                self.data.extend_from_slice(&v.to_le_bytes());
            }
            fn rva(&mut self, rel: u32) {
                self.fixups.push(self.data.len());
                self.u32(rel);
            }
            fn str(&mut self, s: &str) -> u32 {
                let at = self.here();
                self.data.extend_from_slice(s.as_bytes());
                self.data.push(0);
                at
            }
            fn align(&mut self) {
                while !self.data.len().is_multiple_of(8) {
                    self.data.push(0);
                }
            }
        }
        let mut s = Sec {
            data: Vec::new(),
            fixups: Vec::new(),
        };

        // Export directory (40 bytes), then the name pointer and ordinal tables.
        let mut names: Vec<&str> = exports.to_vec();
        names.sort_unstable();
        let n = names.len() as u32;
        let exp_dir = s.here();
        s.data.resize(40, 0);
        let funcs = s.here();
        for _ in 0..n {
            s.rva(0); // every function at the section start; never called
        }
        let name_ptrs = s.here();
        s.data.resize((name_ptrs + 4 * n) as usize, 0);
        let ordinals = s.here();
        for i in 0..n {
            s.data.extend_from_slice(&(i as u16).to_le_bytes());
        }
        let dll_name = s.str("fixture.dll");
        let mut name_rvas = Vec::new();
        for name in &names {
            name_rvas.push(s.str(name));
        }
        for (i, r) in name_rvas.into_iter().enumerate() {
            let at = (name_ptrs as usize) + 4 * i;
            s.data[at..at + 4].copy_from_slice(&r.to_le_bytes());
            s.fixups.push(at);
        }
        let dir = exp_dir as usize;
        let put = |d: &mut Vec<u8>, off: usize, v: u32| {
            d[dir + off..dir + off + 4].copy_from_slice(&v.to_le_bytes())
        };
        put(&mut s.data, 12, dll_name);
        put(&mut s.data, 16, 1); // ordinal base
        put(&mut s.data, 20, n);
        put(&mut s.data, 24, n);
        put(&mut s.data, 28, funcs);
        put(&mut s.data, 32, name_ptrs);
        put(&mut s.data, 36, ordinals);
        s.fixups.extend([dir + 12, dir + 28, dir + 32, dir + 36]);
        let exp_size = s.here() - exp_dir;
        s.align();

        // Import descriptors (20 bytes each, null-terminated), then per library a
        // lookup table of one hint/name entry and a null.
        let imp_dir = s.here();
        s.data
            .resize((imp_dir + 20 * (imports.len() as u32 + 1)) as usize, 0);
        s.align();
        for (i, lib) in imports.iter().enumerate() {
            let thunks = s.here();
            s.data.resize((thunks + 16) as usize, 0);
            let hint = s.here();
            s.data.extend_from_slice(&0u16.to_le_bytes());
            s.str("f");
            s.align();
            let lib_name = s.str(lib);
            s.align();
            let t = thunks as usize;
            s.data[t..t + 4].copy_from_slice(&hint.to_le_bytes());
            s.fixups.push(t);
            let d = imp_dir as usize + 20 * i;
            for (off, v) in [(0, thunks), (12, lib_name), (16, thunks)] {
                s.data[d + off..d + off + 4].copy_from_slice(&v.to_le_bytes());
                s.fixups.push(d + off);
            }
        }
        let imp_size = 20 * (imports.len() as u32 + 1);

        let mut out = Vec::new();
        let mut w = Writer::new(true, 0x1000, 0x200, &mut out);
        w.reserve_dos_header_and_stub();
        w.reserve_nt_headers(16);
        w.reserve_section_headers(1);
        let range = w.reserve_rdata_section(s.data.len() as u32);
        let va = range.virtual_address;
        for at in &s.fixups {
            let v = u32::from_le_bytes(s.data[*at..*at + 4].try_into().unwrap()) + va;
            s.data[*at..*at + 4].copy_from_slice(&v.to_le_bytes());
        }
        w.set_data_directory(pe::IMAGE_DIRECTORY_ENTRY_EXPORT, va + exp_dir, exp_size);
        if !imports.is_empty() {
            w.set_data_directory(pe::IMAGE_DIRECTORY_ENTRY_IMPORT, va + imp_dir, imp_size);
        }
        w.write_dos_header_and_stub().unwrap();
        let mut characteristics =
            pe::IMAGE_FILE_EXECUTABLE_IMAGE | pe::IMAGE_FILE_LARGE_ADDRESS_AWARE;
        if dll {
            characteristics |= pe::IMAGE_FILE_DLL;
        }
        w.write_nt_headers(NtHeaders {
            machine: pe::IMAGE_FILE_MACHINE_AMD64,
            time_date_stamp: 0,
            characteristics,
            major_linker_version: 14,
            minor_linker_version: 0,
            address_of_entry_point: 0,
            image_base: 0x1_8000_0000,
            major_operating_system_version: 6,
            minor_operating_system_version: 0,
            major_image_version: 0,
            minor_image_version: 0,
            major_subsystem_version: 6,
            minor_subsystem_version: 0,
            subsystem: pe::IMAGE_SUBSYSTEM_WINDOWS_GUI,
            dll_characteristics: 0,
            size_of_stack_reserve: 0x10_0000,
            size_of_stack_commit: 0x1000,
            size_of_heap_reserve: 0x10_0000,
            size_of_heap_commit: 0x1000,
        });
        w.write_section_headers();
        w.write_section(range.file_offset, &s.data);
        out
    }

    #[test]
    fn passes_a_dll_with_exactly_the_expected_exports() {
        let dll = pe_fixture(true, dcs_efm::EXPORTS, &["KERNEL32.dll"]);
        assert_eq!(check(&dll, dcs_efm::EXPORTS), Vec::<String>::new());
    }

    #[test]
    fn reports_missing_and_extra_exports() {
        let dll = pe_fixture(true, &["ed_fm_simulate", "ed_fm_extra"], &[]);
        assert_eq!(
            check(&dll, &["ed_fm_simulate", "ed_fm_new_call"]),
            [
                "missing export: ed_fm_new_call",
                "extra export: ed_fm_extra"
            ]
        );
    }

    #[test]
    fn reports_forbidden_imports() {
        let dll = pe_fixture(
            true,
            &["ed_fm_simulate"],
            &["KERNEL32.dll", "VCRUNTIME140.dll", "WS2_32.dll"],
        );
        assert_eq!(
            check(&dll, &["ed_fm_simulate"]),
            [
                "forbidden import: VCRUNTIME140.dll",
                "forbidden import: WS2_32.dll"
            ]
        );
    }

    #[test]
    fn reports_a_pe_that_is_not_a_dll() {
        let exe = pe_fixture(false, &["ed_fm_simulate"], &[]);
        assert_eq!(check(&exe, &["ed_fm_simulate"]), ["not a DLL"]);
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
