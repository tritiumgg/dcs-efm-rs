//! Install and uninstall against temporary Saved Games folders.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use probe_install::{MANIFEST, MISSIONS_DIR, MOD_DIR, install, status, uninstall};

/// A temporary folder, removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("probe-install-{}-{tag}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(p: &Path, bytes: &[u8]) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, bytes).unwrap();
}

/// Every folder and file under `root`, with file contents.
fn snapshot(root: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fn go(root: &Path, dir: &Path, out: &mut BTreeMap<String, Option<Vec<u8>>>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            if p.is_dir() {
                out.insert(rel, None);
                go(root, &p, out);
            } else {
                out.insert(rel, Some(fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    go(root, root, &mut out);
    out
}

/// A staged mod as `mise run probe-mod` leaves it.
fn staged(t: &Temp) -> PathBuf {
    let s = t.0.join("probe-mod");
    write(&s.join("entry.lua"), b"-- entry\n");
    write(&s.join("bin/efm_probe.dll"), &[0x4d, 0x5a, 0, 1, 2, 3]);
    write(
        &s.join("Input/efm-probe/joystick/default.lua"),
        b"-- input\n",
    );
    write(&s.join("Missions/a.miz"), b"PK a");
    write(&s.join("Missions/b.miz"), b"PK b");
    s
}

/// A Saved Games folder with DCS's own files in it.
fn saved(t: &Temp) -> PathBuf {
    let s = t.0.join("Saved Games/DCS");
    write(&s.join("Config/options.lua"), b"options = {}\n");
    write(&s.join("Logs/dcs.log"), b"DCS log\n");
    write(&s.join("Mods/aircraft/other/entry.lua"), b"-- other mod\n");
    write(&s.join("Missions/mine.miz"), b"PK mine");
    s
}

fn log_path(saved: &Path, n: u32) -> PathBuf {
    saved.join(format!("Logs/efm-probe-{n}.log"))
}

#[test]
fn install_then_uninstall_leaves_saved_games_as_it_was() {
    let t = Temp::new("roundtrip");
    let (src, sg) = (staged(&t), saved(&t));
    let before = snapshot(&sg);

    let done = install(&sg, &src).unwrap();
    assert!(done.iter().any(|l| l.contains("efm_probe.dll")), "{done:?}");
    assert_eq!(
        fs::read(sg.join(MOD_DIR).join("entry.lua")).unwrap(),
        b"-- entry\n"
    );
    assert_eq!(
        fs::read(sg.join(MISSIONS_DIR).join("a.miz")).unwrap(),
        b"PK a"
    );
    // Missions stay out of the mod folder.
    assert!(!sg.join(MOD_DIR).join("Missions").exists());
    let manifest = fs::read_to_string(sg.join(MOD_DIR).join(MANIFEST)).unwrap();
    assert!(manifest.contains("dir Missions/efm-probe\n"), "{manifest}");
    assert!(manifest.contains("file 6 Mods/aircraft/efm-probe/bin/efm_probe.dll\n"));
    // Folders that existed before are not the installer's.
    assert!(!manifest.contains("dir Mods/aircraft\n"), "{manifest}");
    let st = status(&sg).unwrap().join("\n");
    assert!(st.contains("manifest: 5 files"), "{st}");
    assert!(st.contains("other files in the probe folders: 0"), "{st}");

    // DCS writes two probe logs while the probe flies.
    write(&log_path(&sg, 1), b"H,format=2,\nC,1\n");
    write(&log_path(&sg, 2), &vec![7u8; 200_000]);
    let logs = Temp::new("roundtrip-logs");
    let dest = logs.0.join("copies");
    uninstall(&sg, Some(&dest)).unwrap();

    assert_eq!(snapshot(&sg), before);
    assert_eq!(
        fs::read(dest.join("efm-probe-1.log")).unwrap(),
        b"H,format=2,\nC,1\n"
    );
    assert_eq!(
        fs::read(dest.join("efm-probe-2.log")).unwrap(),
        vec![7u8; 200_000]
    );
    assert_eq!(snapshot(&dest).len(), 2);
}

#[test]
fn install_creates_missing_parents_and_uninstall_removes_them() {
    let t = Temp::new("bare");
    let src = staged(&t);
    let sg = t.0.join("empty");
    fs::create_dir(&sg).unwrap();
    install(&sg, &src).unwrap();
    let logs = Temp::new("bare-logs");
    uninstall(&sg, Some(&logs.0)).unwrap();
    assert!(snapshot(&sg).is_empty(), "{:?}", snapshot(&sg));
}

#[test]
fn install_refuses_over_a_mod_folder_without_a_manifest() {
    let t = Temp::new("unmanaged");
    let (src, sg) = (staged(&t), saved(&t));
    write(&sg.join(MOD_DIR).join("entry.lua"), b"-- left by hand\n");
    let before = snapshot(&sg);
    let e = install(&sg, &src).unwrap_err();
    assert!(e.message.contains("without a manifest"), "{e}");
    assert_eq!(snapshot(&sg), before);
}

#[test]
fn install_refuses_over_an_existing_mission() {
    let t = Temp::new("mission");
    let (src, sg) = (staged(&t), saved(&t));
    write(&sg.join(MISSIONS_DIR).join("b.miz"), b"someone else's");
    let before = snapshot(&sg);
    let e = install(&sg, &src).unwrap_err();
    assert!(e.message.contains("b.miz"), "{e}");
    assert_eq!(snapshot(&sg), before);
}

#[test]
fn install_refuses_a_second_install() {
    let t = Temp::new("twice");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    let before = snapshot(&sg);
    let e = install(&sg, &src).unwrap_err();
    assert!(e.message.contains("uninstall it first"), "{e}");
    assert_eq!(snapshot(&sg), before);
}

#[test]
fn uninstall_without_logs_to_or_with_logs_to_inside_saved_games_changes_nothing() {
    let t = Temp::new("refuse");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    write(&log_path(&sg, 1), b"log");
    let before = snapshot(&sg);

    let e = uninstall(&sg, None).unwrap_err();
    assert!(e.message.contains("--logs-to"), "{e}");
    assert_eq!(snapshot(&sg), before);

    for inside in [sg.join("Logs/copies"), sg.clone(), sg.join("Logs/../x")] {
        let e = uninstall(&sg, Some(&inside)).unwrap_err();
        assert!(e.message.contains("inside"), "{e}");
        assert_eq!(snapshot(&sg), before);
    }
}

#[test]
fn a_conflicting_file_in_logs_to_stops_the_uninstall_with_nothing_deleted() {
    let t = Temp::new("conflict");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    write(&log_path(&sg, 1), b"first");
    write(&log_path(&sg, 2), b"second");
    let logs = Temp::new("conflict-logs");
    write(&logs.0.join("efm-probe-2.log"), b"other");
    let (before, logs_before) = (snapshot(&sg), snapshot(&logs.0));

    let e = uninstall(&sg, Some(&logs.0)).unwrap_err();
    assert!(e.message.contains("efm-probe-2.log"), "{e}");
    assert_eq!(snapshot(&sg), before);
    assert_eq!(snapshot(&logs.0), logs_before);

    // An identical copy from an earlier attempt is not a conflict.
    write(&logs.0.join("efm-probe-2.log"), b"second");
    uninstall(&sg, Some(&logs.0)).unwrap();
    assert!(!log_path(&sg, 2).exists());
}

#[test]
fn a_file_the_user_added_survives_uninstall_with_its_folder() {
    let t = Temp::new("extra");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    write(&sg.join(MISSIONS_DIR).join("mine.miz"), b"PK user");
    // A listed file that changed size is still removed, and reported.
    write(&sg.join(MISSIONS_DIR).join("a.miz"), b"PK a, edited");
    assert!(status(&sg).unwrap().iter().any(|l| l.contains("mine.miz")));

    let logs = Temp::new("extra-logs");
    let done = uninstall(&sg, Some(&logs.0)).unwrap();
    let report = done.join("\n");
    assert!(
        report.contains("left Missions/efm-probe/mine.miz"),
        "{report}"
    );
    assert!(
        report.contains("left Missions/efm-probe/: not empty"),
        "{report}"
    );
    assert!(
        report.contains("size of Missions/efm-probe/a.miz"),
        "{report}"
    );
    assert_eq!(
        fs::read(sg.join(MISSIONS_DIR).join("mine.miz")).unwrap(),
        b"PK user"
    );
    assert!(!sg.join(MISSIONS_DIR).join("a.miz").exists());
    assert!(!sg.join(MOD_DIR).exists());
}

/// Checks that a stopped uninstall removed no mod file and kept the log that failed.
fn assert_no_mod_file_removed(sg: &Path, failed_log: &Path) {
    assert!(failed_log.exists());
    assert!(sg.join(MOD_DIR).join(MANIFEST).exists());
    assert!(sg.join(MOD_DIR).join("bin/efm_probe.dll").exists());
    assert!(sg.join(MISSIONS_DIR).join("a.miz").exists());
}

#[test]
fn a_log_that_cannot_be_copied_stops_the_uninstall_before_any_mod_file_is_removed() {
    let t = Temp::new("dirlog");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    write(&log_path(&sg, 1), b"ok");
    // A folder with a log's name cannot be copied as a file.
    fs::create_dir_all(log_path(&sg, 2)).unwrap();
    let logs = Temp::new("dirlog-logs");
    let e = uninstall(&sg, Some(&logs.0)).unwrap_err();
    assert!(e.message.contains("efm-probe-2.log"), "{e}");
    assert!(e.message.contains("before removing any mod file"), "{e}");
    assert_no_mod_file_removed(&sg, &log_path(&sg, 2));
    // The log before it was copied and checked, so it was moved.
    assert_eq!(fs::read(logs.0.join("efm-probe-1.log")).unwrap(), b"ok");
    assert!(!log_path(&sg, 1).exists());
    assert!(!logs.0.join("efm-probe-2.log").exists());
}

#[cfg(unix)]
#[test]
fn a_log_that_cannot_be_deleted_stops_the_uninstall_before_any_mod_file_is_removed() {
    use std::os::unix::fs::PermissionsExt;
    let t = Temp::new("rolog");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    write(&log_path(&sg, 1), b"held open");
    // On Unix, a file in a read-only folder cannot be deleted; this stands in for a
    // log the tool cannot delete.
    let logs_dir = sg.join("Logs");
    fs::set_permissions(&logs_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let dest = Temp::new("rolog-logs");
    let e = uninstall(&sg, Some(&dest.0));
    fs::set_permissions(&logs_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let e = e.unwrap_err();
    assert!(e.message.contains("cannot delete it"), "{e}");
    assert_no_mod_file_removed(&sg, &log_path(&sg, 1));
    // The copy stays, and matches, so a second run can finish.
    assert_eq!(
        fs::read(dest.0.join("efm-probe-1.log")).unwrap(),
        b"held open"
    );
    uninstall(&sg, Some(&dest.0)).unwrap();
    assert!(!sg.join(MOD_DIR).exists());
}

#[test]
fn the_command_line_runs_each_command() {
    let t = Temp::new("cli");
    let (src, sg) = (staged(&t), saved(&t));
    let before = snapshot(&sg);
    let run = |args: &[&dyn AsRef<std::ffi::OsStr>]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_probe-install"));
        for a in args {
            c.arg(a);
        }
        c.output().unwrap()
    };
    let o = run(&[&"install", &"--saved-games", &sg, &"--source", &src]);
    assert!(o.status.success(), "{o:?}");
    let o = run(&[&"status", &"--saved-games", &sg]);
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("manifest: 5 files"),
        "{o:?}"
    );
    let o = run(&[&"uninstall", &"--saved-games", &sg]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    let o = run(&[&"uninstall", &"--saved-games", &sg, &"--source", &src]);
    assert_eq!(o.status.code(), Some(2), "{o:?}");
    let logs = Temp::new("cli-logs");
    let o = run(&[&"uninstall", &"--saved-games", &sg, &"--logs-to", &logs.0]);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(snapshot(&sg), before);
}

#[cfg(unix)]
#[test]
fn a_link_in_a_probe_folder_is_reported_and_uninstall_still_lists_what_it_removed() {
    let t = Temp::new("link");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    let outside = t.0.join("outside.miz");
    write(&outside, b"not ours");
    std::os::unix::fs::symlink(&outside, sg.join(MISSIONS_DIR).join("link.miz")).unwrap();

    let st = status(&sg).unwrap().join("\n");
    assert!(
        st.contains("Missions/efm-probe/link.miz: not a regular file"),
        "{st}"
    );

    let logs = Temp::new("link-logs");
    let done = uninstall(&sg, Some(&logs.0)).unwrap().join("\n");
    assert!(done.contains("removed Missions/efm-probe/a.miz"), "{done}");
    assert!(
        done.contains("left Missions/efm-probe/link.miz: not a regular file"),
        "{done}"
    );
    assert!(
        done.contains("left Missions/efm-probe/: not empty"),
        "{done}"
    );
    assert!(!sg.join(MOD_DIR).exists());
    assert_eq!(fs::read(&outside).unwrap(), b"not ours");
}

#[cfg(unix)]
#[test]
fn a_link_in_logs_to_with_a_log_name_stops_the_uninstall_with_nothing_deleted() {
    let t = Temp::new("destlink");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    write(&log_path(&sg, 1), b"only copy");
    let logs = Temp::new("destlink-logs");
    // A link to the log itself would compare equal to it.
    std::os::unix::fs::symlink(log_path(&sg, 1), logs.0.join("efm-probe-1.log")).unwrap();
    let before = snapshot(&sg);
    let e = uninstall(&sg, Some(&logs.0)).unwrap_err();
    assert!(e.message.contains("symbolic link"), "{e}");
    assert_eq!(snapshot(&sg), before);
    assert_eq!(fs::read(log_path(&sg, 1)).unwrap(), b"only copy");
}

#[test]
fn a_part_file_left_in_logs_to_stops_the_uninstall_and_is_kept() {
    let t = Temp::new("part");
    let (src, sg) = (staged(&t), saved(&t));
    install(&sg, &src).unwrap();
    write(&log_path(&sg, 1), b"log");
    let logs = Temp::new("part-logs");
    // Not made by this run, so it stays.
    write(&logs.0.join("efm-probe-1.log.part"), b"someone's file");
    let before = snapshot(&sg);
    let e = uninstall(&sg, Some(&logs.0)).unwrap_err();
    assert!(
        e.message
            .contains("efm-probe-1.log.part exists; move it away first"),
        "{e}"
    );
    assert_eq!(snapshot(&sg), before);
    assert_eq!(
        fs::read(logs.0.join("efm-probe-1.log.part")).unwrap(),
        b"someone's file"
    );
}
