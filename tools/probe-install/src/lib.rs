//! Installs the probe mod and its missions in a DCS Saved Games folder, and removes
//! exactly what it installed.
//!
//! Paths are relative to the Saved Games folder (`<saved>`), such as
//! `<user>\Saved Games\DCS`:
//!
//! - the mod goes to [`MOD_DIR`], from a staged mod folder (`target/probe-mod/`)
//!   without its `Missions/` folder;
//! - each `Missions/*.miz` of the staged mod goes to [`MISSIONS_DIR`];
//! - the probe writes its logs as `Logs/efm-probe-*.log`.
//!
//! [`install`] writes a manifest, [`MANIFEST`] in [`MOD_DIR`]: a text file with one
//! entry per line. Its first line is [`MANIFEST_HEADER`]; then `dir <path>` for each
//! folder it created, parents first, and `file <bytes> <path>` for each file it
//! copied. Paths use `/`.
//!
//! [`uninstall`] moves the probe logs out first: it copies each one, compares the copy
//! with the log byte for byte, and deletes the log only then. On Windows it first
//! opens each log with a share mode that lets no other program read or write it, and
//! holds that handle through the copy, the comparison and the delete; if another
//! program has the log open, the open fails and uninstall reports it. The probe DLL
//! writes its log through a handle it opens for append with the default share modes
//! and keeps open while it is loaded, so this open fails while the DLL holds the log.
//! When DCS unloads the DLL, and so releases the log, is \[unverified\]. If a log
//! cannot be opened, copied, compared or deleted, uninstall stops before it removes
//! any mod file. It then removes only the files the manifest lists, the manifest, and
//! each folder the manifest lists once it is empty.

#![deny(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// The mod folder, relative to `<saved>`.
pub const MOD_DIR: &str = "Mods/aircraft/efm-probe";
/// The missions folder, relative to `<saved>`.
pub const MISSIONS_DIR: &str = "Missions/efm-probe";
/// The DCS logs folder, relative to `<saved>`.
pub const LOGS_DIR: &str = "Logs";
/// The manifest's file name, in [`MOD_DIR`].
pub const MANIFEST: &str = "probe-install.manifest";
/// The manifest's first line.
pub const MANIFEST_HEADER: &str = "probe-install manifest 1";

/// Why a command failed. `done` lists what it changed before it stopped.
#[derive(Debug)]
pub struct Error {
    /// What went wrong.
    pub message: String,
    /// What the command did before it stopped, one line each.
    pub done: Vec<String>,
}

impl Error {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            done: Vec::new(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

fn io_err(what: &str, path: &Path, e: io::Error) -> Error {
    Error::new(format!("{what} {}: {e}", path.display()))
}

/// What the manifest lists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    /// Folders install created, parents first, relative to `<saved>`.
    pub dirs: Vec<String>,
    /// Files install copied and their byte counts, relative to `<saved>`.
    pub files: Vec<(String, u64)>,
}

impl Manifest {
    /// The manifest's text.
    pub fn to_text(&self) -> String {
        let mut s = format!("{MANIFEST_HEADER}\n");
        for d in &self.dirs {
            s += &format!("dir {d}\n");
        }
        for (f, n) in &self.files {
            s += &format!("file {n} {f}\n");
        }
        s
    }

    /// Parses a manifest. Every path must lie under the probe folders (or be one of
    /// their parents, for a folder), so a changed manifest cannot name other files.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines();
        if lines.next() != Some(MANIFEST_HEADER) {
            return Err(format!("the first line is not {MANIFEST_HEADER:?}"));
        }
        let mut m = Manifest::default();
        for (i, line) in lines.enumerate() {
            let n = i + 2;
            if let Some(d) = line.strip_prefix("dir ") {
                if !dir_allowed(d) {
                    return Err(format!("line {n}: not a probe folder: {d:?}"));
                }
                m.dirs.push(d.to_owned());
            } else if let Some(rest) = line.strip_prefix("file ") {
                let (bytes, f) = rest
                    .split_once(' ')
                    .ok_or_else(|| format!("line {n}: expected `file <bytes> <path>`"))?;
                let bytes = bytes
                    .parse()
                    .map_err(|_| format!("line {n}: not a byte count: {bytes:?}"))?;
                if !file_allowed(f) {
                    return Err(format!("line {n}: not a file in a probe folder: {f:?}"));
                }
                m.files.push((f.to_owned(), bytes));
            } else {
                return Err(format!("line {n}: expected `dir` or `file`: {line:?}"));
            }
        }
        Ok(m)
    }
}

/// True if `p` is a relative path of plain names joined by `/`.
fn plain(p: &str) -> bool {
    !p.is_empty()
        && p.split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains(['\\', ':']))
}

fn under(p: &str, dir: &str) -> bool {
    p.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
}

fn file_allowed(p: &str) -> bool {
    plain(p) && (under(p, MOD_DIR) || under(p, MISSIONS_DIR))
}

fn dir_allowed(p: &str) -> bool {
    let parents = ["Mods", "Mods/aircraft", MOD_DIR, "Missions", MISSIONS_DIR];
    plain(p) && (parents.contains(&p) || under(p, MOD_DIR))
}

/// `<saved>` joined with a `/`-separated relative path.
fn at(saved: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(saved.to_path_buf(), |p, c| p.join(c))
}

fn manifest_path(saved: &Path) -> PathBuf {
    at(saved, MOD_DIR).join(MANIFEST)
}

fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

fn check_saved(saved: &Path) -> Result<(), Error> {
    match fs::metadata(saved) {
        Ok(m) if m.is_dir() => Ok(()),
        Ok(_) => Err(Error::new(format!("{} is not a folder", saved.display()))),
        Err(e) => Err(io_err("cannot read", saved, e)),
    }
}

fn read_manifest(saved: &Path) -> Result<Option<Manifest>, Error> {
    let p = manifest_path(saved);
    match fs::read_to_string(&p) {
        Ok(t) => Manifest::parse(&t)
            .map(Some)
            .map_err(|e| Error::new(format!("{}: {e}", p.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err("cannot read", &p, e)),
    }
}

/// One file to copy: its source and its path relative to `<saved>`.
struct Copy {
    from: PathBuf,
    to: String,
}

/// Files found under a folder, and what could not be listed. [`walk`] gives paths
/// relative to the folder it walks; [`extra_files`] gives them relative to `<saved>`.
#[derive(Default)]
struct Walk {
    /// Regular files, as `/`-separated paths, sorted.
    files: Vec<String>,
    /// What it could not list or skipped, such as a symbolic link or a name that is
    /// not plain UTF-8: a path (empty for the walked folder itself) and the reason.
    problems: Vec<(String, String)>,
}

/// Lists the regular files under `dir`. It does not follow symbolic links.
fn walk(dir: &Path) -> Walk {
    fn go(base: &Path, rel: &str, out: &mut Walk) {
        let dir = if rel.is_empty() {
            base.to_path_buf()
        } else {
            at(base, rel)
        };
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) => {
                return out
                    .problems
                    .push((rel.to_owned(), format!("cannot list: {e}")));
            }
        };
        let mut names = Vec::new();
        for e in entries {
            match e.map(|e| e.file_name().into_string()) {
                Ok(Ok(name)) => names.push(name),
                Ok(Err(n)) => out.problems.push((
                    rel.to_owned(),
                    format!("holds a name that is not UTF-8: {n:?}"),
                )),
                Err(e) => out
                    .problems
                    .push((rel.to_owned(), format!("cannot list: {e}"))),
            }
        }
        names.sort();
        for name in names {
            let r = if rel.is_empty() {
                name.clone()
            } else {
                format!("{rel}/{name}")
            };
            if !plain(&r) || name.contains('\n') {
                out.problems.push((r, "unsupported file name".to_owned()));
                continue;
            }
            match fs::symlink_metadata(at(base, &r)) {
                Ok(m) if m.is_dir() => go(base, &r, out),
                Ok(m) if m.is_file() => out.files.push(r),
                Ok(_) => out
                    .problems
                    .push((r, "not a regular file or folder".to_owned())),
                Err(e) => out.problems.push((r, format!("cannot read: {e}"))),
            }
        }
    }
    let mut out = Walk::default();
    go(dir, "", &mut out);
    out
}

/// The files to copy from a staged mod folder.
fn plan(source: &Path) -> Result<Vec<Copy>, Error> {
    let m = fs::metadata(source).map_err(|e| io_err("cannot read", source, e))?;
    if !m.is_dir() {
        return Err(Error::new(format!("{} is not a folder", source.display())));
    }
    let mut copies = Vec::new();
    let mut missions = 0;
    let w = walk(source);
    if let Some((rel, why)) = w.problems.first() {
        return Err(Error::new(format!("{}: {why}", at(source, rel).display())));
    }
    for rel in w.files {
        if rel == MANIFEST {
            return Err(Error::new(format!(
                "the source holds a file named {MANIFEST}"
            )));
        }
        let from = at(source, &rel);
        if let Some(m) = rel.strip_prefix("Missions/") {
            // Only the `.miz` files directly in `Missions/` ship; `Missions/src` and
            // anything else there stays behind.
            if !m.contains('/') && m.ends_with(".miz") {
                copies.push(Copy {
                    from,
                    to: format!("{MISSIONS_DIR}/{m}"),
                });
                missions += 1;
            }
        } else {
            copies.push(Copy {
                from,
                to: format!("{MOD_DIR}/{rel}"),
            });
        }
    }
    if !copies
        .iter()
        .any(|c| c.to == format!("{MOD_DIR}/entry.lua"))
    {
        return Err(Error::new(format!(
            "{} has no entry.lua: not a staged mod folder",
            source.display()
        )));
    }
    if missions == 0 {
        return Err(Error::new(format!(
            "{} has no Missions/*.miz",
            source.display()
        )));
    }
    Ok(copies)
}

/// Removes what a failed install made, newest first. Best effort.
fn roll_back(saved: &Path, m: &Manifest) {
    for (f, _) in m.files.iter().rev() {
        let _ = fs::remove_file(at(saved, f));
    }
    let _ = fs::remove_file(manifest_path(saved));
    for d in m.dirs.iter().rev() {
        let _ = fs::remove_dir(at(saved, d));
    }
}

/// Installs the staged mod folder `source` in `saved`. Refuses, changing nothing, if
/// a manifest exists, if the mod folder exists, or if any file it would write exists.
/// Returns what it did, one line each.
pub fn install(saved: &Path, source: &Path) -> Result<Vec<String>, Error> {
    check_saved(saved)?;
    if read_manifest(saved)?.is_some() || exists(&manifest_path(saved)) {
        return Err(Error::new(format!(
            "the probe is already installed ({MOD_DIR}/{MANIFEST} exists); uninstall it first"
        )));
    }
    let mod_dir = at(saved, MOD_DIR);
    if exists(&mod_dir) {
        return Err(Error::new(format!(
            "{} exists without a manifest; remove it by hand first",
            mod_dir.display()
        )));
    }
    let copies = plan(source)?;
    let taken: Vec<_> = copies
        .iter()
        .map(|c| at(saved, &c.to))
        .filter(|p| exists(p))
        .collect();
    if !taken.is_empty() {
        let list: Vec<_> = taken.iter().map(|p| p.display().to_string()).collect();
        return Err(Error::new(format!(
            "these files exist already: {}",
            list.join(", ")
        )));
    }

    let mut m = Manifest::default();
    let result = (|| -> Result<(), Error> {
        for c in &copies {
            let parent = c.to.rsplit_once('/').map_or("", |(p, _)| p);
            let mut d = String::new();
            for part in parent.split('/') {
                if !d.is_empty() {
                    d.push('/');
                }
                d.push_str(part);
                let p = at(saved, &d);
                if !exists(&p) {
                    fs::create_dir(&p).map_err(|e| io_err("cannot create", &p, e))?;
                    m.dirs.push(d.clone());
                }
            }
            let to = at(saved, &c.to);
            // `create_new` refuses a file that appeared since the check above.
            let mut out = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&to)
                .map_err(|e| io_err("cannot create", &to, e))?;
            m.files.push((c.to.clone(), 0));
            let mut inp = fs::File::open(&c.from).map_err(|e| io_err("cannot read", &c.from, e))?;
            let n = io::copy(&mut inp, &mut out).map_err(|e| io_err("cannot write", &to, e))?;
            out.sync_all().map_err(|e| io_err("cannot write", &to, e))?;
            if let Some(last) = m.files.last_mut() {
                last.1 = n;
            }
        }
        let p = manifest_path(saved);
        fs::write(&p, m.to_text()).map_err(|e| io_err("cannot write", &p, e))
    })();
    if let Err(e) = result {
        roll_back(saved, &m);
        return Err(Error {
            message: format!("{e}; removed what this install had written"),
            done: Vec::new(),
        });
    }
    let mut done: Vec<_> = m.dirs.iter().map(|d| format!("created {d}/")).collect();
    done.extend(
        m.files
            .iter()
            .map(|(f, n)| format!("installed {f} ({n} bytes)")),
    );
    done.push(format!("wrote {MOD_DIR}/{MANIFEST}"));
    Ok(done)
}

/// `p` made absolute with its symbolic links resolved, for the part of it that
/// exists; the rest is appended as written.
fn resolve(p: &Path) -> Result<PathBuf, Error> {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| Error::new(format!("cannot read the current folder: {e}")))?
            .join(p)
    };
    let mut rest = Vec::new();
    let mut base = abs.as_path();
    loop {
        match fs::canonicalize(base) {
            Ok(mut c) => {
                for part in rest.iter().rev() {
                    c.push(part);
                }
                return Ok(c);
            }
            Err(_) => {
                let name = base.file_name();
                match (base.parent(), name) {
                    (Some(parent), Some(name)) => {
                        rest.push(name.to_owned());
                        base = parent;
                    }
                    _ => return Err(Error::new(format!("cannot resolve {}", p.display()))),
                }
            }
        }
    }
}

/// The probe logs in `<saved>/Logs`, sorted by name.
fn probe_logs(saved: &Path) -> Result<Vec<String>, Error> {
    let dir = at(saved, LOGS_DIR);
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err("cannot list", &dir, e)),
    };
    let mut logs = Vec::new();
    for e in entries {
        let e = e.map_err(|e| io_err("cannot list", &dir, e))?;
        if let Ok(name) = e.file_name().into_string()
            && name.starts_with("efm-probe-")
            && name.ends_with(".log")
        {
            logs.push(name);
        }
    }
    logs.sort();
    Ok(logs)
}

/// True if the two files hold the same bytes. Reads both in pieces.
fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    same_content(&mut fs::File::open(a)?, &mut fs::File::open(b)?)
}

/// True if the two open files hold the same bytes, read from their current
/// positions. Reads both in pieces.
fn same_content(fa: &mut fs::File, fb: &mut fs::File) -> io::Result<bool> {
    if fa.metadata()?.len() != fb.metadata()?.len() {
        return Ok(false);
    }
    let (mut ba, mut bb) = (vec![0u8; 1 << 16], vec![0u8; 1 << 16]);
    loop {
        let n = read_full(fa, &mut ba)?;
        let m = read_full(fb, &mut bb)?;
        if n != m || ba[..n] != bb[..m] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

fn read_full(f: &mut fs::File, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

/// Opens a log for reading so that no other program can read or write it while the
/// handle is open, and fails if another program has it open. It shares only delete
/// access, so this program can still delete the log through its path.
#[cfg(windows)]
fn open_log(from: &Path) -> Result<fs::File, String> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_DELETE: u32 = 0x4;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_DELETE)
        .open(from)
        .map_err(|e| {
            if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) {
                format!("another program has it open, such as the probe DLL in a running DCS: {e}")
            } else {
                format!("cannot open it: {e}")
            }
        })
}

/// Opens a log for reading. Unix has no share modes, so this cannot tell whether
/// another program has it open.
#[cfg(not(windows))]
fn open_log(from: &Path) -> Result<fs::File, String> {
    fs::File::open(from).map_err(|e| format!("cannot open it: {e}"))
}

/// Refuses a `dest` that is a symbolic link: it could point at the log itself, so
/// the comparison would pass with no copy made.
fn check_not_link(dest: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dest) {
        Ok(m) if m.file_type().is_symlink() => Err(format!(
            "{} is a symbolic link; move it away first",
            dest.display()
        )),
        _ => Ok(()),
    }
}

/// Copies one log to `dest`, checks the copy byte for byte, then deletes the log, all
/// through one handle opened by [`open_log`].
fn move_log(from: &Path, dest: &Path) -> Result<(), String> {
    use std::io::{Seek, SeekFrom};
    check_not_link(dest)?;
    let mut log = open_log(from)?;
    if !exists(dest) {
        let mut part = dest.as_os_str().to_owned();
        part.push(".part");
        let part = PathBuf::from(part);
        let mut out = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
        {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(format!("{} exists; move it away first", part.display()));
            }
            Err(e) => return Err(format!("cannot create {}: {e}", part.display())),
        };
        // From here this run created `part`, so it removes it on failure.
        let copied = io::copy(&mut log, &mut out).and_then(|_| out.sync_all());
        drop(out);
        if let Err(e) = copied {
            let _ = fs::remove_file(&part);
            return Err(format!("cannot copy it to {}: {e}", part.display()));
        }
        fs::rename(&part, dest).map_err(|e| format!("cannot rename {}: {e}", part.display()))?;
    }
    let same = log
        .seek(SeekFrom::Start(0))
        .and_then(|_| same_content(&mut log, &mut fs::File::open(dest)?));
    match same {
        Ok(true) => {}
        Ok(false) => return Err(format!("its copy {} differs", dest.display())),
        Err(e) => return Err(format!("cannot compare it with {}: {e}", dest.display())),
    }
    let deleted = fs::remove_file(from).map_err(|e| format!("cannot delete it: {e}"));
    drop(log);
    deleted
}

/// Moves the probe logs to `logs_to`, then removes what the manifest lists. Refuses,
/// changing nothing, without `logs_to`, with `logs_to` inside `saved`, without a
/// manifest, or if `logs_to` holds a file named as a log with other content. Returns
/// what it did, one line each, including the files it found and left.
pub fn uninstall(saved: &Path, logs_to: Option<&Path>) -> Result<Vec<String>, Error> {
    let logs_to = logs_to.ok_or_else(|| {
        Error::new("--logs-to <dir> is required: uninstall moves the probe logs there first")
    })?;
    check_saved(saved)?;
    let saved_abs = resolve(saved)?;
    let dest = resolve(logs_to)?;
    if dest.starts_with(&saved_abs) {
        return Err(Error::new(format!(
            "--logs-to {} lies inside {}; choose a folder outside it",
            logs_to.display(),
            saved.display()
        )));
    }
    let m = read_manifest(saved)?.ok_or_else(|| {
        Error::new(format!(
            "{MOD_DIR}/{MANIFEST} does not exist: nothing installed by probe-install"
        ))
    })?;
    let logs = probe_logs(saved)?;
    let logs_dir = at(saved, LOGS_DIR);
    for name in &logs {
        let d = dest.join(name);
        check_not_link(&d).map_err(Error::new)?;
        if exists(&d) {
            let same = same_bytes(&logs_dir.join(name), &d).unwrap_or(false);
            if !same {
                return Err(Error::new(format!(
                    "{} exists and differs from the log {name}; move it away first",
                    d.display()
                )));
            }
        }
    }

    let mut done = Vec::new();
    if !logs.is_empty() {
        fs::create_dir_all(&dest).map_err(|e| io_err("cannot create", &dest, e))?;
    }
    for name in &logs {
        let from = logs_dir.join(name);
        if let Err(e) = move_log(&from, &dest.join(name)) {
            return Err(Error {
                message: format!(
                    "log {}: {e}; stopped before removing any mod file",
                    from.display()
                ),
                done,
            });
        }
        done.push(format!(
            "moved {LOGS_DIR}/{name} to {} (copy checked byte for byte)",
            dest.join(name).display()
        ));
    }

    let mut failed = false;
    let listed: BTreeSet<&str> = m.files.iter().map(|(f, _)| f.as_str()).collect();
    for (f, bytes) in &m.files {
        let p = at(saved, f);
        match fs::symlink_metadata(&p) {
            Err(_) => done.push(format!("missing {f}")),
            Ok(md) if !md.is_file() => {
                done.push(format!("left {f}: not a regular file"));
                failed = true;
            }
            Ok(md) => {
                if md.len() != *bytes {
                    done.push(format!(
                        "size of {f} is {} bytes, not {bytes}; removing it anyway",
                        md.len()
                    ));
                }
                match fs::remove_file(&p) {
                    Ok(()) => done.push(format!("removed {f}")),
                    Err(e) => {
                        done.push(format!("cannot remove {f}: {e}"));
                        failed = true;
                    }
                }
            }
        }
    }
    let Walk {
        files: extra,
        problems,
    } = extra_files(saved, &listed);
    for f in extra {
        done.push(format!("left {f}: not installed by probe-install"));
    }
    for (f, why) in problems {
        done.push(format!("left {f}: {why}"));
    }
    if failed {
        return Err(Error {
            message: format!("some listed files remain; kept {MOD_DIR}/{MANIFEST}"),
            done,
        });
    }
    let mp = manifest_path(saved);
    fs::remove_file(&mp).map_err(|e| Error {
        message: format!("cannot remove {}: {e}", mp.display()),
        done: done.clone(),
    })?;
    done.push(format!("removed {MOD_DIR}/{MANIFEST}"));
    for d in m.dirs.iter().rev() {
        match fs::remove_dir(at(saved, d)) {
            Ok(()) => done.push(format!("removed {d}/")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => done.push(format!("left {d}/: not empty")),
        }
    }
    Ok(done)
}

/// Files in the probe folders that are neither listed nor the manifest, and what
/// the walk of those folders could not list or skipped, as a [`Walk`] with paths
/// relative to `<saved>`.
fn extra_files(saved: &Path, listed: &BTreeSet<&str>) -> Walk {
    let (mut extra, mut problems) = (Vec::new(), Vec::new());
    for dir in [MOD_DIR, MISSIONS_DIR] {
        let p = at(saved, dir);
        match fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => {
                problems.push((dir.to_owned(), "not a folder".to_owned()));
                continue;
            }
            Err(_) => continue,
        }
        let w = walk(&p);
        for rel in w.files {
            let f = format!("{dir}/{rel}");
            if !listed.contains(f.as_str()) && f != format!("{MOD_DIR}/{MANIFEST}") {
                extra.push(f);
            }
        }
        for (rel, why) in w.problems {
            let f = if rel.is_empty() {
                dir.to_owned()
            } else {
                format!("{dir}/{rel}")
            };
            problems.push((f, why));
        }
    }
    Walk {
        files: extra,
        problems,
    }
}

/// Describes what is installed: the manifest's files and whether each exists, other
/// files in the probe folders, and the probe logs. One line each.
pub fn status(saved: &Path) -> Result<Vec<String>, Error> {
    check_saved(saved)?;
    let mut out = Vec::new();
    let m = read_manifest(saved)?;
    let listed: BTreeSet<&str> = m
        .iter()
        .flat_map(|m| m.files.iter().map(|(f, _)| f.as_str()))
        .collect();
    match &m {
        None => out.push(format!("no manifest: {MOD_DIR}/{MANIFEST} does not exist")),
        Some(m) => {
            out.push(format!("manifest: {} files", m.files.len()));
            for (f, bytes) in &m.files {
                let state = match fs::symlink_metadata(at(saved, f)) {
                    Err(_) => "missing".to_owned(),
                    Ok(md) if !md.is_file() => "not a regular file".to_owned(),
                    Ok(md) if md.len() != *bytes => {
                        format!("present, {} bytes, not {bytes}", md.len())
                    }
                    Ok(_) => "present".to_owned(),
                };
                out.push(format!("  {f} ({bytes} bytes): {state}"));
            }
        }
    }
    let Walk {
        files: extra,
        problems,
    } = extra_files(saved, &listed);
    out.push(format!("other files in the probe folders: {}", extra.len()));
    out.extend(extra.iter().map(|f| format!("  {f}")));
    if !problems.is_empty() {
        out.push(format!(
            "not checked in the probe folders: {}",
            problems.len()
        ));
        out.extend(problems.iter().map(|(f, why)| format!("  {f}: {why}")));
    }
    let logs = probe_logs(saved)?;
    out.push(format!("probe logs: {}", logs.len()));
    out.extend(logs.iter().map(|l| format!("  {LOGS_DIR}/{l}")));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_whose_copy_differs_is_not_deleted() {
        let dir = std::env::temp_dir().join(format!("probe-install-unit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (log, copy) = (dir.join("efm-probe-1.log"), dir.join("copy.log"));
        fs::write(&log, b"abcd").unwrap();
        // Same length, other bytes: only a byte-for-byte comparison catches it.
        fs::write(&copy, b"abce").unwrap();
        let e = move_log(&log, &copy).unwrap_err();
        assert!(e.contains("differs"), "{e}");
        assert_eq!(fs::read(&log).unwrap(), b"abcd");
        fs::write(&copy, b"abcd").unwrap();
        move_log(&log, &copy).unwrap();
        assert!(!log.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_manifest_cannot_name_files_outside_the_probe_folders() {
        let ok = format!("{MANIFEST_HEADER}\ndir Missions/efm-probe\nfile 3 {MOD_DIR}/entry.lua\n");
        assert_eq!(Manifest::parse(&ok).unwrap().to_text(), ok);
        for bad in [
            "file 3 Config/options.lua",
            "file 3 Mods/aircraft/efm-probe/../other/entry.lua",
            "file 3 /etc/passwd",
            "file x Mods/aircraft/efm-probe/entry.lua",
            "dir Config",
            "dir Missions/other",
            "remove Mods",
        ] {
            assert!(
                Manifest::parse(&format!("{MANIFEST_HEADER}\n{bad}\n")).is_err(),
                "{bad}"
            );
        }
        assert!(Manifest::parse("dir Mods\n").is_err());
    }
}
