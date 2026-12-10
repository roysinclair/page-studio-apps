//! Page Sweep core: finds old Claude session data (job scratch folders, session temp folders,
//! scratchpads, loose temp files, transcripts and edit history), explains what each item is and
//! what deleting it would cost, and deletes it only after re-checking everything.
//!
//! The pure logic (classification, severity, path safety, fingerprints, the walk, the delete) takes
//! an explicit [`Roots`] value and an explicit "probes" snapshot (which processes are alive, which
//! files are open, what time it is), so tests run against temporary folders and never touch the
//! real `~/.claude` or `/private/tmp`. Only [`scan_system`] and the Tauri commands at the bottom
//! look at the real machine.
//!
//! See `docs/sweep/design.md` for the rules this implements.
#![allow(dead_code)]

use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use tauri::{AppHandle, Manager, State};

/// The only app allowed to call the commands below.
pub const SWEEP_ID: &str = "io.github.roysinclair.pagesweep";

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
/// A walk stops here and marks the item "partial".
pub(crate) const MAX_WALK_ENTRIES: u64 = 2_000_000;
const DETAIL_CHILDREN: usize = 50;
const LISTING_ENTRIES: usize = 200;

/* ------------------------------------------------------------------------------------------ */
/*  Platform helpers                                                                           */
/* ------------------------------------------------------------------------------------------ */

pub(crate) mod sys {
    use std::fs::Metadata;
    use std::path::Path;

    #[cfg(unix)]
    pub fn blocks_bytes(md: &Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        md.blocks() * 512
    }
    #[cfg(not(unix))]
    pub fn blocks_bytes(md: &Metadata) -> u64 {
        md.len().div_ceil(4096) * 4096
    }

    #[cfg(unix)]
    pub fn dev(md: &Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        md.dev()
    }
    #[cfg(not(unix))]
    pub fn dev(_md: &Metadata) -> u64 {
        0
    }

    #[cfg(unix)]
    pub fn ino(md: &Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        md.ino()
    }
    #[cfg(not(unix))]
    pub fn ino(_md: &Metadata) -> u64 {
        0
    }

    #[cfg(unix)]
    pub fn nlink(md: &Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        md.nlink()
    }
    #[cfg(not(unix))]
    pub fn nlink(_md: &Metadata) -> u64 {
        1
    }

    #[cfg(unix)]
    pub fn mtime_ms(md: &Metadata) -> i64 {
        use std::os::unix::fs::MetadataExt;
        md.mtime() * 1000 + md.mtime_nsec() / 1_000_000
    }
    #[cfg(not(unix))]
    pub fn mtime_ms(md: &Metadata) -> i64 {
        md.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    #[cfg(unix)]
    pub fn current_uid() -> u32 {
        // SAFETY: getuid has no preconditions and cannot fail.
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    pub fn current_uid() -> u32 {
        0
    }

    #[cfg(unix)]
    pub fn owned_by_me(md: &Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        md.uid() == current_uid()
    }
    #[cfg(not(unix))]
    pub fn owned_by_me(_md: &Metadata) -> bool {
        true
    }

    /// Makes a folder we own readable, writable and searchable so its contents can be removed.
    #[cfg(unix)]
    pub fn make_dir_usable(path: &Path, md: &Metadata) {
        use std::os::unix::fs::PermissionsExt;
        let mode = md.permissions().mode();
        if mode & 0o700 != 0o700 && owned_by_me(md) {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode | 0o700));
        }
    }
    #[cfg(not(unix))]
    pub fn make_dir_usable(_path: &Path, _md: &Metadata) {}

    /// (total, free) bytes of the volume holding `path`.
    #[cfg(unix)]
    #[allow(clippy::unnecessary_cast)]
    pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: `st` is a plain C struct that statvfs fills in; `c` is a valid C string.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        let frsize = st.f_frsize as u64;
        Some((st.f_blocks as u64 * frsize, st.f_bavail as u64 * frsize))
    }
    #[cfg(not(unix))]
    pub fn disk_space(_path: &Path) -> Option<(u64, u64)> {
        None
    }

    /// Seconds east of UTC in the local time zone at the given moment.
    #[cfg(unix)]
    pub fn utc_offset_secs(at_ms: i64) -> i64 {
        let t = (at_ms.div_euclid(1000)) as libc::time_t;
        // SAFETY: localtime_r fills `tm` from `t`; both are valid for the call.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
            0
        } else {
            tm.tm_gmtoff as i64
        }
    }
    #[cfg(not(unix))]
    pub fn utc_offset_secs(_at_ms: i64) -> i64 {
        0
    }

    /// True if a process with this pid exists (even one we may not signal).
    #[cfg(unix)]
    pub fn pid_exists(pid: i64) -> bool {
        if pid <= 0 || pid > i32::MAX as i64 {
            return false;
        }
        // SAFETY: signal 0 only checks for existence.
        let r = unsafe { libc::kill(pid as i32, 0) };
        r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(not(unix))]
    pub fn pid_exists(_pid: i64) -> bool {
        false
    }
}

/* ------------------------------------------------------------------------------------------ */
/*  Types                                                                                      */
/* ------------------------------------------------------------------------------------------ */

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Job,
    SessionTemp,
    Scratchpad,
    Loose,
    Transcript,
    FileHistory,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Job => "job",
            Source::SessionTemp => "session-temp",
            Source::Scratchpad => "scratchpad",
            Source::Loose => "loose",
            Source::Transcript => "transcript",
            Source::FileHistory => "file-history",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    InUse,
    High,
    Medium,
    Low,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::InUse => "in-use",
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnerKind {
    Session,
    Job,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Owner {
    pub kind: OwnerKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub live: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct InUse {
    pub pid: i64,
    pub command: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub source: Source,
    pub path: String,
    pub label: String,
    pub bytes: u64,
    pub files: u64,
    pub last_write: i64,
    pub partial: bool,
    pub owner: Owner,
    pub in_use_by: Vec<InUse>,
    pub severity: Severity,
    pub what: String,
    pub lose: String,
    pub knock_on: String,
    pub fingerprint: String,
}

/// A live (or recently live) Claude session, as shown at the top of the page.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub pid: i64,
    pub session_id: String,
    pub name: Option<String>,
    pub cwd: Option<String>,
    pub status: Option<String>,
    pub started_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub idle_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobInfo {
    pub id: String,
    pub session_id: Option<String>,
    pub name: Option<String>,
    pub state: Option<String>,
    pub detail: Option<String>,
    pub cwd: Option<String>,
    pub updated_at: Option<i64>,
    pub live: bool,
    pub tasks: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub scanned_at: i64,
    pub items: Vec<Item>,
    pub live_sessions: Vec<SessionInfo>,
    pub jobs: Vec<JobInfo>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Disk {
    pub total: u64,
    pub free: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub boot_time: i64,
    pub now: i64,
    pub disk: Disk,
    pub platform_supported: bool,
    /// `<tmp>`: `/private/tmp` on macOS, `/tmp` on Linux, or `$CLAUDE_CODE_TMPDIR`.
    pub tmp_root: String,
    /// `<tmp>/claude-<uid>`: the folder that is actually scanned.
    pub claude_tmp: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Child {
    pub name: String,
    pub bytes: u64,
    pub files: u64,
    #[serde(rename = "lastWrite")]
    pub last_write: i64,
    pub dir: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Detail {
    pub id: String,
    pub children: Vec<Child>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeleteResult {
    pub id: String,
    pub ok: bool,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteOutcome {
    pub results: Vec<DeleteResult>,
    pub freed_bytes: u64,
    pub disk_free: u64,
}

/* ------------------------------------------------------------------------------------------ */
/*  Roots                                                                                      */
/* ------------------------------------------------------------------------------------------ */

/// Every folder the core is allowed to read or delete in. Tests build one from temporary folders.
#[derive(Clone, Debug)]
pub(crate) struct Roots {
    pub home: PathBuf,
    pub claude_dir: PathBuf,
    pub sessions_dir: PathBuf,
    pub jobs_dir: PathBuf,
    pub projects_dir: PathBuf,
    pub file_history_dir: PathBuf,
    /// `<tmp>`
    pub tmp_root: PathBuf,
    /// `<tmp>/claude-<uid>`
    pub claude_tmp: PathBuf,
    pub uid: u32,
}

fn canon(p: PathBuf) -> PathBuf {
    fs::canonicalize(&p).unwrap_or(p)
}

impl Roots {
    /// Builds the roots from a home folder and a tmp folder. Folders that exist are resolved
    /// through symlinks once, here, because `lsof` and the path checks compare resolved paths
    /// (`/tmp` and `/var` are symlinks on macOS).
    pub(crate) fn new(home: PathBuf, tmp_root: PathBuf, uid: u32) -> Self {
        let home = canon(home);
        let claude_dir = canon(home.join(".claude"));
        let tmp_root = canon(tmp_root);
        let claude_tmp = tmp_root.join(format!("claude-{uid}"));
        Roots {
            sessions_dir: canon(claude_dir.join("sessions")),
            jobs_dir: canon(claude_dir.join("jobs")),
            projects_dir: canon(claude_dir.join("projects")),
            file_history_dir: canon(claude_dir.join("file-history")),
            claude_tmp,
            claude_dir,
            home,
            tmp_root,
            uid,
        }
    }

    /// The real machine's roots, or `None` where session scanning is not supported (Windows).
    #[cfg(unix)]
    pub(crate) fn system() -> Option<Roots> {
        let home = dirs::home_dir()?;
        let tmp = std::env::var_os("CLAUDE_CODE_TMPDIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(if cfg!(target_os = "macos") { "/private/tmp" } else { "/tmp" }));
        Some(Roots::new(home, tmp, sys::current_uid()))
    }
    #[cfg(not(unix))]
    pub(crate) fn system() -> Option<Roots> {
        None
    }

    /// The top folder items of this kind live in.
    pub(crate) fn root_for(&self, source: Source) -> &Path {
        match source {
            Source::Job => &self.jobs_dir,
            Source::SessionTemp | Source::Scratchpad | Source::Loose => &self.claude_tmp,
            Source::Transcript => &self.projects_dir,
            Source::FileHistory => &self.file_history_dir,
        }
    }

    /// Why this source's top folder can't be trusted, if it can't. The temp folder lives in a
    /// shared place (`/tmp` on Linux), so it must be a real folder that belongs to us: someone
    /// else could have planted `claude-<uid>` as a symlink to a folder of ours.
    pub(crate) fn root_problem(&self, source: Source) -> Option<String> {
        let root = self.root_for(source);
        match fs::symlink_metadata(root) {
            Ok(md) if md.file_type().is_symlink() => Some(format!("{} is a symbolic link.", root.display())),
            Ok(md) if !md.file_type().is_dir() => Some(format!("{} is not a folder.", root.display())),
            Ok(md) if root == self.claude_tmp && !sys::owned_by_me(&md) => Some(format!("{} does not belong to you.", root.display())),
            _ => None,
        }
    }

    /// Folders `lsof` output is narrowed to.
    pub(crate) fn watched_prefixes(&self) -> Vec<PathBuf> {
        vec![
            self.claude_tmp.clone(),
            self.jobs_dir.clone(),
            self.projects_dir.clone(),
            self.file_history_dir.clone(),
        ]
    }
}

/* ------------------------------------------------------------------------------------------ */
/*  Small pure helpers: ids, uuids, time, formatting                                           */
/* ------------------------------------------------------------------------------------------ */

fn fnv1a(bytes: &[u8], basis: u64) -> u64 {
    let mut h = basis;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Opaque id of an item: a 128-bit hash of its path. Valid for the scan that produced it.
pub(crate) fn item_id(path: &str) -> String {
    format!(
        "{:016x}{:016x}",
        fnv1a(path.as_bytes(), 0xcbf2_9ce4_8422_2325),
        fnv1a(path.as_bytes(), 0x8422_2325_cbf2_9ce4)
    )
}

pub(crate) fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// First UUID-shaped piece of a file name (`cache-break-state-<uuid>.json`).
pub(crate) fn find_uuid(s: &str) -> Option<&str> {
    if s.len() < 36 {
        return None;
    }
    (0..=s.len() - 36).filter(|i| s.is_char_boundary(*i) && s.is_char_boundary(*i + 36)).map(|i| &s[i..i + 36]).find(|w| is_uuid(w))
}

fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s != "."
        && s != ".."
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "5 Dec" (or "5 Dec 2025" when not the current year) in the time zone `tz` seconds east of UTC.
pub(crate) fn fmt_day(ms: i64, tz: i64, now: i64) -> String {
    let (y, m, d) = civil_from_days((ms.div_euclid(1000) + tz).div_euclid(86_400));
    let (ny, _, _) = civil_from_days((now.div_euclid(1000) + tz).div_euclid(86_400));
    if y == ny {
        format!("{d} {}", MONTHS[(m - 1) as usize])
    } else {
        format!("{d} {} {y}", MONTHS[(m - 1) as usize])
    }
}

pub(crate) fn fmt_ymd(ms: i64, tz: i64) -> String {
    let (y, m, d) = civil_from_days((ms.div_euclid(1000) + tz).div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// "4 min", "30 h", "6 days".
pub(crate) fn fmt_age(ms: i64) -> String {
    let ms = ms.max(0);
    if ms < 60_000 {
        "under a minute".into()
    } else if ms < HOUR_MS {
        format!("{} min", ms / 60_000)
    } else if ms < 48 * HOUR_MS {
        format!("{} h", ms / HOUR_MS)
    } else {
        format!("{} days", ms / DAY_MS)
    }
}

pub(crate) fn fmt_bytes(b: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{b} B")
    } else if v >= 100.0 {
        format!("{:.0} {}", v, UNITS[u])
    } else if v >= 10.0 {
        format!("{:.1} {}", v, UNITS[u])
    } else {
        format!("{:.2} {}", v, UNITS[u])
    }
}

pub(crate) fn fmt_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>().trim_end())
    }
}

/// Parses `2026-12-05T05:39:13.426Z` (or with a `+hh:mm` offset) to milliseconds since the epoch.
pub(crate) fn parse_iso_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !(b[10] == b'T' || b[10] == b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, sec) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut i = 19;
    let mut frac_ms = 0;
    if b.get(i) == Some(&b'.') {
        let start = i + 1;
        i = start;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        let digits = &s[start..i];
        let three: String = digits.chars().chain("000".chars()).take(3).collect();
        frac_ms = three.parse::<i64>().ok()?;
    }
    let mut offset_s = 0;
    match b.get(i) {
        None | Some(b'Z') | Some(b'z') => {}
        Some(sign @ (b'+' | b'-')) => {
            let oh = s.get(i + 1..i + 3)?.parse::<i64>().ok()?;
            let om = s.get(i + 4..i + 6).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            offset_s = (oh * 3600 + om * 60) * if *sign == b'+' { 1 } else { -1 };
        }
        _ => return None,
    }
    Some(((days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + sec - offset_s) * 1000) + frac_ms)
}

/// Minutes since the epoch for a `ps -o lstart=` style stamp ("Thu Dec 10 06:23:32 2026"); the
/// stamp is read as UTC, which is how Claude Code writes `procStart` and how we ask `ps`.
pub(crate) fn lstart_minutes(s: &str) -> Option<i64> {
    let t: Vec<&str> = s.split_whitespace().collect();
    if t.len() != 5 {
        return None;
    }
    let mon = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(t[1]))? as i64 + 1;
    let day = t[2].parse::<i64>().ok()?;
    let year = t[4].parse::<i64>().ok()?;
    let mut hm = t[3].split(':');
    let h = hm.next()?.parse::<i64>().ok()?;
    let m = hm.next()?.parse::<i64>().ok()?;
    Some(days_from_civil(year, mon, day) * 1440 + h * 60 + m)
}

/* ------------------------------------------------------------------------------------------ */
/*  Reading sessions and jobs                                                                  */
/* ------------------------------------------------------------------------------------------ */

#[derive(Clone, Debug)]
pub(crate) struct SessionRec {
    pub pid: i64,
    pub session_id: String,
    pub name: Option<String>,
    pub cwd: Option<String>,
    pub status: Option<String>,
    pub proc_start: Option<String>,
    pub started_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub status_updated_at: Option<i64>,
    pub live: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct JobRec {
    pub id: String,
    pub session_id: Option<String>,
    pub name: Option<String>,
    pub state: Option<String>,
    pub detail: Option<String>,
    pub cwd: Option<String>,
    pub updated_at: Option<i64>,
    pub fan_labels: Vec<String>,
    pub has_state: bool,
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(|x| x.as_str()).map(|s| s.to_string()).filter(|s| !s.is_empty())
}

fn time_field(v: &Value, key: &str) -> Option<i64> {
    match v.get(key)? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => parse_iso_ms(s),
        _ => None,
    }
}

/// Reads `<sessions>/<pid>.json`. Only files named `<digits>.json` are opened: the `.key` files
/// next to them hold peer tokens and are never read.
pub(crate) fn read_sessions(dir: &Path, warnings: &mut Vec<String>) -> Vec<SessionRec> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".json") else { continue };
        if stem.is_empty() || !stem.bytes().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(text) = fs::read_to_string(e.path()) else {
            warnings.push(format!("Could not read session file {name}."));
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            warnings.push(format!("Could not parse session file {name}."));
            continue;
        };
        let (Some(pid), Some(session_id)) = (v.get("pid").and_then(|p| p.as_i64()), str_field(&v, "sessionId")) else { continue };
        out.push(SessionRec {
            pid,
            session_id,
            name: str_field(&v, "name"),
            cwd: str_field(&v, "cwd"),
            status: str_field(&v, "status"),
            proc_start: str_field(&v, "procStart"),
            started_at: time_field(&v, "startedAt"),
            updated_at: time_field(&v, "updatedAt"),
            status_updated_at: time_field(&v, "statusUpdatedAt"),
            live: false,
        });
    }
    out.sort_by_key(|s| s.pid);
    out
}

/// Marks each session live when its pid is running **and** the process start time matches
/// `procStart` to the minute (pids are reused). `proc_starts` maps pid to the `ps` start stamp.
/// If either stamp cannot be read, a running pid counts as live (the safe direction).
pub(crate) fn mark_live(sessions: &mut [SessionRec], proc_starts: &HashMap<i64, String>) {
    for s in sessions.iter_mut() {
        s.live = match proc_starts.get(&s.pid) {
            None => false,
            Some(ps) => match (s.proc_start.as_deref().and_then(lstart_minutes), lstart_minutes(ps)) {
                (Some(a), Some(b)) => (a - b).abs() <= 1,
                _ => true,
            },
        };
    }
}

pub(crate) fn read_jobs(dir: &Path, warnings: &mut Vec<String>) -> Vec<JobRec> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let id = e.file_name().to_string_lossy().to_string();
        let state_path = e.path().join("state.json");
        let mut rec = JobRec {
            id: id.clone(),
            session_id: None,
            name: None,
            state: None,
            detail: None,
            cwd: None,
            updated_at: None,
            fan_labels: Vec::new(),
            has_state: false,
        };
        if let Ok(text) = fs::read_to_string(&state_path) {
            match serde_json::from_str::<Value>(&text) {
                Ok(v) => {
                    rec.has_state = true;
                    rec.session_id = str_field(&v, "sessionId");
                    rec.name = str_field(&v, "name");
                    rec.state = str_field(&v, "state");
                    rec.detail = str_field(&v, "detail");
                    rec.cwd = str_field(&v, "cwd");
                    rec.updated_at = time_field(&v, "updatedAt");
                    if let Some(fan) = v.get("fan").and_then(|f| f.as_array()) {
                        rec.fan_labels = fan.iter().filter_map(|f| str_field(f, "label")).collect();
                    }
                }
                Err(_) => warnings.push(format!("Could not parse the state of job {id}.")),
            }
        }
        out.push(rec);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/* ------------------------------------------------------------------------------------------ */
/*  Open files (lsof) and processes (ps)                                                       */
/* ------------------------------------------------------------------------------------------ */

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Handle {
    pub pid: i64,
    pub command: String,
    pub fd: String,
    pub path: String,
}

#[derive(Debug, Default)]
pub(crate) struct LsofParse {
    pub handles: Vec<Handle>,
    pub processes: usize,
}

/// Parses `lsof -F pcfn` output, keeping only names inside one of `prefixes`. Our own pid is
/// ignored (we are never "the process using it").
pub(crate) fn parse_lsof<R: BufRead>(reader: R, prefixes: &[PathBuf], own_pid: i64) -> LsofParse {
    let mut out = LsofParse::default();
    let (mut pid, mut command, mut fd) = (0i64, String::new(), String::new());
    for line in reader.lines().map_while(Result::ok) {
        let mut chars = line.chars();
        let Some(tag) = chars.next() else { continue };
        let rest = chars.as_str();
        match tag {
            'p' => {
                pid = rest.parse().unwrap_or(0);
                command.clear();
                fd.clear();
                out.processes += 1;
            }
            'c' => command = rest.to_string(),
            'f' => fd = rest.to_string(),
            'n' if pid != own_pid && rest.starts_with('/') => {
                let name = rest.strip_suffix(" (deleted)").unwrap_or(rest);
                let p = Path::new(name);
                if prefixes.iter().any(|pre| p.starts_with(pre)) {
                    out.handles.push(Handle { pid, command: command.clone(), fd: fd.clone(), path: name.to_string() });
                }
            }
            _ => {}
        }
    }
    out
}

/// Processes that hold a file open (or have their working folder) inside any of `members`.
pub(crate) fn in_use_by(handles: &[Handle], members: &[PathBuf]) -> Vec<InUse> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for h in handles {
        let hp = Path::new(&h.path);
        if members.iter().any(|m| hp.starts_with(m)) && seen.insert(h.pid) {
            out.push(InUse { pid: h.pid, command: h.command.clone() });
        }
    }
    out.sort_by_key(|u| u.pid);
    out
}

#[cfg(unix)]
fn find_tool(candidates: &[&str]) -> Option<PathBuf> {
    candidates.iter().map(PathBuf::from).find(|p| p.exists())
}

/// One `lsof -nP -F pcfn` pass over this user's processes, narrowed to `prefixes`. Fails (so the
/// caller can fail closed) if lsof is missing, times out, or reports no processes at all.
#[cfg(unix)]
pub(crate) fn probe_handles(prefixes: &[PathBuf], uid: u32) -> Result<Vec<Handle>, String> {
    use std::process::{Command, Stdio};
    let tool = find_tool(&["/usr/sbin/lsof", "/usr/bin/lsof", "/bin/lsof"]).ok_or("lsof was not found, so open files can't be checked")?;
    let mut child = Command::new(tool)
        .args(["-nP", "-w", "-F", "pcfn", "-u", &uid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("lsof could not start: {e}"))?;
    let stdout = child.stdout.take().ok_or("lsof gave no output")?;
    let prefixes = prefixes.to_vec();
    let own = std::process::id() as i64;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(parse_lsof(std::io::BufReader::new(stdout), &prefixes, own));
    });
    match rx.recv_timeout(std::time::Duration::from_secs(60)) {
        Ok(parsed) => {
            let _ = child.wait();
            if parsed.processes == 0 {
                Err("lsof reported no processes, so open files can't be checked".into())
            } else {
                Ok(parsed.handles)
            }
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            Err("lsof took too long, so open files can't be checked".into())
        }
    }
}
#[cfg(not(unix))]
pub(crate) fn probe_handles(_prefixes: &[PathBuf], _uid: u32) -> Result<Vec<Handle>, String> {
    Err("Open-file checks are not supported on this system".into())
}

/// Parses `ps -axo pid=,lstart=` output into pid -> start stamp.
pub(crate) fn parse_ps_lstart(text: &str) -> HashMap<i64, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim_start();
        let Some((pid, rest)) = line.split_once(char::is_whitespace) else { continue };
        if let Ok(pid) = pid.parse::<i64>() {
            out.insert(pid, rest.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
    out
}

/// Start stamps of all running processes, in UTC and the C locale so they compare with `procStart`.
#[cfg(unix)]
pub(crate) fn probe_proc_starts() -> Result<HashMap<i64, String>, String> {
    use std::process::{Command, Stdio};
    let tool = find_tool(&["/bin/ps", "/usr/bin/ps"]).ok_or("ps was not found")?;
    let out = Command::new(tool)
        .args(["-axo", "pid=,lstart="])
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("ps could not start: {e}"))?;
    let map = parse_ps_lstart(&String::from_utf8_lossy(&out.stdout));
    if map.is_empty() {
        Err("ps reported no processes".into())
    } else {
        Ok(map)
    }
}
#[cfg(not(unix))]
pub(crate) fn probe_proc_starts() -> Result<HashMap<i64, String>, String> {
    Err("ps is not available".into())
}

/// Everything about the running machine a scan needs. Tests fill this in by hand.
#[derive(Clone, Debug, Default)]
pub(crate) struct Probes {
    pub now_ms: i64,
    pub utc_offset_s: i64,
    /// pid -> `ps` start stamp, for every running process (or at least the sessions' pids).
    pub proc_starts: HashMap<i64, String>,
    pub handles: Vec<Handle>,
    /// False when lsof could not be run: in-use status is then unknown.
    pub handles_ok: bool,
}

/// Parses `sysctl -n kern.boottime` ("{ sec = 1796676025, usec = 863433 } Mon Dec ...") to ms.
pub(crate) fn parse_boottime(s: &str) -> Option<i64> {
    let after = s.split("sec").nth(1)?;
    let digits: String = after.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<i64>().ok().map(|sec| sec * 1000)
}

#[cfg(unix)]
pub(crate) fn boot_time_ms() -> Option<i64> {
    use std::process::{Command, Stdio};
    if let Some(tool) = find_tool(&["/usr/sbin/sysctl", "/sbin/sysctl", "/usr/bin/sysctl"]) {
        if let Ok(out) = Command::new(tool).args(["-n", "kern.boottime"]).stdin(Stdio::null()).stderr(Stdio::null()).output() {
            if let Some(ms) = parse_boottime(&String::from_utf8_lossy(&out.stdout)) {
                return Some(ms);
            }
        }
    }
    // Linux: the `btime` line of /proc/stat is the boot time in seconds.
    let stat = fs::read_to_string("/proc/stat").ok()?;
    stat.lines().find_map(|l| l.strip_prefix("btime ")?.trim().parse::<i64>().ok()).map(|s| s * 1000)
}
#[cfg(not(unix))]
pub(crate) fn boot_time_ms() -> Option<i64> {
    None
}

/* ------------------------------------------------------------------------------------------ */
/*  Path classification and safety                                                             */
/* ------------------------------------------------------------------------------------------ */

/// Names that must never be an item, wherever they appear below a root.
const NEVER: [&str; 10] =
    ["state.json", "timeline.jsonl", "CLAUDE.md", "skills", "plugins", "agents", "hooks", "memory", "sessions", "pins.json"];

fn never_name(name: &str) -> bool {
    NEVER.contains(&name) || name.starts_with("settings")
}

fn rel_normal<'a>(root: &Path, path: &'a Path) -> Option<Vec<&'a str>> {
    let rel = path.strip_prefix(root).ok()?;
    let mut out = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(s) => out.push(s.to_str()?),
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Which kind of item a path is, judged only by its place in the tree: exactly the depth and
/// shape an item has, under exactly one of the allowed roots, and never a protected name.
pub(crate) fn classify_path(roots: &Roots, path: &Path) -> Option<Source> {
    if !path.is_absolute() {
        return None;
    }
    if let Some(c) = rel_normal(&roots.claude_tmp, path) {
        if c.iter().any(|n| never_name(n)) {
            return None;
        }
        return match c.as_slice() {
            // Folders (the slug folders and `s`) are never loose files.
            [name] if *name != "s" && !name.starts_with('-') => Some(Source::Loose),
            ["s", id] if safe_name(id) => Some(Source::Scratchpad),
            [slug, sid] if slug.starts_with('-') && is_uuid(sid) => Some(Source::SessionTemp),
            _ => None,
        };
    }
    if let Some(c) = rel_normal(&roots.jobs_dir, path) {
        if c.iter().any(|n| never_name(n)) {
            return None;
        }
        return match c.as_slice() {
            [job, "tmp", _child] if safe_name(job) => Some(Source::Job),
            _ => None,
        };
    }
    if let Some(c) = rel_normal(&roots.projects_dir, path) {
        if c.iter().any(|n| never_name(n)) {
            return None;
        }
        return match c.as_slice() {
            [slug, f] if safe_name(slug) && (is_uuid(f) || f.strip_suffix(".jsonl").is_some_and(is_uuid)) => Some(Source::Transcript),
            _ => None,
        };
    }
    if let Some(c) = rel_normal(&roots.file_history_dir, path) {
        return match c.as_slice() {
            [id] if is_uuid(id) => Some(Source::FileHistory),
            _ => None,
        };
    }
    None
}

/// The paths that make up one item: for a transcript, the `.jsonl` file and its folder.
pub(crate) fn members_of(source: Source, path: &Path) -> Vec<PathBuf> {
    if source == Source::Transcript {
        if let Some(stem) = path.to_string_lossy().strip_suffix(".jsonl") {
            return vec![path.to_path_buf(), PathBuf::from(stem)];
        }
    }
    vec![path.to_path_buf()]
}

#[derive(Debug, PartialEq)]
pub(crate) enum PathCheck {
    Ok,
    /// Nothing is left at that path.
    Gone,
    Unsafe(String),
}

fn kind_ok(source: Source, md: &fs::Metadata) -> bool {
    match source {
        Source::Loose => md.file_type().is_file(),
        Source::Job => md.file_type().is_file() || md.file_type().is_dir(),
        Source::Transcript => md.file_type().is_file() || md.file_type().is_dir(),
        _ => md.file_type().is_dir(),
    }
}

/// Everything about a path that must hold right before it is deleted (and when it is scanned):
/// right shape under an allowed root, no symlink on the way down, not a symlink itself, the
/// right kind of thing, and a real path that is still inside the root.
pub(crate) fn check_item_path(roots: &Roots, source: Source, path: &Path) -> PathCheck {
    if classify_path(roots, path) != Some(source) {
        return PathCheck::Unsafe("The path is not an item Page Sweep may delete.".into());
    }
    let root = roots.root_for(source);
    if let Some(problem) = roots.root_problem(source) {
        return PathCheck::Unsafe(problem);
    }
    let Ok(rel) = path.strip_prefix(root) else { return PathCheck::Unsafe("The path is outside the allowed folders.".into()) };
    // Every folder between the root and the item, then the item itself, must be a real entry.
    let mut cur = root.to_path_buf();
    let comps: Vec<_> = rel.components().collect();
    for (i, c) in comps.iter().enumerate() {
        cur.push(c.as_os_str());
        match fs::symlink_metadata(&cur) {
            Ok(md) => {
                if md.file_type().is_symlink() {
                    return PathCheck::Unsafe(if i + 1 == comps.len() {
                        "The item is a symbolic link, so Page Sweep leaves it alone.".into()
                    } else {
                        "A folder on the way to the item is a symbolic link.".into()
                    });
                }
                if i + 1 == comps.len() && !kind_ok(source, &md) {
                    // A transcript's .jsonl may be missing while its folder remains, but a wrong kind is unsafe.
                    return PathCheck::Unsafe("The item is not the kind of file or folder expected.".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return if i + 1 == comps.len() { PathCheck::Gone } else { PathCheck::Unsafe("A folder on the way to the item is missing.".into()) };
            }
            Err(e) => return PathCheck::Unsafe(format!("Could not inspect the path: {e}.")),
        }
    }
    match (fs::canonicalize(path), fs::canonicalize(root)) {
        (Ok(real), Ok(real_root)) if real.starts_with(&real_root) && real != real_root => PathCheck::Ok,
        (Err(e), _) if e.kind() == std::io::ErrorKind::NotFound => PathCheck::Gone,
        _ => PathCheck::Unsafe("The item resolves outside the allowed folders.".into()),
    }
}

/* ------------------------------------------------------------------------------------------ */
/*  The walk: last write, real size, file counts, what kind of files                           */
/* ------------------------------------------------------------------------------------------ */

const HINT_LABELS: [&str; 10] = [
    "",
    "pytest temp copies",
    "node packages",
    "git data",
    "Python caches",
    "Python packages",
    "build output",
    "logs and command output",
    "screenshots and images",
    "JSON records",
];
const HINT_COUNT: usize = HINT_LABELS.len();

fn dir_hint(name: &str) -> usize {
    let n = name.to_ascii_lowercase();
    if n.starts_with("pytest-of-") || n.starts_with("pytest_") || n.starts_with("pytest-") || n == ".pytest_cache" {
        1
    } else if n == "node_modules" {
        2
    } else if n == ".git" {
        3
    } else if n == "__pycache__" {
        4
    } else if matches!(n.as_str(), ".venv" | "venv" | "site-packages") {
        5
    } else if matches!(n.as_str(), "target" | "build" | "dist" | ".pio" | "deriveddata") || n.starts_with("cmake-build") {
        6
    } else {
        0
    }
}

fn file_hint(name: &str) -> usize {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "log" | "out" | "output" => 7,
        "png" | "jpg" | "jpeg" | "gif" | "webp" => 8,
        "json" | "jsonl" => 9,
        "o" | "obj" | "a" | "elf" | "hex" | "map" => 6,
        "pyc" => 4,
        _ => 0,
    }
}

#[derive(Clone, Debug)]
pub(crate) struct WalkStats {
    pub bytes: u64,
    pub files: u64,
    pub newest_ms: i64,
    pub partial: bool,
    pub entries: u64,
    pub errors: u32,
    /// Entries named `.git` (a folder, or the file a linked worktree has): each is a git repository
    /// whose unpushed commits would be lost with the item.
    pub git_repos: u64,
    pub hints: [u64; HINT_COUNT],
}

impl Default for WalkStats {
    fn default() -> Self {
        WalkStats { bytes: 0, files: 0, newest_ms: 0, partial: false, entries: 0, errors: 0, git_repos: 0, hints: [0; HINT_COUNT] }
    }
}

impl WalkStats {
    pub(crate) fn merge(&mut self, o: &WalkStats) {
        self.bytes += o.bytes;
        self.files += o.files;
        self.newest_ms = self.newest_ms.max(o.newest_ms);
        self.partial |= o.partial;
        self.entries += o.entries;
        self.errors += o.errors;
        self.git_repos += o.git_repos;
        for (a, b) in self.hints.iter_mut().zip(o.hints.iter()) {
            *a += *b;
        }
    }

    /// Newest write + total disk bytes + file count. Equal fingerprints mean nothing changed.
    pub(crate) fn fingerprint(&self) -> String {
        format!("{}-{}-{}", self.newest_ms, self.bytes, self.files)
    }

    /// "pytest temp copies" when at least half of at least 5 files are of one kind.
    pub(crate) fn dominant_hint(&self) -> Option<&'static str> {
        if self.files < 5 {
            return None;
        }
        let (idx, count) = self.hints.iter().enumerate().skip(1).max_by_key(|(_, c)| **c).map(|(i, c)| (i, *c))?;
        (count > 0 && count * 2 >= self.files).then_some(HINT_LABELS[idx])
    }
}

/// Walks `root` with `lstat` only (never following symlinks, never crossing into another
/// filesystem), summing `st_blocks * 512` and tracking the newest modification time of anything
/// inside, folders included. Stops at `max_entries` and marks the result partial.
pub(crate) fn walk_stats(root: &Path, max_entries: u64) -> Option<WalkStats> {
    let md = fs::symlink_metadata(root).ok()?;
    let mut st = WalkStats { newest_ms: sys::mtime_ms(&md), bytes: sys::blocks_bytes(&md), entries: 1, ..Default::default() };
    let root_name = root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if !md.file_type().is_dir() {
        st.files = 1;
        st.hints[file_hint(&root_name)] += 1;
        return Some(st);
    }
    let root_dev = sys::dev(&md);
    let mut seen_links: HashSet<(u64, u64)> = HashSet::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), dir_hint(&root_name))];
    'outer: while let Some((dir, hint)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&dir) else {
            st.errors += 1;
            continue;
        };
        for ent in rd {
            let Ok(ent) = ent else {
                st.errors += 1;
                continue;
            };
            if st.entries >= max_entries {
                st.partial = true;
                break 'outer;
            }
            st.entries += 1;
            let Ok(emd) = ent.metadata() else {
                st.errors += 1;
                continue;
            };
            st.newest_ms = st.newest_ms.max(sys::mtime_ms(&emd));
            let counted = if emd.file_type().is_dir() || sys::nlink(&emd) <= 1 {
                true
            } else {
                seen_links.insert((sys::dev(&emd), sys::ino(&emd)))
            };
            if counted {
                st.bytes += sys::blocks_bytes(&emd);
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if name == ".git" && (emd.file_type().is_dir() || emd.file_type().is_file()) {
                st.git_repos += 1;
            }
            if emd.file_type().is_dir() {
                if sys::dev(&emd) == root_dev {
                    let h = match dir_hint(&name) {
                        0 => hint,
                        h => h,
                    };
                    stack.push((ent.path(), h));
                }
            } else {
                st.files += 1;
                st.hints[if hint != 0 { hint } else { file_hint(&name) }] += 1;
            }
        }
    }
    Some(st)
}

/// Walks every member of an item and merges the results; `None` if none of them exist.
pub(crate) fn walk_members(members: &[PathBuf], max_entries: u64) -> Option<WalkStats> {
    let mut total: Option<WalkStats> = None;
    for m in members {
        if let Some(s) = walk_stats(m, max_entries) {
            match total.as_mut() {
                Some(t) => t.merge(&s),
                None => total = Some(s),
            }
        }
    }
    total
}

/// Walks many items on a few threads (the work is mostly waiting on the disk).
fn walk_all(cands: &[Candidate], max_entries: u64) -> Vec<Option<WalkStats>> {
    let mut out: Vec<Option<WalkStats>> = vec![None; cands.len()];
    let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8).min(cands.len().max(1));
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, Option<WalkStats>)>();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let next = &next;
            scope.spawn(move || loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= cands.len() {
                    break;
                }
                let _ = tx.send((i, walk_members(&cands[i].members, max_entries)));
            });
        }
        drop(tx);
        for (i, s) in rx {
            out[i] = s;
        }
    });
    out
}

/* ------------------------------------------------------------------------------------------ */
/*  Finding items                                                                              */
/* ------------------------------------------------------------------------------------------ */

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub source: Source,
    pub path: PathBuf,
    pub members: Vec<PathBuf>,
    pub name: String,
    pub is_dir: bool,
    pub session_id: Option<String>,
    pub job_id: Option<String>,
    pub slug: Option<String>,
}

fn real_dirs(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<_> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path()))
        .collect();
    v.sort();
    v
}

/// Lists everything that could be an item. Only things whose place in the tree passes
/// [`classify_path`] are listed, so what is shown is exactly what could be deleted.
pub(crate) fn list_candidates(roots: &Roots, warnings: &mut Vec<String>) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    let mut push = |c: Candidate| {
        if classify_path(roots, &c.path) == Some(c.source) {
            out.push(c);
        }
    };

    // Job scratch: every direct child of ~/.claude/jobs/<job>/tmp (files, folders; symlinks skipped).
    for (job, dir) in real_dirs(&roots.jobs_dir) {
        let Ok(rd) = fs::read_dir(dir.join("tmp")) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() || !(ft.is_dir() || ft.is_file()) {
                continue;
            }
            push(Candidate {
                source: Source::Job,
                path: e.path(),
                members: vec![e.path()],
                name: e.file_name().to_string_lossy().to_string(),
                is_dir: ft.is_dir(),
                session_id: None,
                job_id: Some(job.clone()),
                slug: None,
            });
        }
    }

    // <tmp>/claude-<uid>: loose files, scratchpads (s/<id>) and session folders (<slug>/<uuid>).
    let tmp_listing = match roots.root_problem(Source::Loose) {
        Some(problem) => {
            warnings.push(format!("Skipped the temp folder: {problem}"));
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        }
        None => fs::read_dir(&roots.claude_tmp),
    };
    match tmp_listing {
        Ok(rd) => {
            for e in rd.flatten() {
                let Ok(ft) = e.file_type() else { continue };
                let name = e.file_name().to_string_lossy().to_string();
                if ft.is_file() {
                    push(Candidate {
                        source: Source::Loose,
                        path: e.path(),
                        members: vec![e.path()],
                        name,
                        is_dir: false,
                        session_id: find_uuid(&e.file_name().to_string_lossy()).map(|s| s.to_string()),
                        job_id: None,
                        slug: None,
                    });
                } else if ft.is_dir() && name == "s" {
                    for (id, p) in real_dirs(&e.path()) {
                        push(Candidate {
                            source: Source::Scratchpad,
                            members: vec![p.clone()],
                            path: p,
                            name: id,
                            is_dir: true,
                            session_id: None,
                            job_id: None,
                            slug: None,
                        });
                    }
                } else if ft.is_dir() && name.starts_with('-') {
                    for (sid, p) in real_dirs(&e.path()) {
                        if is_uuid(&sid) {
                            push(Candidate {
                                source: Source::SessionTemp,
                                members: vec![p.clone()],
                                path: p,
                                name: sid.clone(),
                                is_dir: true,
                                session_id: Some(sid),
                                job_id: None,
                                slug: Some(name.clone()),
                            });
                        }
                    }
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => warnings.push(format!("Could not read the temp folder {}: {e}.", roots.claude_tmp.display())),
    }

    // Transcripts: ~/.claude/projects/<slug>/<uuid>.jsonl plus its <uuid>/ folder.
    for (slug, dir) in real_dirs(&roots.projects_dir) {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let mut by_id: std::collections::BTreeMap<String, (Option<PathBuf>, Option<PathBuf>)> = Default::default();
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_string();
            if ft.is_file() {
                if let Some(id) = name.strip_suffix(".jsonl").filter(|s| is_uuid(s)) {
                    by_id.entry(id.to_string()).or_default().0 = Some(e.path());
                }
            } else if ft.is_dir() && is_uuid(&name) {
                by_id.entry(name).or_default().1 = Some(e.path());
            }
        }
        for (id, (file, folder)) in by_id {
            let Some(primary) = file.clone().or(folder.clone()) else { continue };
            let members = if file.is_some() { members_of(Source::Transcript, &primary) } else { vec![primary.clone()] };
            push(Candidate {
                source: Source::Transcript,
                is_dir: file.is_none(),
                path: primary,
                members,
                name: id.clone(),
                session_id: Some(id),
                job_id: None,
                slug: Some(slug.clone()),
            });
        }
    }

    // Edit history: ~/.claude/file-history/<uuid>/
    for (id, p) in real_dirs(&roots.file_history_dir) {
        if is_uuid(&id) {
            push(Candidate {
                source: Source::FileHistory,
                members: vec![p.clone()],
                path: p,
                name: id.clone(),
                is_dir: true,
                session_id: Some(id),
                job_id: None,
                slug: None,
            });
        }
    }
    out
}

/* ------------------------------------------------------------------------------------------ */
/*  Owners, severity and the plain-English lines                                               */
/* ------------------------------------------------------------------------------------------ */

/// What the scan knows about who is running.
pub(crate) struct World<'a> {
    pub now: i64,
    pub tz: i64,
    pub sessions: &'a [SessionRec],
    pub jobs: &'a [JobRec],
    /// Session ids that have a transcript (so a session is "known" even if it is no longer running).
    pub known_sessions: &'a HashSet<String>,
    /// Scratchpad id -> id of the live session whose transcript mentions that scratchpad.
    pub scratch_links: &'a HashMap<String, String>,
}

impl World<'_> {
    fn live_session(&self, session_id: &str) -> Option<&SessionRec> {
        self.sessions.iter().find(|s| s.session_id == session_id && s.live)
    }

    fn any_session(&self, session_id: &str) -> Option<&SessionRec> {
        self.live_session(session_id).or_else(|| self.sessions.iter().rev().find(|s| s.session_id == session_id))
    }

    fn job_by_id(&self, id: &str) -> Option<&JobRec> {
        self.jobs.iter().find(|j| j.id == id)
    }

    fn job_by_session(&self, session_id: &str) -> Option<&JobRec> {
        self.jobs.iter().find(|j| j.session_id.as_deref() == Some(session_id))
    }

    fn job_live(&self, job: &JobRec) -> bool {
        job.session_id.as_deref().is_some_and(|s| self.live_session(s).is_some())
    }

    fn fill_live(&self, owner: &mut Owner, session_id: Option<&str>) {
        let Some(sid) = session_id else { return };
        if let Some(s) = self.live_session(sid) {
            owner.live = true;
            owner.pid = Some(s.pid);
            owner.status = s.status.clone();
            if s.status.as_deref() == Some("idle") {
                owner.idle_ms = s.status_updated_at.or(s.updated_at).map(|t| (self.now - t).max(0));
            }
        }
    }

    pub(crate) fn owner_of_job(&self, job: &JobRec) -> Owner {
        let mut o = Owner {
            kind: OwnerKind::Job,
            session_id: job.session_id.clone(),
            job_id: Some(job.id.clone()),
            name: job.name.clone(),
            ..Default::default()
        };
        self.fill_live(&mut o, job.session_id.as_deref());
        o
    }

    pub(crate) fn owner_of_session(&self, sid: &str) -> Owner {
        if let Some(job) = self.job_by_session(sid) {
            return self.owner_of_job(job);
        }
        if let Some(s) = self.any_session(sid) {
            let mut o = Owner { kind: OwnerKind::Session, session_id: Some(sid.to_string()), name: s.name.clone(), ..Default::default() };
            self.fill_live(&mut o, Some(sid));
            return o;
        }
        if self.known_sessions.contains(sid) {
            return Owner { kind: OwnerKind::Session, session_id: Some(sid.to_string()), ..Default::default() };
        }
        Owner { kind: OwnerKind::Unknown, session_id: Some(sid.to_string()), ..Default::default() }
    }

    pub(crate) fn owner_of(&self, c: &Candidate) -> Owner {
        match c.source {
            Source::Job => match c.job_id.as_deref().and_then(|j| self.job_by_id(j)).filter(|j| j.has_state) {
                Some(job) => self.owner_of_job(job),
                None => Owner { kind: OwnerKind::Unknown, job_id: c.job_id.clone(), ..Default::default() },
            },
            Source::SessionTemp | Source::Transcript | Source::FileHistory => match c.session_id.as_deref() {
                Some(sid) => self.owner_of_session(sid),
                None => Owner::default(),
            },
            Source::Loose => match c.session_id.as_deref() {
                Some(sid) => self.owner_of_session(sid),
                None => Owner::default(),
            },
            Source::Scratchpad => {
                // Scratchpad ids are not session ids. A job whose task commands mention the folder,
                // a live session working inside it, or a live session whose transcript names it, are
                // the best links there are.
                let p = c.path.to_string_lossy();
                if let Some(job) = self.jobs.iter().find(|j| j.fan_labels.iter().any(|l| l.contains(p.as_ref()))) {
                    return self.owner_of_job(job);
                }
                if let Some(s) = self.sessions.iter().find(|s| s.live && s.cwd.as_deref().is_some_and(|d| Path::new(d).starts_with(&c.path))) {
                    return self.owner_of_session(&s.session_id);
                }
                // A running session whose transcript names this scratchpad's path.
                if let Some(sid) = self.scratch_links.get(&c.name) {
                    return self.owner_of_session(sid);
                }
                Owner::default()
            }
        }
    }
}

/// The severity table from the design.
pub(crate) fn severity_for(source: Source, in_use: bool, owner: &Owner, last_write: i64, now: i64) -> Severity {
    if in_use {
        return Severity::InUse;
    }
    if source == Source::Transcript {
        return Severity::High;
    }
    let age = now - last_write;
    if age < HOUR_MS || (owner.live && age < DAY_MS) {
        return Severity::High;
    }
    if owner.live {
        return Severity::Medium;
    }
    match owner.kind {
        OwnerKind::Unknown if age < 3 * DAY_MS => Severity::Medium,
        _ => Severity::Low,
    }
}

/// Raises (never lowers) a severity to at least Medium where the table alone would call an item Low
/// but the scan knows a deletion could cost something it can't see:
///  - the item holds git repositories, so commits or branches that were never pushed would be lost;
///  - it is a scratchpad nobody could be matched to while some session is running: Claude doesn't
///    record which session made a scratchpad, so a running (even quiet) session may still expect it.
///
/// The order of [`Severity`] is InUse < High < Medium < Low, so "at least Medium" is `min`.
pub(crate) fn apply_risk_floors(sev: Severity, source: Source, owner: &Owner, git_repos: u64, any_live: bool) -> Severity {
    let unmatched_scratchpad = source == Source::Scratchpad && owner.kind == OwnerKind::Unknown && !owner.live && any_live;
    if git_repos > 0 || unmatched_scratchpad {
        sev.min(Severity::Medium)
    } else {
        sev
    }
}

/// "Users-roysinclair-projects-fota-monorepo" style slug to something readable.
pub(crate) fn slug_label(slug: &str, home: &Path) -> String {
    let home_slug = home.to_string_lossy().replace(['/', '\\', '.'], "-");
    if slug == home_slug {
        return "your home folder".into();
    }
    match slug.strip_prefix(&format!("{home_slug}-")) {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => slug.trim_start_matches('-').to_string(),
    }
}

pub(crate) struct Facts<'a> {
    pub source: Source,
    pub name: &'a str,
    pub is_dir: bool,
    pub owner: &'a Owner,
    pub job: Option<&'a JobRec>,
    pub project: Option<String>,
    pub files: u64,
    pub bytes: u64,
    pub last_write: i64,
    pub partial: bool,
    pub hint: Option<&'static str>,
    pub in_use: &'a [InUse],
    /// Git repositories (`.git` folders or files) found inside the item.
    pub git_repos: u64,
    /// True when at least one Claude session is running right now.
    pub any_live: bool,
    pub task_outputs: Option<u64>,
    pub has_scratchpad: bool,
    pub has_folder: bool,
    pub now: i64,
    pub tz: i64,
}

fn who(f: &Facts) -> String {
    let short = |s: &str| s.chars().take(8).collect::<String>();
    match (f.owner.kind, f.owner.name.as_deref(), f.owner.session_id.as_deref()) {
        (OwnerKind::Job, Some(n), _) => format!("the background job \"{}\"", clip(n, 80)),
        (OwnerKind::Job, None, _) => format!("a background job ({})", f.owner.job_id.as_deref().unwrap_or("unnamed")),
        (OwnerKind::Session, Some(n), _) => format!("the session \"{}\"", clip(n, 80)),
        (OwnerKind::Session, None, Some(s)) => format!("session {}", short(s)),
        (OwnerKind::Unknown, _, Some(s)) => format!("session {} (no record of it was found)", short(s)),
        _ => "a Claude session we couldn't identify".into(),
    }
}

fn size_line(f: &Facts) -> String {
    let mut s = format!("{} file{}, {}", fmt_count(f.files), if f.files == 1 { "" } else { "s" }, fmt_bytes(f.bytes));
    if let Some(h) = f.hint {
        s.push_str(&format!(", mostly {h}"));
    }
    if f.partial {
        s.push_str(" (the count stopped at 2,000,000 entries, so Page Sweep won't delete it)");
    }
    s.push('.');
    s
}

fn job_state_phrase(f: &Facts) -> String {
    let Some(j) = f.job else { return String::new() };
    let since = j.updated_at.map(|t| format!("since {}", fmt_day(t, f.tz, f.now)));
    let head = match (j.state.as_deref(), since) {
        (Some(s), Some(d)) => Some(format!("{s} {d}")),
        (Some(s), None) => Some(s.to_string()),
        (None, Some(d)) => Some(format!("last updated {d}")),
        (None, None) => None,
    };
    match (head, j.detail.as_deref()) {
        (Some(h), Some(d)) => format!(" ({h}: '{}')", clip(d, 100)),
        (Some(h), None) => format!(" ({h})"),
        (None, Some(d)) => format!(" ('{}')", clip(d, 100)),
        (None, None) => String::new(),
    }
}

/// The warning that replaces "your commits are not stored here" when the item holds git repositories.
fn git_warning(n: u64) -> String {
    format!("Holds {} git repositor{}: any commits or branches not pushed would be lost.", fmt_count(n), if n == 1 { "y" } else { "ies" })
}

/// The three plain-English lines for an item, written by rules from what the scan knows.
pub(crate) fn describe(f: &Facts) -> (String, String, String) {
    let age = f.now - f.last_write;
    let proj = f.project.as_deref().map(|p| format!(" in {p}")).unwrap_or_default();
    let kind = if f.is_dir { "folder" } else { "file" };

    let what = match f.source {
        Source::Job => format!(
            "Scratch {kind} \"{}\" of {}{}. {}",
            clip(f.name, 60),
            who(f),
            job_state_phrase(f),
            size_line(f)
        ),
        Source::SessionTemp => {
            let mut parts: Vec<String> = Vec::new();
            if let Some(n) = f.task_outputs.filter(|n| *n > 0) {
                parts.push(format!("the output of {} background task{}", fmt_count(n), if n == 1 { "" } else { "s" }));
            }
            if f.has_scratchpad {
                parts.push("a scratchpad".into());
            }
            let holds = if parts.is_empty() { "other temporary files".into() } else { parts.join(" and ") };
            format!("Temporary folder of {}{proj}. Holds {holds}. {}", who(f), size_line(f))
        }
        Source::Scratchpad => {
            let link = if f.owner.kind == OwnerKind::Unknown { " Claude doesn't record which session it belongs to.".to_string() } else { format!(" It belongs to {}.", who(f)) };
            format!("A session scratchpad folder, where a Claude session keeps working notes and helper scripts.{link} {}", size_line(f))
        }
        Source::Loose => {
            let n = f.name.to_ascii_lowercase();
            let what = if n.starts_with("cache-break-state-") {
                "A prompt-cache debugging record".to_string()
            } else if n.ends_with(".diff") || n.ends_with(".patch") {
                "A saved diff".to_string()
            } else if n.ends_with(".out") || n.ends_with(".log") || n.ends_with(".output") {
                "Saved command output".to_string()
            } else {
                "A loose temporary file".to_string()
            };
            let by = if f.owner.kind == OwnerKind::Unknown { String::new() } else { format!(" for {}", who(f)) };
            format!("{what} (\"{}\") that Claude Code left in its temp folder{by}. {}", clip(f.name, 60), fmt_bytes(f.bytes) + ".")
        }
        Source::Transcript => {
            let extra = if f.has_folder { ", plus its folder of saved tool results and sub-agent records" } else { "" };
            format!("Conversation transcript of {}{proj}{extra}. {}", who(f), size_line(f))
        }
        Source::FileHistory => format!("Edit history of {}: backup copies of files Claude changed. {}", who(f), size_line(f)),
    };

    // "The commits are not stored here" is only said when the scan found no git repository inside.
    let git = (f.git_repos > 0).then(|| git_warning(f.git_repos));
    let mut lose = match f.source {
        Source::Job => {
            let base = match f.hint {
                Some("pytest temp copies") | Some("build output") | Some("Python caches") | Some("node packages") | Some("Python packages") => {
                    "Build and test copies."
                }
                _ => "Scratch files the job made along the way.",
            };
            let repo = git.clone().unwrap_or_else(|| "The source and commits are in the repo, not here.".into());
            format!("{base} {repo} Anything the job saved only in this folder would be gone.")
        }
        Source::SessionTemp => {
            let stored = git.clone().unwrap_or_else(|| "Your project files and commits are not stored here.".into());
            if f.task_outputs.unwrap_or(0) > 0 {
                format!("What the session's background tasks printed (their output logs) and any scratch notes. You could no longer read that output. {stored}")
            } else if f.has_scratchpad {
                format!("Scratch notes the session wrote for itself. {stored}")
            } else {
                format!("Temporary files of that session. {stored}")
            }
        }
        Source::Scratchpad => match &git {
            Some(g) => format!("Working notes and helper scripts a session wrote for itself. {g} Anything a session saved only here is lost."),
            None => "Working notes and helper scripts a session wrote for itself. Your project and its commits are not stored here; anything a session saved only here is lost.".into(),
        },
        Source::Loose => "A one-off scratch file; nothing else is built from it.".into(),
        Source::Transcript => format!(
            "The conversation history; you could no longer resume this session.{}",
            if f.has_folder { " The saved tool results and sub-agent records go with it." } else { "" }
        ),
        Source::FileHistory => {
            "The undo copies of files Claude edited in that session, so those edits could no longer be rewound. Your current files are not touched.".into()
        }
    };
    if let (Some(g), Source::Transcript | Source::FileHistory) = (&git, f.source) {
        lose.push(' ');
        lose.push_str(g);
    }

    let knock = if let Some(first) = f.in_use.first() {
        let more = f.in_use.len() - 1;
        let (and, have, are) = if more > 0 {
            (format!(" and {more} other process{}", if more == 1 { "" } else { "es" }), "have", "are")
        } else {
            (String::new(), "has", "is")
        };
        format!("{} (pid {}){and} {have} files here open or {are} working in this folder, so it can't be deleted right now.", first.command, first.pid)
    } else if f.owner.live {
        let subject = if f.owner.kind == OwnerKind::Job { "The job's session" } else { "The session" };
        let state = match (f.owner.idle_ms, f.owner.status.as_deref()) {
            (Some(ms), _) => format!(", idle {}", fmt_age(ms)),
            (None, Some(s)) => format!(", {s}"),
            _ => String::new(),
        };
        let pid = f.owner.pid.map(|p| format!(" (pid {p}{state})")).unwrap_or_default();
        let effect = match f.source {
            Source::Job => "If it reruns these checks it will rebuild them, which is slower but loses nothing.",
            Source::SessionTemp if f.task_outputs.unwrap_or(0) > 0 => {
                "Background tasks it started will lose their output files, and it may not find the output it expects."
            }
            Source::SessionTemp => "It may look for temporary files it left here and not find them.",
            Source::Scratchpad => "It may look for notes or scripts it left here and not find them.",
            Source::Loose => "It may rewrite this file; nothing else depends on it.",
            Source::Transcript => "Resuming or continuing this session would stop working, and the running session would lose its history file.",
            Source::FileHistory => "Its edits could no longer be rewound.",
        };
        let recent = if age < DAY_MS { format!(" It wrote here {} ago.", fmt_age(age)) } else { String::new() };
        format!("{subject} is still running{pid}.{recent} {effect}")
    } else if f.owner.kind == OwnerKind::Unknown {
        if age < 3 * DAY_MS {
            format!("Nothing has it open, but we can't tell which session it belongs to and it was written {} ago. If something still needs it, it will have to recreate it.", fmt_age(age))
        } else if f.any_live {
            // No open handle is all the scan knows. Claude doesn't record which session made this, and a
            // session that is running but quiet may still expect to find it.
            format!(
                "No process has it open, but Claude doesn't record which session made it, so a running session may still expect it. It hasn't been written for {}.",
                fmt_age(age)
            )
        } else {
            format!("No Claude session is registered as running and no process has it open. It hasn't been written for {}.", fmt_age(age))
        }
    } else if age < HOUR_MS {
        format!("Its session isn't running, but something wrote here {} ago, so check before deleting.", fmt_age(age))
    } else {
        "Its session isn't running and no process has it open.".into()
    };

    (what, lose, knock)
}

fn label_for(c: &Candidate, owner: &Owner, project: Option<&str>) -> String {
    let short = |s: &str| s.chars().take(8).collect::<String>();
    let who = owner.name.clone().or_else(|| owner.session_id.as_deref().map(short)).or_else(|| owner.job_id.clone());
    match c.source {
        Source::Job => format!("{} · {}", who.unwrap_or_else(|| "job".into()), c.name),
        Source::SessionTemp => format!("{} · session temp", who.unwrap_or_else(|| short(&c.name))),
        Source::Scratchpad => format!("Scratchpad {}", c.name),
        Source::Loose => c.name.clone(),
        Source::Transcript => match (&owner.name, project) {
            (Some(n), _) => format!("{n} · transcript"),
            (None, Some(p)) => format!("{} · transcript ({p})", short(&c.name)),
            _ => format!("{} · transcript", short(&c.name)),
        },
        Source::FileHistory => format!("{} · edit history", who.unwrap_or_else(|| short(&c.name))),
    }
}

/* ------------------------------------------------------------------------------------------ */
/*  Scanning                                                                                   */
/* ------------------------------------------------------------------------------------------ */

/// How much of the end of a live session's transcript is searched for scratchpad paths.
const LINK_TAIL_BYTES: u64 = 8 * 1024 * 1024;
/// Sub-agent transcripts searched per session (the newest ones), and how much of each.
const LINK_SUBAGENT_FILES: usize = 8;
const LINK_SUBAGENT_TAIL: u64 = 1024 * 1024;

/// The last `max` bytes of a file (or all of it, if it is shorter).
fn read_tail(path: &Path, max: u64) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max))).ok()?;
    let mut buf = Vec::with_capacity(len.min(max) as usize);
    f.take(max).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Every id that follows `prefix` (for example `claude-501/s/`) in raw bytes. An id is the whole run
/// of letters, digits, `-`, `_` and `.` after the prefix, so `s/1234` never matches `s/12345`.
pub(crate) fn scratch_ids_in(buf: &[u8], prefix: &[u8]) -> HashSet<String> {
    let mut out = HashSet::new();
    if prefix.is_empty() || buf.len() < prefix.len() {
        return out;
    }
    let first = prefix[0];
    let last_start = buf.len() - prefix.len();
    let mut i = 0;
    while i <= last_start {
        match buf[i..=last_start].iter().position(|b| *b == first) {
            Some(off) => i += off,
            None => break,
        }
        if buf[i..].starts_with(prefix) {
            let start = i + prefix.len();
            let len = buf[start..].iter().take_while(|b| b.is_ascii_alphanumeric() || matches!(**b, b'-' | b'_' | b'.')).count();
            let id = String::from_utf8_lossy(&buf[start..start + len]);
            let id = id.trim_end_matches('.');
            if !id.is_empty() {
                out.insert(id.to_string());
            }
            i = start + len;
        } else {
            i += 1;
        }
    }
    out
}

/// Claude doesn't record which session made a scratchpad, but a running session's transcript names
/// the folder whenever it wrote there. Looks at the end of each running session's transcript (and of
/// its newest sub-agent transcripts) for `claude-<uid>/s/<id>`; the first running session that
/// mentions a scratchpad becomes its owner. Read-only: names are matched, nothing is kept.
pub(crate) fn link_scratchpads(roots: &Roots, cands: &[Candidate], sessions: &[SessionRec]) -> HashMap<String, String> {
    let mut links: HashMap<String, String> = HashMap::new();
    let wanted: HashSet<&str> = cands.iter().filter(|c| c.source == Source::Scratchpad).map(|c| c.name.as_str()).collect();
    let Some(tmp_name) = roots.claude_tmp.file_name() else { return links };
    if wanted.is_empty() {
        return links;
    }
    let prefix = format!("{}/s/", tmp_name.to_string_lossy()).into_bytes();
    for s in sessions.iter().filter(|s| s.live) {
        let Some(tc) = cands.iter().find(|c| c.source == Source::Transcript && c.session_id.as_deref() == Some(s.session_id.as_str())) else { continue };
        let mut found: HashSet<String> = HashSet::new();
        if tc.path.extension().is_some_and(|e| e == "jsonl") {
            if let Some(buf) = read_tail(&tc.path, LINK_TAIL_BYTES) {
                found.extend(scratch_ids_in(&buf, &prefix));
            }
        }
        if let Some(folder) = tc.members.iter().find(|m| is_real_dir(m)) {
            let subs = folder.join("subagents");
            if is_real_dir(&subs) {
                let mut files: Vec<(i64, PathBuf)> = fs::read_dir(&subs)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false) && e.file_name().to_string_lossy().ends_with(".jsonl"))
                    .filter_map(|e| Some((sys::mtime_ms(&e.metadata().ok()?), e.path())))
                    .collect();
                files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                for (_, f) in files.into_iter().take(LINK_SUBAGENT_FILES) {
                    if let Some(buf) = read_tail(&f, LINK_SUBAGENT_TAIL) {
                        found.extend(scratch_ids_in(&buf, &prefix));
                    }
                }
            }
        }
        for id in found {
            if wanted.contains(id.as_str()) {
                links.entry(id).or_insert_with(|| s.session_id.clone());
            }
        }
    }
    links
}

fn child_count(dir: &Path) -> Option<u64> {
    Some(fs::read_dir(dir).ok()?.flatten().count() as u64)
}

fn is_real_dir(p: &Path) -> bool {
    fs::symlink_metadata(p).map(|m| m.file_type().is_dir()).unwrap_or(false)
}

fn session_info(s: &SessionRec, now: i64) -> SessionInfo {
    SessionInfo {
        pid: s.pid,
        session_id: s.session_id.clone(),
        name: s.name.clone(),
        cwd: s.cwd.clone(),
        status: s.status.clone(),
        started_at: s.started_at,
        updated_at: s.updated_at,
        idle_ms: (s.status.as_deref() == Some("idle")).then(|| s.status_updated_at.or(s.updated_at)).flatten().map(|t| (now - t).max(0)),
    }
}

/// Scans with an explicit snapshot of the running machine. Reads the folders in `roots`; deletes nothing.
pub(crate) fn scan_with(roots: &Roots, probes: &Probes) -> ScanResult {
    scan_with_cap(roots, probes, MAX_WALK_ENTRIES)
}

pub(crate) fn scan_with_cap(roots: &Roots, probes: &Probes, max_walk: u64) -> ScanResult {
    let now = probes.now_ms;
    let mut warnings: Vec<String> = Vec::new();
    let mut sessions = read_sessions(&roots.sessions_dir, &mut warnings);
    mark_live(&mut sessions, &probes.proc_starts);
    let jobs = read_jobs(&roots.jobs_dir, &mut warnings);
    let cands = list_candidates(roots, &mut warnings);
    let known: HashSet<String> =
        cands.iter().filter(|c| c.source == Source::Transcript).filter_map(|c| c.session_id.clone()).collect();
    let scratch_links = link_scratchpads(roots, &cands, &sessions);
    let any_live = sessions.iter().any(|s| s.live);
    let world = World { now, tz: probes.utc_offset_s, sessions: &sessions, jobs: &jobs, known_sessions: &known, scratch_links: &scratch_links };
    if !probes.handles_ok {
        warnings.push("Open files could not be checked, so nothing is marked \"in use\" and deleting is blocked until that works.".into());
    }

    let walked = walk_all(&cands, max_walk);
    let mut items: Vec<Item> = Vec::with_capacity(cands.len());
    let (mut partial_n, mut unreadable_n) = (0usize, 0usize);
    for (c, w) in cands.iter().zip(walked) {
        let Some(w) = w else { continue }; // vanished while scanning
        if w.partial {
            partial_n += 1;
        }
        if w.errors > 0 {
            unreadable_n += 1;
        }
        let owner = world.owner_of(c);
        let in_use = in_use_by(&probes.handles, &c.members);
        let path_str = c.path.to_string_lossy().to_string();
        let project = c.slug.as_deref().map(|s| slug_label(s, &roots.home));
        let job = owner.job_id.as_deref().and_then(|j| world.job_by_id(j));
        let facts = Facts {
            source: c.source,
            name: &c.name,
            is_dir: c.is_dir,
            owner: &owner,
            job,
            project: project.clone(),
            files: w.files,
            bytes: w.bytes,
            last_write: w.newest_ms,
            partial: w.partial,
            hint: w.dominant_hint(),
            in_use: &in_use,
            git_repos: w.git_repos,
            any_live,
            task_outputs: (c.source == Source::SessionTemp).then(|| child_count(&c.path.join("tasks"))).flatten(),
            has_scratchpad: c.source == Source::SessionTemp && is_real_dir(&c.path.join("scratchpad")),
            has_folder: c.source == Source::Transcript && c.members.get(1).is_some_and(|m| is_real_dir(m)),
            now,
            tz: probes.utc_offset_s,
        };
        let (what, lose, knock_on) = describe(&facts);
        let severity = apply_risk_floors(severity_for(c.source, !in_use.is_empty(), &owner, w.newest_ms, now), c.source, &owner, w.git_repos, any_live);
        items.push(Item {
            id: item_id(&path_str),
            source: c.source,
            path: path_str,
            label: label_for(c, &owner, project.as_deref()),
            bytes: w.bytes,
            files: w.files,
            last_write: w.newest_ms,
            partial: w.partial,
            severity,
            owner,
            in_use_by: in_use,
            what,
            lose,
            knock_on,
            fingerprint: w.fingerprint(),
        });
    }
    if partial_n > 0 {
        warnings.push(format!(
            "{partial_n} item{} too large to measure completely (stopped at {} entries), so {} real size and date may be larger. Page Sweep won't delete {}: remove {} by hand.",
            if partial_n == 1 { " is" } else { "s are" },
            fmt_count(max_walk),
            if partial_n == 1 { "its" } else { "their" },
            if partial_n == 1 { "it" } else { "them" },
            if partial_n == 1 { "it" } else { "them" }
        ));
    }
    if unreadable_n > 0 {
        warnings.push(format!("{unreadable_n} item{} had folders that could not be read, so its size may be understated.", if unreadable_n == 1 { "" } else { "s" }));
    }
    items.sort_by(|a, b| a.last_write.cmp(&b.last_write).then_with(|| a.path.cmp(&b.path)));

    ScanResult {
        scanned_at: now,
        live_sessions: sessions.iter().filter(|s| s.live).map(|s| session_info(s, now)).collect(),
        jobs: jobs
            .iter()
            .filter(|j| j.has_state)
            .map(|j| JobInfo {
                id: j.id.clone(),
                session_id: j.session_id.clone(),
                name: j.name.clone(),
                state: j.state.clone(),
                detail: j.detail.clone(),
                cwd: j.cwd.clone(),
                updated_at: j.updated_at,
                live: world.job_live(j),
                tasks: j.fan_labels.len(),
            })
            .collect(),
        items,
        warnings,
    }
}

/// Gathers the real machine's running processes and open files, then scans. Read-only.
pub(crate) fn scan_system(roots: &Roots) -> ScanResult {
    let mut pre_warnings = Vec::new();
    let now = now_ms();
    let sessions = read_sessions(&roots.sessions_dir, &mut Vec::new());
    let proc_starts = match probe_proc_starts() {
        Ok(m) => m,
        Err(e) => {
            // Fall back to "does the pid exist": a reused pid then looks live, which is the safe direction.
            pre_warnings.push(format!("Could not read process start times ({e}); sessions are judged by pid alone."));
            sessions.iter().filter(|s| sys::pid_exists(s.pid)).map(|s| (s.pid, String::new())).collect()
        }
    };
    let (handles, handles_ok) = match probe_handles(&roots.watched_prefixes(), roots.uid) {
        Ok(h) => (h, true),
        Err(e) => {
            pre_warnings.push(e);
            (Vec::new(), false)
        }
    };
    let probes = Probes { now_ms: now, utc_offset_s: sys::utc_offset_secs(now), proc_starts, handles, handles_ok };
    let mut result = scan_with(roots, &probes);
    pre_warnings.extend(result.warnings);
    result.warnings = pre_warnings;
    result
}

/* ------------------------------------------------------------------------------------------ */
/*  Detail and listing                                                                         */
/* ------------------------------------------------------------------------------------------ */

/// The largest direct children of an item (a transcript's own two parts count as its children).
pub(crate) fn detail_children(source: Source, path: &Path, max_entries: u64, limit: usize) -> Vec<Child> {
    let mut targets: Vec<(String, PathBuf)> = Vec::new();
    if source == Source::Transcript {
        for m in members_of(source, path) {
            if let Some(n) = m.file_name() {
                targets.push((n.to_string_lossy().to_string(), m));
            }
        }
    } else if is_real_dir(path) {
        if let Ok(rd) = fs::read_dir(path) {
            for e in rd.flatten() {
                targets.push((e.file_name().to_string_lossy().to_string(), e.path()));
            }
        }
    } else if let Some(n) = path.file_name() {
        targets.push((n.to_string_lossy().to_string(), path.to_path_buf()));
    }
    let mut out: Vec<Child> = targets
        .into_iter()
        .filter_map(|(name, p)| {
            let s = walk_stats(&p, max_entries)?;
            Some(Child { name, bytes: s.bytes, files: s.files, last_write: s.newest_ms, dir: is_real_dir(&p) })
        })
        .collect();
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    out.truncate(limit);
    out
}

#[derive(Clone, Debug)]
pub(crate) struct ListEntry {
    pub rel: String,
    pub bytes: u64,
    pub mtime: i64,
}

/// The largest `limit` files (by disk use) inside the item's members, with paths relative to `base`,
/// and the total number of files seen. Reads names, sizes and dates only; never file contents.
pub(crate) fn largest_files(members: &[PathBuf], base: &Path, limit: usize, max_entries: u64) -> (Vec<ListEntry>, u64) {
    let mut all: Vec<ListEntry> = Vec::new();
    let mut total = 0u64;
    let mut seen = 0u64;
    let mut stack: Vec<PathBuf> = members.to_vec();
    while let Some(p) = stack.pop() {
        let Ok(md) = fs::symlink_metadata(&p) else { continue };
        seen += 1;
        if seen > max_entries {
            break;
        }
        if md.file_type().is_dir() {
            if let Ok(rd) = fs::read_dir(&p) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        } else {
            total += 1;
            all.push(ListEntry {
                rel: p.strip_prefix(base).unwrap_or(&p).to_string_lossy().to_string(),
                bytes: sys::blocks_bytes(&md),
                mtime: sys::mtime_ms(&md),
            });
            if all.len() > limit * 4 {
                all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.rel.cmp(&b.rel)));
                all.truncate(limit);
            }
        }
    }
    all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.rel.cmp(&b.rel)));
    all.truncate(limit);
    (all, total)
}

/// The text "Ask Claude" would send: what kind of item it is, sizes and dates, the owning job's
/// name/state/detail and the largest entries as relative paths. Never file contents, never
/// absolute paths.
pub(crate) fn build_listing(item: &Item, job: Option<&JobInfo>, entries: &[ListEntry], total_files: u64, tz: i64) -> String {
    let mut s = String::new();
    s.push_str("An item Page Sweep found among old Claude Code session data.\n");
    s.push_str(&format!("Kind: {}\n", item.source.as_str()));
    s.push_str(&format!("Size on disk: {} in {} files\n", fmt_bytes(item.bytes), fmt_count(item.files)));
    s.push_str(&format!("Last written: {}\n", fmt_ymd(item.last_write, tz)));
    s.push_str(&format!("Owning session running: {}\n", if item.owner.live { "yes" } else { "no" }));
    if let Some(j) = job {
        s.push_str(&format!("Owning job: {}\n", j.name.as_deref().unwrap_or("(unnamed)")));
        s.push_str(&format!("Job state: {}\n", j.state.as_deref().unwrap_or("(unknown)")));
        if let Some(d) = j.detail.as_deref() {
            s.push_str(&format!("Job detail: {d}\n"));
        }
    }
    s.push_str(&format!("\nLargest {} of {} files (size on disk, last written, path inside the item):\n", entries.len(), fmt_count(total_files)));
    for e in entries {
        s.push_str(&format!("{}\t{}\t{}\n", fmt_bytes(e.bytes), fmt_ymd(e.mtime, tz), e.rel));
    }
    s
}

/* ------------------------------------------------------------------------------------------ */
/*  Deleting                                                                                   */
/* ------------------------------------------------------------------------------------------ */

/// Removes `path` bottom-up with `lstat` only: files and symlinks are unlinked (never followed),
/// folders are removed after their contents, and nothing on another filesystem is touched.
/// Adds the disk bytes of everything actually removed to `removed`.
pub(crate) fn remove_tree(path: &Path, root_dev: u64, depth: u32, removed: &mut u64) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let md = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !md.file_type().is_dir() {
        fs::remove_file(path)?;
        *removed += sys::blocks_bytes(&md);
        return Ok(());
    }
    if sys::dev(&md) != root_dev {
        return Err(Error::other(format!("{} is on another filesystem and was left in place", path.display())));
    }
    if depth > 1000 {
        return Err(Error::other("folders nested too deeply"));
    }
    sys::make_dir_usable(path, &md);
    let mut first_err: Option<Error> = None;
    match fs::read_dir(path) {
        Ok(rd) => {
            for e in rd {
                match e {
                    Ok(e) => {
                        if let Err(err) = remove_tree(&e.path(), root_dev, depth + 1, removed) {
                            first_err.get_or_insert(err);
                        }
                    }
                    Err(err) => {
                        first_err.get_or_insert(err);
                    }
                }
            }
        }
        Err(err) => {
            first_err.get_or_insert(err);
        }
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    fs::remove_dir(path)?;
    *removed += sys::blocks_bytes(&md);
    Ok(())
}

/// Removes `member` (an item, or one half of a transcript) from under `root` without ever following a
/// link: on unix every folder from `root` down is opened with `O_NOFOLLOW | O_DIRECTORY` and its
/// identity re-checked, and every entry is unlinked relative to the open folder (`unlinkat`), so a
/// folder swapped for a symlink between the checks and the unlink makes the delete fail instead of
/// following the link. Adds the disk bytes of what was removed to `removed`.
#[cfg(unix)]
pub(crate) fn remove_member(root: &Path, member: &Path, removed: &mut u64) -> std::io::Result<()> {
    fdremove::remove_member(root, member, removed)
}

/// Windows is not supported by Page Sweep (the roots are `None` there); this keeps the build whole.
#[cfg(not(unix))]
pub(crate) fn remove_member(_root: &Path, member: &Path, removed: &mut u64) -> std::io::Result<()> {
    let dev = fs::symlink_metadata(member).map(|md| sys::dev(&md)).unwrap_or(0);
    remove_tree(member, dev, 0, removed)
}

#[cfg(unix)]
mod fdremove {
    use super::sys;
    use std::ffi::{CStr, CString, OsStr};
    use std::io::{Error, ErrorKind, Result};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Component, Path};

    const OPEN_DIR: libc::c_int = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

    fn cstring(name: &OsStr) -> Result<CString> {
        CString::new(name.as_bytes()).map_err(|_| Error::new(ErrorKind::InvalidInput, "a name contains a NUL byte"))
    }

    fn own(fd: libc::c_int) -> Result<OwnedFd> {
        if fd < 0 {
            Err(Error::last_os_error())
        } else {
            // SAFETY: `fd` is a freshly opened descriptor that nothing else owns.
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        }
    }

    fn open_root(root: &Path) -> Result<OwnedFd> {
        let c = cstring(root.as_os_str())?;
        // SAFETY: `c` is a valid C string.
        own(unsafe { libc::open(c.as_ptr(), OPEN_DIR) })
    }

    fn open_dir_at(parent: RawFd, name: &CStr) -> Result<OwnedFd> {
        // SAFETY: `name` is a valid C string and `parent` is an open descriptor.
        own(unsafe { libc::openat(parent, name.as_ptr(), OPEN_DIR) })
    }

    #[allow(clippy::unnecessary_cast)]
    fn dev_of(st: &libc::stat) -> u64 {
        st.st_dev as u64
    }

    #[allow(clippy::unnecessary_cast)]
    fn is_dir(st: &libc::stat) -> bool {
        (st.st_mode as u32 & libc::S_IFMT as u32) == libc::S_IFDIR as u32
    }

    #[allow(clippy::unnecessary_cast)]
    fn disk_bytes(st: &libc::stat) -> u64 {
        (st.st_blocks as u64) * 512
    }

    fn stat_at(parent: RawFd, name: &CStr) -> Result<libc::stat> {
        // SAFETY: `st` is a plain C struct that fstatat fills in; `name` is a valid C string.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstatat(parent, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            Err(Error::last_os_error())
        } else {
            Ok(st)
        }
    }

    fn fstat(fd: RawFd) -> Result<libc::stat> {
        // SAFETY: `st` is a plain C struct that fstat fills in.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd, &mut st) } != 0 {
            Err(Error::last_os_error())
        } else {
            Ok(st)
        }
    }

    /// Unlinks (or, with `AT_REMOVEDIR`, removes) `name` inside `parent`. Already gone counts as done.
    fn unlink_at(parent: RawFd, name: &CStr, flags: libc::c_int) -> Result<()> {
        // SAFETY: `name` is a valid C string and `parent` is an open descriptor.
        if unsafe { libc::unlinkat(parent, name.as_ptr(), flags) } != 0 {
            let e = Error::last_os_error();
            if e.kind() == ErrorKind::NotFound {
                return Ok(());
            }
            return Err(e);
        }
        Ok(())
    }

    /// The names inside an open folder, read through its descriptor (not through its path).
    fn list_names(dir: RawFd) -> Result<Vec<CString>> {
        // SAFETY: fcntl duplicates the descriptor; fdopendir takes over the copy and closedir closes it.
        let copy = unsafe { libc::fcntl(dir, libc::F_DUPFD_CLOEXEC, 0) };
        if copy < 0 {
            return Err(Error::last_os_error());
        }
        let d = unsafe { libc::fdopendir(copy) };
        if d.is_null() {
            let e = Error::last_os_error();
            unsafe { libc::close(copy) };
            return Err(e);
        }
        let mut names = Vec::new();
        loop {
            // SAFETY: `d` is an open directory stream used by this thread only. A NULL result means
            // the end (or a read error, which leaves entries behind and so fails the final rmdir).
            let ent = unsafe { libc::readdir(d) };
            if ent.is_null() {
                break;
            }
            // SAFETY: d_name of a returned entry is a NUL-terminated string.
            let name = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) };
            if name.to_bytes() != b"." && name.to_bytes() != b".." {
                names.push(name.to_owned());
            }
        }
        unsafe { libc::closedir(d) };
        Ok(names)
    }

    /// Opens the folder `name` inside `parent` without following a link, and checks that what was
    /// opened is the folder that was just looked at (`st`). A folder we own that is read-only is made
    /// writable first (go module caches are 0555), through the verified descriptor.
    fn open_checked(parent: RawFd, name: &CStr, st: &libc::stat) -> Result<OwnedFd> {
        let mut opened = open_dir_at(parent, name);
        if let Err(e) = &opened {
            if e.raw_os_error() == Some(libc::EACCES) && st.st_uid == sys::current_uid() {
                // SAFETY: valid C string; AT_SYMLINK_NOFOLLOW means a link swapped in meanwhile is not followed.
                unsafe { libc::fchmodat(parent, name.as_ptr(), (st.st_mode as u32 | 0o700) as libc::mode_t, libc::AT_SYMLINK_NOFOLLOW) };
                opened = open_dir_at(parent, name);
            }
        }
        let fd = opened?;
        let now = fstat(fd.as_raw_fd())?;
        #[allow(clippy::unnecessary_cast)]
        let same = is_dir(&now) && dev_of(&now) == dev_of(st) && now.st_ino as u64 == st.st_ino as u64;
        if !same {
            return Err(Error::other("a folder was replaced while it was being deleted, so it was left in place"));
        }
        if (now.st_mode as u32) & 0o700 != 0o700 && now.st_uid == sys::current_uid() {
            // SAFETY: fchmod on a descriptor we just verified.
            unsafe { libc::fchmod(fd.as_raw_fd(), (now.st_mode as u32 | 0o700) as libc::mode_t) };
        }
        Ok(fd)
    }

    /// Removes `name` inside `parent` (a file or link is unlinked; a folder is emptied, then removed).
    /// `shown` is the path of `parent`, used only in messages.
    fn remove_entry(parent: RawFd, name: &CStr, shown: &Path, root_dev: u64, depth: u32, removed: &mut u64) -> Result<()> {
        let st = match stat_at(parent, name) {
            Ok(st) => st,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if !is_dir(&st) {
            unlink_at(parent, name, 0)?;
            *removed += disk_bytes(&st);
            return Ok(());
        }
        let here = shown.join(OsStr::from_bytes(name.to_bytes()));
        if dev_of(&st) != root_dev {
            return Err(Error::other(format!("{} is on another filesystem and was left in place", here.display())));
        }
        if depth > 1000 {
            return Err(Error::other("folders nested too deeply"));
        }
        let fd = open_checked(parent, name, &st)?;
        let mut first_err: Option<Error> = None;
        match list_names(fd.as_raw_fd()) {
            Ok(names) => {
                for n in names {
                    if let Err(e) = remove_entry(fd.as_raw_fd(), &n, &here, root_dev, depth + 1, removed) {
                        first_err.get_or_insert(e);
                    }
                }
            }
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
        if let Some(e) = first_err {
            return Err(e);
        }
        drop(fd);
        unlink_at(parent, name, libc::AT_REMOVEDIR)?;
        *removed += disk_bytes(&st);
        Ok(())
    }

    pub(super) fn remove_member(root: &Path, member: &Path, removed: &mut u64) -> Result<()> {
        let rel = member.strip_prefix(root).map_err(|_| Error::other("the item is outside the allowed folders"))?;
        let mut comps: Vec<&OsStr> = Vec::new();
        for c in rel.components() {
            match c {
                Component::Normal(s) => comps.push(s),
                _ => return Err(Error::other("the item's path is not a plain path below its root")),
            }
        }
        let Some((leaf, folders)) = comps.split_last() else { return Err(Error::other("the item is the root itself")) };
        let moved = |e: Error| Error::other(format!("a folder on the way to the item changed ({e}), so nothing was deleted"));
        let mut cur = open_root(root).map_err(moved)?;
        for f in folders {
            let next = open_dir_at(cur.as_raw_fd(), &cstring(f)?).map_err(moved)?;
            cur = next;
        }
        let leaf = cstring(leaf)?;
        match stat_at(cur.as_raw_fd(), &leaf) {
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        // The filesystem the item must be on is its parent folder's, so an item that is itself a mount
        // point is refused (remove_entry leaves any folder on another filesystem in place).
        let parent_dev = dev_of(&fstat(cur.as_raw_fd())?);
        remove_entry(cur.as_raw_fd(), &leaf, member.parent().unwrap_or(root), parent_dev, 0, removed)
    }
}

pub(crate) struct DeleteEnv<'a> {
    pub roots: &'a Roots,
    /// Takes a fresh open-files snapshot (real: one `lsof` pass), called once per item, right
    /// before it is unlinked. An error blocks that item's delete.
    pub handles: &'a dyn Fn() -> Result<Vec<Handle>, String>,
    /// Audit log file; a failure to open it blocks every delete.
    pub log: Option<&'a Path>,
    pub now_ms: i64,
    pub max_walk: u64,
}

enum Outcome {
    Deleted(u64),
    Gone,
    Skipped(String),
    Failed(u64, String),
}

fn log_line(file: &mut Option<fs::File>, now: i64, item: &Item, outcome: &Outcome) {
    let Some(f) = file.as_mut() else { return };
    let (result, bytes, reason) = match outcome {
        Outcome::Deleted(b) => ("deleted", *b, None),
        Outcome::Gone => ("already-gone", 0, None),
        Outcome::Skipped(r) => ("skipped", 0, Some(r.as_str())),
        Outcome::Failed(b, r) => ("failed", *b, Some(r.as_str())),
    };
    let mut v = serde_json::json!({
        "time": now,
        "path": item.path,
        "source": item.source.as_str(),
        "bytes": bytes,
        "severity": item.severity.as_str(),
        "result": result,
    });
    if let Some(r) = reason {
        v["reason"] = Value::String(r.to_string());
    }
    let _ = writeln!(f, "{v}");
    let _ = f.flush();
}

fn open_log(path: &Path) -> std::io::Result<fs::File> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::OpenOptions::new().create(true).append(true).open(path)
}

/// Everything about an item's path and its parts that must hold right before anything is removed:
/// the right shape under an allowed root, no link on the way or at the item, the right kind of thing.
/// Returns the parts that exist (a transcript's `.jsonl` may be gone while its folder remains), or
/// the outcome that ends the delete: skipped with a reason, or already gone.
fn verify_item(roots: &Roots, item: &Item) -> Result<Vec<PathBuf>, Outcome> {
    let path = Path::new(&item.path);
    match check_item_path(roots, item.source, path) {
        PathCheck::Ok => {}
        PathCheck::Gone => {
            // A transcript's .jsonl may be gone while its folder remains; anything else is gone.
            if members_of(item.source, path).iter().skip(1).all(|m| fs::symlink_metadata(m).is_err()) {
                return Err(Outcome::Gone);
            }
        }
        PathCheck::Unsafe(r) => return Err(Outcome::Skipped(r)),
    }
    let mut present: Vec<PathBuf> = Vec::new();
    for m in members_of(item.source, path) {
        match fs::symlink_metadata(&m) {
            Ok(md) => {
                if md.file_type().is_symlink() {
                    return Err(Outcome::Skipped("A part of the item is a symbolic link, so Page Sweep leaves it alone.".into()));
                }
                if !kind_ok(item.source, &md) {
                    return Err(Outcome::Skipped("The item is not the kind of file or folder expected.".into()));
                }
                present.push(m);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Outcome::Skipped(format!("Could not inspect the item: {e}."))),
        }
    }
    if present.is_empty() {
        return Err(Outcome::Gone);
    }
    Ok(present)
}

fn delete_one(env: &DeleteEnv, item: &Item, page_fingerprint: &str) -> Outcome {
    // A walk that stopped at the entry cap never saw everything inside, and neither would the
    // re-measure below (it stops at the same entry), so a write beyond that point would go unnoticed.
    if item.partial {
        return Outcome::Skipped(format!(
            "Too large to check completely (the scan stopped at {} entries), so Page Sweep won't delete it. Remove it by hand.",
            fmt_count(env.max_walk)
        ));
    }
    if page_fingerprint != item.fingerprint {
        return Outcome::Skipped("It changed since the page scanned it. Scan again.".into());
    }
    let path = Path::new(&item.path);
    if let Err(outcome) = verify_item(env.roots, item) {
        return outcome;
    }
    let members = members_of(item.source, path);

    // Measure again: anything newer or a different size means someone is still writing here.
    let Some(fresh) = walk_members(&members, env.max_walk) else { return Outcome::Gone };
    if fresh.fingerprint() != item.fingerprint {
        return Outcome::Skipped("Its last write or size changed since the scan. Scan again.".into());
    }

    // Last check, as close to the unlink as it can be: who has anything in here open right now.
    let handles = match (env.handles)() {
        Ok(h) => h,
        Err(e) => return Outcome::Skipped(format!("Open files could not be checked: {e}")),
    };
    let busy = in_use_by(&handles, &members);
    if let Some(u) = busy.first() {
        let (more, have) = match busy.len() - 1 {
            0 => (String::new(), "has"),
            n => (format!(" and {n} more"), "have"),
        };
        return Outcome::Skipped(format!(
            "In use right now: {} (pid {}){more} {have} it open or {} working in it.",
            u.command,
            u.pid,
            if have == "has" { "is" } else { "are" }
        ));
    }

    // The re-measure and the open-files pass each take a moment, so look at the path again now.
    // (The removal below also refuses to follow a link that appears after this point.)
    let present = match verify_item(env.roots, item) {
        Ok(p) => p,
        Err(outcome) => return outcome,
    };

    let root = env.roots.root_for(item.source);
    let mut removed = 0u64;
    let mut failure: Option<String> = None;
    // The folder part goes first so a half-finished delete leaves the transcript file itself intact.
    for m in present.iter().rev() {
        if let Err(e) = remove_member(root, m, &mut removed) {
            failure = Some(e.to_string());
            break;
        }
    }
    match failure {
        None => Outcome::Deleted(removed),
        Some(e) => Outcome::Failed(removed, format!("Could not delete everything: {e}")),
    }
}

/// Deletes the requested items, one by one, re-checking each right before. `requests` pairs an
/// item id with the fingerprint the page saw. Anything that fails a check is skipped with a reason.
pub(crate) fn delete_items(env: &DeleteEnv, items: &HashMap<String, Item>, requests: &[(String, String)]) -> Vec<DeleteResult> {
    let mut log = match env.log {
        Some(p) => match open_log(p) {
            Ok(f) => Some(f),
            Err(e) => {
                let reason = format!("The audit log could not be opened ({e}), so nothing was deleted.");
                return requests.iter().map(|(id, _)| DeleteResult { id: id.clone(), ok: false, bytes: 0, reason: Some(reason.clone()) }).collect();
            }
        },
        None => None,
    };
    let mut results = Vec::with_capacity(requests.len());
    for (id, fp) in requests {
        let Some(item) = items.get(id) else {
            results.push(DeleteResult { id: id.clone(), ok: false, bytes: 0, reason: Some("Page Sweep doesn't know this item any more. Scan again.".into()) });
            continue;
        };
        let outcome = delete_one(env, item, fp);
        log_line(&mut log, env.now_ms, item, &outcome);
        results.push(match outcome {
            Outcome::Deleted(b) => DeleteResult { id: id.clone(), ok: true, bytes: b, reason: None },
            Outcome::Gone => DeleteResult { id: id.clone(), ok: true, bytes: 0, reason: Some("Already gone.".into()) },
            Outcome::Skipped(r) => DeleteResult { id: id.clone(), ok: false, bytes: 0, reason: Some(r) },
            Outcome::Failed(b, r) => DeleteResult { id: id.clone(), ok: false, bytes: b, reason: Some(r) },
        });
    }
    results
}

/* ------------------------------------------------------------------------------------------ */
/*  Tauri state and commands                                                                   */
/* ------------------------------------------------------------------------------------------ */

#[derive(Default)]
struct Stored {
    items: HashMap<String, Item>,
    jobs: Vec<JobInfo>,
}

#[derive(Default)]
struct Inner {
    last: Mutex<Stored>,
    deleting: AtomicBool,
}

/// The last scan, kept so the page only ever sends ids back, never paths.
#[derive(Clone, Default)]
pub struct SweepState(Arc<Inner>);

struct DeleteGuard(Arc<Inner>);
impl Drop for DeleteGuard {
    fn drop(&mut self) {
        self.0.deleting.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn identifier_ok(id: &str) -> bool {
    id == SWEEP_ID
}

pub(crate) fn guard<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    if identifier_ok(&app.config().identifier) {
        Ok(())
    } else {
        Err("Page Sweep commands only run inside Page Sweep.".into())
    }
}

fn roots_or_err() -> Result<Roots, String> {
    Roots::system().ok_or_else(|| "Scanning Claude session data is not supported on this system yet.".to_string())
}

fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> impl std::future::Future<Output = Result<T, String>> {
    let h = tauri::async_runtime::spawn_blocking(f);
    async move { h.await.map_err(|e| e.to_string()) }
}

#[tauri::command]
pub async fn sweep_overview(app: AppHandle) -> Result<Overview, String> {
    guard(&app)?;
    blocking(|| {
        let now = now_ms();
        let roots = Roots::system();
        let probe = roots.as_ref().map(|r| r.home.clone()).or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("/"));
        let (total, free) = sys::disk_space(&probe).unwrap_or((0, 0));
        let tmp = roots.as_ref().map(|r| r.tmp_root.clone()).unwrap_or_default();
        let claude_tmp = roots.as_ref().map(|r| r.claude_tmp.clone()).unwrap_or_default();
        Overview {
            boot_time: boot_time_ms().unwrap_or(0),
            now,
            disk: Disk { total, free },
            platform_supported: roots.is_some(),
            tmp_root: tmp.to_string_lossy().to_string(),
            claude_tmp: claude_tmp.to_string_lossy().to_string(),
        }
    })
    .await
}

#[tauri::command]
pub async fn sweep_scan(app: AppHandle, state: State<'_, SweepState>) -> Result<ScanResult, String> {
    guard(&app)?;
    let roots = roots_or_err()?;
    let st = state.inner().clone();
    blocking(move || {
        let result = scan_system(&roots);
        if let Ok(mut last) = st.0.last.lock() {
            last.items = result.items.iter().map(|i| (i.id.clone(), i.clone())).collect();
            last.jobs = result.jobs.clone();
        }
        result
    })
    .await
}

/// The check before a read-only command walks an item. The listing is sent to api.anthropic.com, so it
/// gets the same path check a delete does (right shape, no link on the way or at the item, inside the
/// root), not just a look at the path's text: a folder that became a link since the scan would
/// otherwise be followed to somewhere outside Claude's own folders.
pub(crate) fn readable_item(roots: &Roots, item: &Item) -> Result<(), String> {
    let path = Path::new(&item.path);
    match check_item_path(roots, item.source, path) {
        PathCheck::Ok => Ok(()),
        // A transcript whose .jsonl is gone but whose folder is still there can still be looked at.
        PathCheck::Gone if item.source == Source::Transcript && members_of(item.source, path).iter().skip(1).any(|m| is_real_dir(m)) => Ok(()),
        PathCheck::Gone => Err("That item is gone. Scan again.".to_string()),
        PathCheck::Unsafe(reason) => Err(reason),
    }
}

/// One folder per distinct volume that holds the top folder of any of these sources.
pub(crate) fn volume_probes(roots: &Roots, sources: impl IntoIterator<Item = Source>) -> Vec<PathBuf> {
    let mut seen: HashSet<u64> = HashSet::new();
    let mut out = Vec::new();
    for src in sources {
        let root = roots.root_for(src);
        if let Ok(md) = fs::metadata(root) {
            if seen.insert(sys::dev(&md)) {
                out.push(root.to_path_buf());
            }
        }
    }
    out
}

/// Free bytes on each probed volume right now (`None` where it could not be read).
pub(crate) fn free_now(probes: &[PathBuf]) -> Vec<Option<u64>> {
    probes.iter().map(|p| sys::disk_space(p).map(|d| d.1)).collect()
}

/// What the volumes gained between two readings, added up. A volume that lost space (other programs
/// writing meanwhile) counts as a loss against the others, and the total never goes below zero.
pub(crate) fn freed_between(before: &[Option<u64>], after: &[Option<u64>]) -> u64 {
    let total: i128 = before.iter().zip(after).filter_map(|(b, a)| Some((*a)? as i128 - (*b)? as i128)).sum();
    total.max(0) as u64
}

fn lookup(state: &SweepState, id: &str) -> Result<(Item, Vec<JobInfo>), String> {
    let last = state.0.last.lock().map_err(|_| "Page Sweep's scan data is unavailable.".to_string())?;
    let item = last.items.get(id).cloned().ok_or("Page Sweep doesn't know this item. Scan again.")?;
    Ok((item, last.jobs.clone()))
}

#[tauri::command]
pub async fn sweep_detail(app: AppHandle, state: State<'_, SweepState>, id: String) -> Result<Detail, String> {
    guard(&app)?;
    let roots = roots_or_err()?;
    let (item, _) = lookup(state.inner(), &id)?;
    blocking(move || {
        let path = Path::new(&item.path);
        readable_item(&roots, &item)?;
        Ok(Detail { id, children: detail_children(item.source, path, MAX_WALK_ENTRIES, DETAIL_CHILDREN) })
    })
    .await?
}

#[tauri::command]
pub async fn sweep_listing(app: AppHandle, state: State<'_, SweepState>, id: String) -> Result<String, String> {
    guard(&app)?;
    let roots = roots_or_err()?;
    let (item, jobs) = lookup(state.inner(), &id)?;
    blocking(move || {
        let path = Path::new(&item.path);
        readable_item(&roots, &item)?;
        let members = members_of(item.source, path);
        let base = if item.source != Source::Transcript && is_real_dir(path) { path.to_path_buf() } else { path.parent().unwrap_or(path).to_path_buf() };
        let (entries, total) = largest_files(&members, &base, LISTING_ENTRIES, MAX_WALK_ENTRIES);
        let job = item.owner.job_id.as_deref().and_then(|j| jobs.iter().find(|x| x.id == j));
        Ok(build_listing(&item, job, &entries, total, sys::utc_offset_secs(now_ms())))
    })
    .await?
}

#[tauri::command]
pub async fn sweep_delete(
    app: AppHandle,
    state: State<'_, SweepState>,
    ids: Vec<String>,
    fingerprints: Vec<String>,
) -> Result<DeleteOutcome, String> {
    guard(&app)?;
    if ids.len() != fingerprints.len() {
        return Err("Each item needs its fingerprint.".into());
    }
    let roots = roots_or_err()?;
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let log_path = dir.join("sweep-log.jsonl");
    let st = state.inner().clone();
    if st.0.deleting.swap(true, Ordering::SeqCst) {
        return Err("A delete is already running.".into());
    }
    let _guard = DeleteGuard(st.0.clone());
    blocking(move || {
        let _guard = _guard;
        let items: HashMap<String, Item> = match st.0.last.lock() {
            Ok(last) => ids.iter().filter_map(|id| last.items.get(id).map(|i| (id.clone(), i.clone()))).collect(),
            Err(_) => HashMap::new(),
        };
        let requests: Vec<(String, String)> = ids.into_iter().zip(fingerprints).collect();
        // Free space is read on every volume the requested items live on (the temp folder can be on a
        // different one from the home folder), before and after, and the gains are added up.
        let volumes = volume_probes(&roots, items.values().map(|i| i.source));
        let free_before = free_now(&volumes);
        let prefixes = roots.watched_prefixes();
        let uid = roots.uid;
        let probe = move || probe_handles(&prefixes, uid);
        let env = DeleteEnv { roots: &roots, handles: &probe, log: Some(&log_path), now_ms: now_ms(), max_walk: MAX_WALK_ENTRIES };
        let results = delete_items(&env, &items, &requests);
        if let Ok(mut last) = st.0.last.lock() {
            for r in results.iter().filter(|r| r.ok) {
                last.items.remove(&r.id);
            }
        }
        let freed_bytes = freed_between(&free_before, &free_now(&volumes));
        let disk_free = sys::disk_space(&roots.home).map(|d| d.1).unwrap_or(0);
        DeleteOutcome { results, freed_bytes, disk_free }
    })
    .await
}

/* ------------------------------------------------------------------------------------------ */
/*  Test support and tests                                                                     */
/* ------------------------------------------------------------------------------------------ */

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// A unique folder under the system temp dir, removed when dropped. Resolved through symlinks.
    pub struct TempDir(PathBuf);

    impl TempDir {
        pub fn new(label: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!("page-sweep-test-{}-{}-{label}", std::process::id(), n));
            fs::create_dir_all(&dir).unwrap();
            TempDir(fs::canonicalize(&dir).unwrap())
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
        /// Roots with `home/` and `tmp/` made inside this folder (uid 501).
        pub fn roots(&self) -> Roots {
            let home = self.0.join("home");
            let tmp = self.0.join("tmp");
            fs::create_dir_all(home.join(".claude")).unwrap();
            fs::create_dir_all(&tmp).unwrap();
            Roots::new(home, tmp, 501)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let name = self.0.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            // Only ever remove a folder this test helper made.
            if self.0.starts_with(fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir())) && name.starts_with("page-sweep-test-") {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
    }

    pub fn write(path: &Path, bytes: &[u8]) {
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    /// Sets a file's or folder's modification time (milliseconds since the epoch).
    pub fn set_mtime(path: &Path, ms: i64) {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms as u64);
        let f = fs::File::open(path).unwrap();
        f.set_times(fs::FileTimes::new().set_modified(t)).unwrap();
    }

    pub const UUID_A: &str = "020aa84b-65ce-4bd1-a9ff-99e934132eb5";
    pub const UUID_B: &str = "530f7577-eee5-4e88-9ecc-76a7ede9e675";
    pub const UUID_C: &str = "8152f746-2ec6-4b6e-aba3-6829c29065d1";
}

#[cfg(test)]
mod basic_tests {
    use super::test_support::*;
    use super::*;

    const NOW: i64 = 1_796_900_000_000; // 2026-12-10 10:53:20 UTC

    fn probes(now: i64) -> Probes {
        Probes { now_ms: now, utc_offset_s: 0, proc_starts: HashMap::new(), handles: Vec::new(), handles_ok: true }
    }

    fn scan_one(t: &TempDir, p: &Probes) -> ScanResult {
        scan_with(&t.roots(), p)
    }

    #[test]
    fn ids_and_uuids() {
        assert_eq!(item_id("/a/b"), item_id("/a/b"));
        assert_ne!(item_id("/a/b"), item_id("/a/c"));
        assert_eq!(item_id("/a/b").len(), 32);
        assert!(is_uuid(UUID_A) && !is_uuid("nope") && !is_uuid("020aa84b-65ce-4bd1-a9ff-99e934132eb"));
        assert_eq!(find_uuid(&format!("cache-break-state-{UUID_B}.json")), Some(UUID_B));
        assert_eq!(find_uuid("diff.out"), None);
    }

    #[test]
    fn time_parsing_and_formatting() {
        assert_eq!(parse_iso_ms("2026-12-05T05:39:13.426Z"), Some(1_796_449_153_426));
        assert_eq!(parse_iso_ms("2026-12-05T07:39:13+02:00"), Some(1_796_449_153_000));
        assert_eq!(parse_iso_ms("garbage"), None);
        assert_eq!(lstart_minutes("Thu Dec 10 06:23:32 2026"), lstart_minutes("Thu Dec  10 06:23:59 2026"));
        assert_eq!(fmt_day(1_796_449_153_426, 0, NOW), "5 Dec");
        assert_eq!(fmt_day(1_796_449_153_426, 0, NOW + 400 * DAY_MS), "5 Dec 2026");
        assert_eq!(fmt_count(2431), "2,431");
        assert_eq!(fmt_age(30 * HOUR_MS), "30 h");
        assert_eq!(parse_boottime("{ sec = 1796676025, usec = 863433 } Mon Dec  7 22:40:25 2026"), Some(1_796_676_025_000));
    }

    #[test]
    fn liveness_needs_matching_start_time() {
        let rec = |pid, start: &str| SessionRec {
            pid,
            session_id: format!("s{pid}"),
            name: None,
            cwd: None,
            status: None,
            proc_start: Some(start.into()),
            started_at: None,
            updated_at: None,
            status_updated_at: None,
            live: false,
        };
        let mut v = vec![rec(1, "Thu Dec 10 06:23:32 2026"), rec(2, "Thu Dec 10 06:23:32 2026"), rec(3, "Thu Dec 10 06:23:32 2026")];
        let ps = parse_ps_lstart("    1 Thu Dec 10 06:23:50 2026\n    2 Wed Dec  9 10:00:00 2026\n  999 Thu Dec 10 06:23:32 2026\n");
        mark_live(&mut v, &ps);
        assert!(v[0].live, "same start (to the minute)");
        assert!(!v[1].live, "pid reused by a different process");
        assert!(!v[2].live, "pid not running");
    }

    #[test]
    fn lsof_parse_and_component_wise_match() {
        let text = "p10\ncnode\nfcwd\nn/t/claude-501/s/1234\nf3\nn/t/claude-501/s/12345/x\np20\ncvim\nf4\nn/elsewhere/file\nf5\nn*:80\n";
        let parsed = parse_lsof(std::io::Cursor::new(text), &[PathBuf::from("/t/claude-501")], 0);
        assert_eq!(parsed.processes, 2);
        assert_eq!(parsed.handles.len(), 2);
        let a = in_use_by(&parsed.handles, &[PathBuf::from("/t/claude-501/s/1234")]);
        assert_eq!(a, vec![InUse { pid: 10, command: "node".into() }]);
        assert!(in_use_by(&parsed.handles, &[PathBuf::from("/t/claude-501/s/123")]).is_empty());
    }

    #[test]
    fn severity_table() {
        let live = Owner { kind: OwnerKind::Session, live: true, ..Default::default() };
        let dead = Owner { kind: OwnerKind::Session, live: false, ..Default::default() };
        let unk = Owner::default();
        let n = NOW;
        assert_eq!(severity_for(Source::Job, true, &dead, n - 9 * DAY_MS, n), Severity::InUse);
        assert_eq!(severity_for(Source::Transcript, false, &dead, n - 90 * DAY_MS, n), Severity::High);
        assert_eq!(severity_for(Source::Job, false, &dead, n - 10 * 60_000, n), Severity::High);
        assert_eq!(severity_for(Source::Job, false, &live, n - 5 * HOUR_MS, n), Severity::High);
        assert_eq!(severity_for(Source::Job, false, &live, n - 30 * HOUR_MS, n), Severity::Medium);
        assert_eq!(severity_for(Source::Job, false, &unk, n - 2 * DAY_MS, n), Severity::Medium);
        assert_eq!(severity_for(Source::Job, false, &unk, n - 4 * DAY_MS, n), Severity::Low);
        assert_eq!(severity_for(Source::Job, false, &dead, n - 5 * HOUR_MS, n), Severity::Low);
    }

    #[test]
    fn path_shapes_and_never_items() {
        let t = TempDir::new("shapes");
        let r = t.roots();
        let ok = |p: PathBuf, s: Source| assert_eq!(classify_path(&r, &p), Some(s), "{}", p.display());
        let no = |p: PathBuf| assert_eq!(classify_path(&r, &p), None, "{}", p.display());
        ok(r.jobs_dir.join("job1/tmp/work"), Source::Job);
        no(r.jobs_dir.join("job1/state.json"));
        no(r.jobs_dir.join("job1/tmp"));
        no(r.jobs_dir.join("job1/tmp/work/deeper"));
        ok(r.claude_tmp.join("-Users-me-proj").join(UUID_A), Source::SessionTemp);
        ok(r.claude_tmp.join("s/205328271380"), Source::Scratchpad);
        ok(r.claude_tmp.join("cov.out"), Source::Loose);
        no(r.claude_tmp.join("-Users-me-proj"));
        ok(r.projects_dir.join("-Users-me").join(format!("{UUID_A}.jsonl")), Source::Transcript);
        ok(r.projects_dir.join("-Users-me").join(UUID_A), Source::Transcript);
        no(r.projects_dir.join("-Users-me/memory"));
        no(r.projects_dir.join("-Users-me/memory/MEMORY.md"));
        ok(r.file_history_dir.join(UUID_A), Source::FileHistory);
        no(r.file_history_dir.join(".DS_Store"));
        no(r.sessions_dir.join("123.json"));
        no(r.claude_dir.join("settings.json"));
        no(r.claude_dir.join("CLAUDE.md"));
        no(r.jobs_dir.join("job1/tmp/..").join("state.json"));
        no(PathBuf::from("relative/path"));
    }

    #[test]
    fn walk_counts_and_stays_inside() {
        let t = TempDir::new("walk");
        let root = t.path().join("item");
        write(&root.join("a/pytest-of-x/f1.txt"), &[1u8; 5000]);
        write(&root.join("a/pytest-of-x/f2.txt"), &[1u8; 5000]);
        write(&root.join("a/pytest-of-x/f3.txt"), &[1u8; 5000]);
        write(&root.join("a/pytest-of-x/f4.txt"), &[1u8; 5000]);
        write(&root.join("a/pytest-of-x/f5.txt"), &[1u8; 5000]);
        let outside = t.path().join("outside");
        write(&outside.join("big.bin"), &[2u8; 100_000]);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        set_mtime(&root.join("a/pytest-of-x/f1.txt"), NOW - 2 * DAY_MS);
        let s = walk_stats(&root, MAX_WALK_ENTRIES).unwrap();
        assert!(s.files >= 5 && s.bytes >= 25_000 && s.bytes < 90_000, "symlink target must not be counted: {s:?}");
        assert_eq!(s.dominant_hint(), Some("pytest temp copies"));
        assert!(!s.partial);
        let capped = walk_stats(&root, 3).unwrap();
        assert!(capped.partial);
        assert!(walk_stats(&t.path().join("missing"), 10).is_none());
        // An empty folder falls back to its own mtime.
        let empty = t.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        set_mtime(&empty, NOW - 5 * DAY_MS);
        assert_eq!(walk_stats(&empty, 10).unwrap().newest_ms, NOW - 5 * DAY_MS);
    }

    #[test]
    fn scan_classifies_owners_and_severity() {
        let t = TempDir::new("scan");
        let r = t.roots();
        // A live session that is also a background job, with a scratch child written 3 days ago.
        write(
            &r.sessions_dir.join("100.json"),
            format!(r#"{{"pid":100,"sessionId":"{UUID_A}","name":"live one","status":"idle","procStart":"Thu Dec 10 06:23:32 2026","updatedAt":{},"cwd":"/x"}}"#, NOW - 30 * HOUR_MS).as_bytes(),
        );
        write(&r.sessions_dir.join("100.abcdef.key"), b"SECRET-TOKEN-DO-NOT-READ");
        write(
            &r.jobs_dir.join("job1/state.json"),
            format!(r#"{{"sessionId":"{UUID_A}","name":"PR task","state":"blocked","detail":"awaits sign-in","updatedAt":"2026-12-05T05:39:13.426Z","fan":[]}}"#).as_bytes(),
        );
        write(&r.jobs_dir.join("job1/tmp/work/f.txt"), b"hello");
        set_mtime(&r.jobs_dir.join("job1/tmp/work/f.txt"), NOW - 3 * DAY_MS);
        set_mtime(&r.jobs_dir.join("job1/tmp/work"), NOW - 3 * DAY_MS);
        // A dead job.
        write(&r.jobs_dir.join("job2/state.json"), format!(r#"{{"sessionId":"{UUID_B}","name":"old job","state":"done"}}"#).as_bytes());
        write(&r.jobs_dir.join("job2/tmp/old/f.txt"), b"x");
        set_mtime(&r.jobs_dir.join("job2/tmp/old/f.txt"), NOW - 9 * DAY_MS);
        set_mtime(&r.jobs_dir.join("job2/tmp/old"), NOW - 9 * DAY_MS);
        // Session temp with no record anywhere (unknown owner), 9 days old; a transcript pair; edit history.
        write(&r.claude_tmp.join("-Users-me-proj").join(UUID_C).join("tasks/t1.output"), b"out");
        set_mtime(&r.claude_tmp.join("-Users-me-proj").join(UUID_C).join("tasks/t1.output"), NOW - 9 * DAY_MS);
        set_mtime(&r.claude_tmp.join("-Users-me-proj").join(UUID_C).join("tasks"), NOW - 9 * DAY_MS);
        set_mtime(&r.claude_tmp.join("-Users-me-proj").join(UUID_C), NOW - 9 * DAY_MS);
        write(&r.projects_dir.join("-Users-me").join(format!("{UUID_B}.jsonl")), b"{}\n");
        write(&r.projects_dir.join("-Users-me").join(UUID_B).join("tool-results/x.txt"), b"x");
        write(&r.projects_dir.join("-Users-me/memory/MEMORY.md"), b"keep");
        write(&r.file_history_dir.join(UUID_B).join("abc@v2"), b"x");
        write(&r.file_history_dir.join(".DS_Store"), b"x");
        // Things that must never be items.
        write(&r.claude_tmp.join("bash-edit-diff/x"), b"x");
        write(&r.claude_tmp.join("bundled-skills/x"), b"x");
        write(&r.claude_tmp.join("loose.diff"), b"diff");
        set_mtime(&r.claude_tmp.join("loose.diff"), NOW - 6 * DAY_MS);

        let mut p = probes(NOW);
        p.proc_starts.insert(100, "Thu Dec 10 06:23:32 2026".into());
        let res = scan_one(&t, &p);
        let by = |s: Source, name: &str| res.items.iter().find(|i| i.source == s && i.path.contains(name)).unwrap_or_else(|| panic!("{s:?} {name} missing in {:?}", res.items.iter().map(|i| &i.path).collect::<Vec<_>>()));

        let work = by(Source::Job, "job1/tmp/work");
        assert_eq!(work.owner.kind, OwnerKind::Job);
        assert!(work.owner.live);
        assert_eq!(work.owner.pid, Some(100));
        assert_eq!(work.owner.idle_ms, Some(30 * HOUR_MS));
        assert_eq!(work.severity, Severity::Medium, "live owner, not written for 24 h+");
        assert!(work.what.contains("PR task") && work.what.contains("5 Dec") && work.what.contains("awaits sign-in"), "{}", work.what);
        assert!(work.knock_on.contains("pid 100"), "{}", work.knock_on);

        let old = by(Source::Job, "job2/tmp/old");
        assert!(!old.owner.live);
        assert_eq!(old.severity, Severity::Low);

        let st = by(Source::SessionTemp, UUID_C);
        assert_eq!(st.owner.kind, OwnerKind::Unknown);
        assert_eq!(st.severity, Severity::Low, "unknown owner older than 3 days");

        let tr = by(Source::Transcript, UUID_B);
        assert_eq!(tr.severity, Severity::High);
        assert_eq!(tr.files, 2, "jsonl + one file in its folder");
        assert!(tr.path.ends_with(".jsonl"));
        assert!(tr.lose.contains("could no longer resume"));

        by(Source::FileHistory, UUID_B);
        by(Source::Loose, "loose.diff");
        assert!(!res.items.iter().any(|i| i.path.contains("bash-edit-diff") || i.path.contains("bundled-skills") || i.path.contains("memory") || i.path.contains(".DS_Store") || i.path.contains("state.json")));
        assert_eq!(res.live_sessions.len(), 1);
        assert!(res.jobs.iter().any(|j| j.id == "job1" && j.live) && res.jobs.iter().any(|j| j.id == "job2" && !j.live));

        // An open file inside makes it "in use", whatever its age.
        p.handles.push(Handle { pid: 77, command: "tail".into(), fd: "3".into(), path: format!("{}/tasks/t1.output", st.path) });
        let res2 = scan_one(&t, &p);
        let st2 = res2.items.iter().find(|i| i.path == st.path).unwrap();
        assert_eq!(st2.severity, Severity::InUse);
        assert_eq!(st2.in_use_by, vec![InUse { pid: 77, command: "tail".into() }]);
    }

    #[test]
    fn commands_refuse_other_apps() {
        assert!(identifier_ok("io.github.roysinclair.pagesweep"));
        assert!(!identifier_ok("io.github.roysinclair.pageaura"));
        assert!(!identifier_ok("io.github.roysinclair.pageorbit"));
        assert!(!identifier_ok("io.github.roysinclair.pagesweep.evil"));
        let app = tauri::test::mock_app();
        assert!(guard(app.handle()).is_err(), "the mock app's identifier is not Page Sweep's");
    }

    #[test]
    fn json_shape_matches_the_contract() {
        let t = TempDir::new("json");
        let r = t.roots();
        write(&r.jobs_dir.join("j/state.json"), br#"{"sessionId":"s","name":"n"}"#);
        write(&r.jobs_dir.join("j/tmp/c/f"), b"x");
        let res = scan_with(&r, &probes(NOW));
        let v = serde_json::to_value(&res).unwrap();
        for k in ["scannedAt", "items", "liveSessions", "jobs", "warnings"] {
            assert!(v.get(k).is_some(), "scan result lacks {k}");
        }
        let item = &v["items"][0];
        for k in ["id", "source", "path", "label", "bytes", "files", "lastWrite", "partial", "owner", "inUseBy", "severity", "what", "lose", "knockOn", "fingerprint"] {
            assert!(item.get(k).is_some(), "item lacks {k}");
        }
        assert_eq!(item["source"], "job");
        assert_eq!(item["owner"]["kind"], "job");
        assert_eq!(item["owner"]["live"], false);
        assert!(item["severity"].is_string());
        let ov = serde_json::to_value(Overview { boot_time: 1, now: 2, disk: Disk { total: 3, free: 4 }, platform_supported: true, tmp_root: "/t".into(), claude_tmp: "/t/c".into() }).unwrap();
        for k in ["bootTime", "now", "disk", "platformSupported", "tmpRoot"] {
            assert!(ov.get(k).is_some(), "overview lacks {k}");
        }
        let del = serde_json::to_value(DeleteOutcome { results: vec![DeleteResult { id: "a".into(), ok: true, bytes: 1, reason: None }], freed_bytes: 5, disk_free: 6 }).unwrap();
        assert!(del.get("freedBytes").is_some() && del.get("diskFree").is_some() && del["results"][0].get("reason").is_none());
    }

    #[test]
    fn distrusts_a_planted_temp_symlink() {
        #[cfg(unix)]
        {
            let t = TempDir::new("planted");
            let home = t.path().join("home");
            fs::create_dir_all(home.join(".claude")).unwrap();
            let tmp = t.path().join("tmp");
            let victim = t.path().join("precious-docs");
            write(&victim.join("thesis.txt"), b"important");
            fs::create_dir_all(&tmp).unwrap();
            std::os::unix::fs::symlink(&victim, tmp.join("claude-501")).unwrap();
            let r = Roots::new(home, tmp, 501);
            let res = scan_with(&r, &probes(NOW));
            assert!(res.items.is_empty(), "nothing may be listed through a symlinked temp folder");
            assert!(res.warnings.iter().any(|w| w.contains("symbolic link")), "{:?}", res.warnings);
            assert!(matches!(check_item_path(&r, Source::Loose, &r.claude_tmp.join("thesis.txt")), PathCheck::Unsafe(_)));
            assert!(victim.join("thesis.txt").exists());
        }
    }

    fn env<'a>(roots: &'a Roots, handles: &'a dyn Fn() -> Result<Vec<Handle>, String>, log: Option<&'a Path>) -> DeleteEnv<'a> {
        DeleteEnv { roots, handles, log, now_ms: NOW, max_walk: MAX_WALK_ENTRIES }
    }

    fn items_of(res: &ScanResult) -> HashMap<String, Item> {
        res.items.iter().map(|i| (i.id.clone(), i.clone())).collect()
    }

    #[test]
    fn delete_removes_item_but_never_follows_symlinks_or_touches_siblings() {
        let t = TempDir::new("delete");
        let r = t.roots();
        let victim = r.jobs_dir.join("job1/tmp/work");
        write(&victim.join("deep/a.txt"), b"aaaa");
        write(&r.jobs_dir.join("job1/tmp/sibling/keep.txt"), b"keep");
        write(&r.jobs_dir.join("job1/state.json"), b"{}");
        let outside = t.path().join("outside");
        write(&outside.join("precious.txt"), b"precious");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, victim.join("deep/link")).unwrap();
        let res = scan_one(&t, &probes(NOW));
        let item = res.items.iter().find(|i| i.path == victim.to_string_lossy()).unwrap().clone();
        let log = t.path().join("data/sweep-log.jsonl");
        let none = || Ok(Vec::new());
        let out = delete_items(&env(&r, &none, Some(&log)), &items_of(&res), &[(item.id.clone(), item.fingerprint.clone())]);
        assert!(out[0].ok, "{:?}", out[0]);
        assert!(out[0].bytes > 0);
        assert!(!victim.exists());
        assert!(outside.join("precious.txt").exists(), "symlink target must survive");
        assert!(r.jobs_dir.join("job1/tmp/sibling/keep.txt").exists());
        assert!(r.jobs_dir.join("job1/state.json").exists());
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("\"result\":\"deleted\"") && logged.contains("job1/tmp/work"), "{logged}");
        // Deleting again reports it gone rather than failing.
        let again = delete_items(&env(&r, &none, Some(&log)), &items_of(&res), &[(item.id.clone(), item.fingerprint.clone())]);
        assert!(again[0].ok && again[0].reason.as_deref() == Some("Already gone."));
    }

    #[test]
    fn delete_skips_changed_in_use_symlinked_and_unknown() {
        let t = TempDir::new("skip");
        let r = t.roots();
        let a = r.jobs_dir.join("j/tmp/a");
        let b = r.jobs_dir.join("j/tmp/b");
        write(&a.join("f"), b"1");
        write(&b.join("f"), b"2");
        let res = scan_one(&t, &probes(NOW));
        let items = items_of(&res);
        let id_of = |p: &Path| res.items.iter().find(|i| i.path == p.to_string_lossy()).unwrap().clone();
        let (ia, ib) = (id_of(&a), id_of(&b));
        let none = || Ok(Vec::new());

        // Page's fingerprint differs from the scan's.
        let out = delete_items(&env(&r, &none, None), &items, &[(ia.id.clone(), "stale".into())]);
        assert!(!out[0].ok && a.exists());

        // Something changed on disk after the scan.
        write(&a.join("new.txt"), b"late write");
        let out = delete_items(&env(&r, &none, None), &items, &[(ia.id.clone(), ia.fingerprint.clone())]);
        assert!(!out[0].ok && out[0].reason.as_deref().unwrap().contains("changed"), "{:?}", out[0]);
        assert!(a.join("new.txt").exists());

        // Opened by a process.
        let open = || Ok(vec![Handle { pid: 9, command: "vim".into(), fd: "3".into(), path: b.join("f").to_string_lossy().to_string() }]);
        let out = delete_items(&env(&r, &open, None), &items, &[(ib.id.clone(), ib.fingerprint.clone())]);
        assert!(!out[0].ok && out[0].reason.as_deref().unwrap().contains("In use") && b.exists(), "{:?}", out[0]);

        // lsof unavailable: fail closed.
        let broken = || Err("lsof broke".to_string());
        let out = delete_items(&env(&r, &broken, None), &items, &[(ib.id.clone(), ib.fingerprint.clone())]);
        assert!(!out[0].ok && b.exists());

        // Unknown id.
        let out = delete_items(&env(&r, &none, None), &items, &[("deadbeef".into(), "x".into())]);
        assert!(!out[0].ok);

        // The item turned into a symlink after the scan.
        #[cfg(unix)]
        {
            let target = t.path().join("target");
            write(&target.join("t.txt"), b"t");
            fs::remove_dir_all(&b).unwrap();
            std::os::unix::fs::symlink(&target, &b).unwrap();
            let out = delete_items(&env(&r, &none, None), &items, &[(ib.id.clone(), ib.fingerprint.clone())]);
            assert!(!out[0].ok && target.join("t.txt").exists(), "{:?}", out[0]);
        }
    }

    #[test]
    fn partial_items_are_marked_and_never_deleted() {
        let t = TempDir::new("partial");
        let r = t.roots();
        let big = r.jobs_dir.join("j/tmp/big");
        for i in 0..10 {
            write(&big.join(format!("f{i}.txt")), b"x");
        }
        let res = scan_with_cap(&r, &probes(NOW), 4);
        let item = res.items.iter().find(|i| i.path.ends_with("tmp/big")).unwrap().clone();
        assert!(item.partial);
        assert!(res.warnings.iter().any(|w| w.contains("too large to measure")), "{:?}", res.warnings);
        let none = || Ok(Vec::new());
        let capped = DeleteEnv { roots: &r, handles: &none, log: None, now_ms: NOW, max_walk: 4 };
        let out = delete_items(&capped, &items_of(&res), &[(item.id.clone(), item.fingerprint.clone())]);
        assert!(!out[0].ok && out[0].reason.as_deref().unwrap().contains("Too large"), "{:?}", out[0]);
        assert!(big.exists() && (0..10).all(|i| big.join(format!("f{i}.txt")).exists()), "a partial item is never touched");
    }

    #[test]
    fn open_files_are_checked_after_the_remeasure_and_per_item() {
        let t = TempDir::new("order");
        let r = t.roots();
        write(&r.jobs_dir.join("j/tmp/a/f"), b"1");
        write(&r.jobs_dir.join("j/tmp/b/f"), b"2");
        let res = scan_one(&t, &probes(NOW));
        let reqs: Vec<(String, String)> = res.items.iter().map(|i| (i.id.clone(), i.fingerprint.clone())).collect();
        let calls = std::cell::Cell::new(0);
        let counting = || {
            calls.set(calls.get() + 1);
            Ok(Vec::new())
        };
        let out = delete_items(&env(&r, &counting, None), &items_of(&res), &reqs);
        assert!(out.iter().all(|o| o.ok));
        assert_eq!(calls.get(), 2, "one fresh open-files check per item");
    }

    #[test]
    fn delete_refuses_paths_outside_the_item_shapes() {
        let t = TempDir::new("shape");
        let r = t.roots();
        write(&r.claude_dir.join("settings.json"), b"{}");
        write(&r.projects_dir.join("-Users-me/memory/MEMORY.md"), b"keep");
        let forged = |path: &Path, source: Source| Item {
            id: "forged".into(),
            source,
            path: path.to_string_lossy().to_string(),
            label: String::new(),
            bytes: 0,
            files: 1,
            last_write: 0,
            partial: false,
            owner: Owner::default(),
            in_use_by: vec![],
            severity: Severity::Low,
            what: String::new(),
            lose: String::new(),
            knock_on: String::new(),
            fingerprint: "fp".into(),
        };
        let none = || Ok(Vec::new());
        for (p, s) in [
            (r.claude_dir.join("settings.json"), Source::Job),
            (r.projects_dir.join("-Users-me/memory"), Source::Transcript),
            (r.jobs_dir.clone(), Source::Job),
            (r.claude_tmp.clone(), Source::Loose),
            (t.path().join("home"), Source::Loose),
        ] {
            let mut items = HashMap::new();
            items.insert("forged".to_string(), forged(&p, s));
            let out = delete_items(&env(&r, &none, None), &items, &[("forged".into(), "fp".into())]);
            assert!(!out[0].ok, "{} must be refused", p.display());
        }
        assert!(r.claude_dir.join("settings.json").exists() && r.projects_dir.join("-Users-me/memory/MEMORY.md").exists());
    }

    /// Read-only look at this machine: scans, prints counts, never deletes.
    /// Run with: cargo test smoke_scan_real_machine -- --ignored --nocapture
    #[test]
    #[ignore]
    fn smoke_scan_real_machine() {
        let Some(roots) = Roots::system() else { return };
        let started = std::time::Instant::now();
        let res = scan_system(&roots);
        println!("scan took {:?}; {} items, {} live sessions, {} jobs", started.elapsed(), res.items.len(), res.live_sessions.len(), res.jobs.len());
        let mut by: std::collections::BTreeMap<(String, String), (u64, u64)> = Default::default();
        for i in &res.items {
            let e = by.entry((i.source.as_str().to_string(), i.severity.as_str().to_string())).or_default();
            e.0 += 1;
            e.1 += i.bytes;
        }
        for ((src, sev), (n, bytes)) in &by {
            println!("{src:<13} {sev:<7} {n:>5} items {:>10}", fmt_bytes(*bytes));
        }
        let mut top: Vec<&Item> = res.items.iter().collect();
        top.sort_by_key(|i| std::cmp::Reverse(i.bytes));
        println!("--- top 10 by size");
        for i in top.iter().take(10) {
            println!("{:>10}  {:<12} {:<7} {}", fmt_bytes(i.bytes), i.source.as_str(), i.severity.as_str(), i.path);
        }
        println!("--- one sample explanation per source and severity");
        let mut shown: HashSet<(Source, Severity)> = HashSet::new();
        for i in &top {
            if shown.insert((i.source, i.severity)) {
                println!("[{} / {}] {}\n  what: {}\n  lose: {}\n  knock-on: {}", i.source.as_str(), i.severity.as_str(), i.label, i.what, i.lose, i.knock_on);
            }
        }
        for w in &res.warnings {
            println!("warning: {w}");
        }
    }
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
mod tests;
