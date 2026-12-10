//! Unit tests for the Page Sweep core (`sweep.rs`), included there as `sweep::tests`.
//!
//! Every test works in folders it makes itself under the system temp folder (`TempDir`), with roots
//! injected through `TempDir::roots()`, explicit `Probes` (no `ps`, `lsof` or `sysctl`) and injected
//! open-file closures. Nothing here reads or writes the real `~/.claude`, and nothing calls `Roots::system()`.

use super::test_support::*;
use super::*;
use std::collections::BTreeSet;

/// 2026-12-10 10:53:20 UTC, fixed so ages are deterministic.
const NOW: i64 = 1_796_900_000_000;
const UUID_D: &str = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
/// The `ps -o lstart=` stamp a live session record must match.
const PROC_START: &str = "Thu Dec 10 06:23:32 2026";

fn probes(now: i64) -> Probes {
    Probes { now_ms: now, utc_offset_s: 0, proc_starts: HashMap::new(), handles: Vec::new(), handles_ok: true }
}

fn no_handles() -> Result<Vec<Handle>, String> {
    Ok(Vec::new())
}

fn env<'a>(roots: &'a Roots, handles: &'a dyn Fn() -> Result<Vec<Handle>, String>, log: Option<&'a Path>) -> DeleteEnv<'a> {
    DeleteEnv { roots, handles, log, now_ms: NOW, max_walk: MAX_WALK_ENTRIES }
}

fn item_at<'a>(res: &'a ScanResult, path: &Path) -> &'a Item {
    let want = path.to_string_lossy();
    res.items.iter().find(|i| i.path == want).unwrap_or_else(|| {
        panic!("no item at {}; items are {:?}", path.display(), res.items.iter().map(|i| i.path.as_str()).collect::<Vec<_>>())
    })
}

fn items_by_id(res: &ScanResult) -> HashMap<String, Item> {
    res.items.iter().map(|i| (i.id.clone(), i.clone())).collect()
}

/// (id, fingerprint) as the page would send it for this item.
fn request_for(res: &ScanResult, path: &Path) -> (String, String) {
    let i = item_at(res, path);
    (i.id.clone(), i.fingerprint.clone())
}

/// Sets the modification time of everything under `p`, children first, so each folder's own time is set last
/// (writing a child changes its parent's time).
fn age_tree(p: &Path, ms: i64) {
    if p.is_dir() {
        for e in fs::read_dir(p).unwrap() {
            age_tree(&e.unwrap().path(), ms);
        }
    }
    set_mtime(p, ms);
}

/// An item as the page could only send it: the id comes from the path, the rest is filler.
fn forged(path: &Path, source: Source, fingerprint: &str) -> Item {
    let p = path.to_string_lossy().to_string();
    Item {
        id: item_id(&p),
        source,
        path: p,
        label: String::new(),
        bytes: 0,
        files: 0,
        last_write: 0,
        partial: false,
        owner: Owner::default(),
        in_use_by: vec![],
        severity: Severity::Low,
        what: String::new(),
        lose: String::new(),
        knock_on: String::new(),
        fingerprint: fingerprint.into(),
    }
}

#[cfg(unix)]
fn link(target: &Path, at: PathBuf) {
    if let Some(d) = at.parent() {
        fs::create_dir_all(d).unwrap();
    }
    std::os::unix::fs::symlink(target, at).unwrap();
}

/* ------------------------------------------------------------------------------------------ */
/*  Discovery                                                                                  */
/* ------------------------------------------------------------------------------------------ */

#[cfg(unix)]
#[test]
fn each_source_is_found_at_its_depth_and_nothing_else_is() {
    let t = TempDir::new("discover");
    let r = t.roots();
    let outside = t.path().join("outside");
    write(&outside.join("big.bin"), &[7u8; 4096]);
    let slug = "-Users-me-proj";

    // Job scratch: only the direct children of <job>/tmp are items.
    write(&r.jobs_dir.join("job1/state.json"), br#"{"sessionId":"nobody","name":"job one","state":"running"}"#);
    write(&r.jobs_dir.join("job1/timeline.jsonl"), b"{}\n");
    write(&r.jobs_dir.join("job1/tmp/work/a.txt"), b"a");
    write(&r.jobs_dir.join("job1/tmp/work/deep/nested/x.txt"), b"x");
    write(&r.jobs_dir.join("job1/tmp/loose.txt"), b"l");
    write(&r.jobs_dir.join("job1/tmp/settings.local.json"), b"{}");
    write(&r.jobs_dir.join("job1/tmp/memory/MEMORY.md"), b"m");
    write(&r.jobs_dir.join("job1/other/x.txt"), b"o");
    write(&r.jobs_dir.join("job2/tmp/c/f.txt"), b"f"); // no state.json: still an item, with an unknown owner
    link(&outside, r.jobs_dir.join("job1/tmp/linkdir"));

    // Temp folder: loose files, scratchpads and session folders.
    write(&r.claude_tmp.join("loose.diff"), b"d");
    write(&r.claude_tmp.join("cov.out"), b"c");
    write(&r.claude_tmp.join("state.json"), b"{}");
    write(&r.claude_tmp.join("bash-edit-diff/x"), b"x");
    write(&r.claude_tmp.join("s/pad1/notes.md"), b"n");
    write(&r.claude_tmp.join("s/stray.txt"), b"n");
    link(&outside, r.claude_tmp.join("s/linkpad"));
    link(&outside, r.claude_tmp.join("linked.out"));
    write(&r.claude_tmp.join(slug).join(UUID_A).join("tasks/t1.output"), b"o");
    write(&r.claude_tmp.join(slug).join(UUID_A).join("scratchpad/s.txt"), b"s");
    write(&r.claude_tmp.join(slug).join(UUID_B).join("nested/deeper/x"), b"x");
    write(&r.claude_tmp.join(slug).join("not-a-uuid/x"), b"x");
    write(&r.claude_tmp.join(slug).join(format!("{UUID_C}.txt")), b"x");
    // Another user's temp folder and a file beside the temp folder: outside the roots.
    write(&r.tmp_root.join("claude-502/loose.diff"), b"x");
    write(&r.tmp_root.join("other.txt"), b"x");

    // Transcripts: a pair, a lone .jsonl, and an orphan folder.
    write(&r.projects_dir.join("-Users-me").join(format!("{UUID_B}.jsonl")), b"{}\n");
    write(&r.projects_dir.join("-Users-me").join(UUID_B).join("tool-results/x.txt"), b"x");
    write(&r.projects_dir.join("-Users-me").join(format!("{UUID_C}.jsonl")), b"{}\n");
    write(&r.projects_dir.join("-Users-me").join(UUID_D).join("sub/x"), b"x");
    write(&r.projects_dir.join("-Users-me/memory/MEMORY.md"), b"keep");
    write(&r.projects_dir.join("-Users-me/settings.json"), b"{}");
    write(&r.projects_dir.join("-Users-me/notes.txt"), b"n");
    write(&r.projects_dir.join("-Users-me/not-a-uuid.jsonl"), b"n");

    // Edit history: folders named by session id only.
    write(&r.file_history_dir.join(UUID_B).join("abc@v2"), b"x");
    write(&r.file_history_dir.join(".DS_Store"), b"x");
    write(&r.file_history_dir.join("loose-file"), b"x");

    // Never-items and look-alikes.
    write(&r.sessions_dir.join("100.json"), br#"{"pid":100,"sessionId":"x"}"#);
    write(&r.sessions_dir.join("100.abcdef.key"), b"x");
    write(&r.claude_dir.join("settings.json"), b"{}");
    write(&r.claude_dir.join("CLAUDE.md"), b"x");
    write(&r.claude_dir.join("skills/s/SKILL.md"), b"x");
    write(&r.claude_dir.join("plugins/p/x"), b"x");
    write(&r.claude_dir.join("agents/a.md"), b"x");
    write(&r.claude_dir.join("hooks/h.sh"), b"x");
    write(&outside.join("jobs/job9/tmp/x/y"), b"x");

    let res = scan_with(&r, &probes(NOW));
    let got: BTreeSet<(String, String)> = res.items.iter().map(|i| (i.source.as_str().to_string(), i.path.clone())).collect();
    let s = |p: PathBuf| p.to_string_lossy().to_string();
    let want: BTreeSet<(String, String)> = [
        ("job", r.jobs_dir.join("job1/tmp/work")),
        ("job", r.jobs_dir.join("job1/tmp/loose.txt")),
        ("job", r.jobs_dir.join("job2/tmp/c")),
        ("scratchpad", r.claude_tmp.join("s/pad1")),
        ("loose", r.claude_tmp.join("loose.diff")),
        ("loose", r.claude_tmp.join("cov.out")),
        ("session-temp", r.claude_tmp.join(slug).join(UUID_A)),
        ("session-temp", r.claude_tmp.join(slug).join(UUID_B)),
        ("transcript", r.projects_dir.join("-Users-me").join(format!("{UUID_B}.jsonl"))),
        ("transcript", r.projects_dir.join("-Users-me").join(format!("{UUID_C}.jsonl"))),
        ("transcript", r.projects_dir.join("-Users-me").join(UUID_D)),
        ("file-history", r.file_history_dir.join(UUID_B)),
    ]
    .into_iter()
    .map(|(k, p)| (k.to_string(), s(p)))
    .collect();
    assert_eq!(got, want, "items found");

    let pair = item_at(&res, &r.projects_dir.join("-Users-me").join(format!("{UUID_B}.jsonl")));
    assert_eq!(pair.files, 2, "the .jsonl plus the file in its folder");
    assert!(pair.path.ends_with(".jsonl"));

    // The symlink target was never walked into or changed.
    assert_eq!(fs::read(outside.join("big.bin")).unwrap().len(), 4096);
    assert!(outside.join("jobs/job9/tmp/x/y").exists());
}

#[test]
fn a_job_item_is_its_direct_child_and_nothing_deeper_or_protected() {
    let t = TempDir::new("jobdepth");
    let r = t.roots();
    write(&r.jobs_dir.join("job1/tmp/work/deep/x.txt"), b"x");
    write(&r.jobs_dir.join("job1/tmp/memory/x.txt"), b"x");
    write(&r.jobs_dir.join("job1/tmp/hooks/x.txt"), b"x");
    assert_eq!(classify_path(&r, &r.jobs_dir.join("job1/tmp/work")), Some(Source::Job));
    assert_eq!(classify_path(&r, &r.jobs_dir.join("job1/tmp/work/deep")), None);
    assert_eq!(classify_path(&r, &r.jobs_dir.join("job1/tmp/memory")), None);
    assert_eq!(classify_path(&r, &r.jobs_dir.join("job1/tmp/hooks")), None);
    let res = scan_with(&r, &probes(NOW));
    let paths: Vec<&str> = res.items.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(paths, vec![r.jobs_dir.join("job1/tmp/work").to_string_lossy().as_ref()]);
}

/* ------------------------------------------------------------------------------------------ */
/*  Last write and size                                                                        */
/* ------------------------------------------------------------------------------------------ */

#[test]
fn last_write_is_the_newest_nested_file_not_the_folder_time() {
    let t = TempDir::new("lastwrite");
    let r = t.roots();
    let work = r.jobs_dir.join("job1/tmp/work");
    write(&work.join("top.txt"), b"t");
    write(&work.join("a/old.txt"), b"o");
    write(&work.join("a/b/new.txt"), b"n");
    // Every write is done; now set the times, files first and folders last.
    set_mtime(&work.join("top.txt"), NOW - 9 * DAY_MS);
    set_mtime(&work.join("a/old.txt"), NOW - 8 * DAY_MS);
    set_mtime(&work.join("a/b/new.txt"), NOW - 2 * DAY_MS);
    set_mtime(&work.join("a/b"), NOW - 8 * DAY_MS);
    set_mtime(&work.join("a"), NOW - 8 * DAY_MS);
    set_mtime(&work, NOW - 9 * DAY_MS);

    let st = walk_stats(&work, MAX_WALK_ENTRIES).unwrap();
    assert_eq!(st.newest_ms, NOW - 2 * DAY_MS, "the nested file, not the folder");

    let res = scan_with(&r, &probes(NOW));
    let item = item_at(&res, &work);
    assert_eq!(item.last_write, NOW - 2 * DAY_MS);
    assert_ne!(item.last_write, NOW - 9 * DAY_MS, "the folder's own time is not the last use");
    // Unknown owner, written 2 days ago: Medium.
    assert_eq!(item.severity, Severity::Medium);
}

#[test]
fn size_is_disk_blocks_not_the_logical_length() {
    let t = TempDir::new("blocks");
    let r = t.roots();
    let item = r.jobs_dir.join("job1/tmp/sparse");
    fs::create_dir_all(&item).unwrap();
    let f = fs::File::create(item.join("hole.bin")).unwrap();
    f.set_len(50_000_000).unwrap(); // 50 MB of holes, almost no blocks
    drop(f);
    write(&item.join("one.txt"), b"x");

    let s = walk_stats(&item, MAX_WALK_ENTRIES).unwrap();
    assert_eq!(s.files, 2);
    assert!(s.bytes < 1_000_000, "sparse file counted as its length: {} bytes", s.bytes);
    assert!(s.bytes >= 512, "a 1-byte file takes at least one block: {}", s.bytes);
    assert_eq!(s.bytes % 512, 0, "sizes are whole 512-byte blocks");
}

#[test]
fn a_hard_link_is_counted_once() {
    let t = TempDir::new("hardlink");
    let r = t.roots();
    let item = r.jobs_dir.join("job1/tmp/linked");
    write(&item.join("big.bin"), &[1u8; 1_000_000]);
    let before = walk_stats(&item, MAX_WALK_ENTRIES).unwrap();
    fs::hard_link(item.join("big.bin"), item.join("alias.bin")).unwrap();
    let after = walk_stats(&item, MAX_WALK_ENTRIES).unwrap();
    assert_eq!(after.bytes, before.bytes, "the same blocks are not added twice");
    assert_eq!(after.files, before.files + 1, "but both names are still files");
}

#[cfg(unix)]
#[test]
fn symlinks_are_never_followed_for_size_and_deleting_removes_only_the_link() {
    let t = TempDir::new("symsize");
    let r = t.roots();
    let outside = t.path().join("outside-big");
    write(&outside.join("big.bin"), &vec![3u8; 2_000_000]);
    let item = r.jobs_dir.join("job1/tmp/work");
    write(&item.join("small.txt"), b"s");
    link(&outside, item.join("link-to-big"));

    let s = walk_stats(&item, MAX_WALK_ENTRIES).unwrap();
    assert!(s.bytes < 1_000_000, "the 2 MB target was counted: {} bytes", s.bytes);
    assert!(!s.partial);

    let res = scan_with(&r, &probes(NOW));
    assert!(item_at(&res, &item).bytes < 1_000_000);

    let busy = no_handles;
    let out = delete_items(&env(&r, &busy, None), &items_by_id(&res), &[request_for(&res, &item)]);
    assert!(out[0].ok, "{:?}", out[0]);
    assert!(fs::symlink_metadata(&item).is_err(), "the item itself is gone");
    let target = outside.join("big.bin");
    assert_eq!(fs::metadata(&target).map(|m| m.len()).ok(), Some(2_000_000), "the link target survives, unchanged");
}

#[cfg(unix)]
#[test]
fn an_item_that_is_itself_a_symlink_is_not_listed_and_not_deleted() {
    let t = TempDir::new("symitem");
    let r = t.roots();
    let outside = t.path().join("precious");
    write(&outside.join("thesis.txt"), b"important");
    let linked = r.jobs_dir.join("job1/tmp/linked");
    link(&outside, linked.clone());
    write(&r.jobs_dir.join("job1/tmp/real/x"), b"x");

    let res = scan_with(&r, &probes(NOW));
    assert!(!res.items.iter().any(|i| i.path.ends_with("linked")), "a symlinked item must not be listed");

    let fake = forged(&linked, Source::Job, "fp");
    let mut items = HashMap::new();
    items.insert(fake.id.clone(), fake.clone());
    let busy = no_handles;
    let out = delete_items(&env(&r, &busy, None), &items, &[(fake.id.clone(), "fp".into())]);
    assert!(!out[0].ok, "{:?}", out[0]);
    assert!(fs::symlink_metadata(&linked).is_ok(), "the link is left alone");
    assert!(outside.join("thesis.txt").exists(), "the target survives");
}

/* ------------------------------------------------------------------------------------------ */
/*  Severity                                                                                   */
/* ------------------------------------------------------------------------------------------ */

#[test]
fn severity_table_at_its_edges() {
    let n = NOW;
    let live = Owner { kind: OwnerKind::Session, live: true, ..Default::default() };
    let dead = Owner { kind: OwnerKind::Session, live: false, ..Default::default() };
    let dead_job = Owner { kind: OwnerKind::Job, live: false, ..Default::default() };
    let unknown = Owner::default();
    let sev = |src: Source, in_use: bool, o: &Owner, age: i64| severity_for(src, in_use, o, n - age, n);

    // In use beats everything, the transcript rule included.
    assert_eq!(sev(Source::Job, true, &unknown, 9 * DAY_MS), Severity::InUse);
    assert_eq!(sev(Source::Transcript, true, &dead, 90 * DAY_MS), Severity::InUse);
    // Transcripts are High whatever the owner and age.
    for o in [&live, &dead, &unknown] {
        assert_eq!(sev(Source::Transcript, false, o, 90 * DAY_MS), Severity::High);
    }
    // Written in the last hour: High, whoever owns it.
    assert_eq!(sev(Source::Job, false, &unknown, 10 * 60_000), Severity::High);
    assert_eq!(sev(Source::Job, false, &dead, 59 * 60_000), Severity::High);
    assert_eq!(sev(Source::Job, false, &live, 0), Severity::High);
    // Live owner: High inside 24 hours, Medium from 24 hours on.
    assert_eq!(sev(Source::SessionTemp, false, &live, 5 * HOUR_MS), Severity::High);
    assert_eq!(sev(Source::SessionTemp, false, &live, DAY_MS - 1), Severity::High);
    assert_eq!(sev(Source::SessionTemp, false, &live, DAY_MS), Severity::Medium);
    assert_eq!(sev(Source::SessionTemp, false, &live, 30 * HOUR_MS), Severity::Medium);
    assert_eq!(sev(Source::SessionTemp, false, &live, 9 * DAY_MS), Severity::Medium);
    // Dead owner: Low once the last hour has passed.
    assert_eq!(sev(Source::Job, false, &dead, HOUR_MS), Severity::Low);
    assert_eq!(sev(Source::Job, false, &dead_job, 5 * HOUR_MS), Severity::Low);
    assert_eq!(sev(Source::Job, false, &dead, 2 * DAY_MS), Severity::Low);
    // Unknown owner: Medium inside 3 days, Low from 3 days on.
    assert_eq!(sev(Source::Loose, false, &unknown, 2 * DAY_MS), Severity::Medium);
    assert_eq!(sev(Source::Loose, false, &unknown, 3 * DAY_MS - 1), Severity::Medium);
    assert_eq!(sev(Source::Loose, false, &unknown, 3 * DAY_MS), Severity::Low);
    assert_eq!(sev(Source::Loose, false, &unknown, 4 * DAY_MS), Severity::Low);
    // A write time in the future (clock skew) counts as just written: High.
    assert_eq!(sev(Source::Job, false, &unknown, -HOUR_MS), Severity::High);
}

#[test]
fn severity_in_a_scan_follows_owner_liveness_and_age() {
    let t = TempDir::new("sevscan");
    let r = t.roots();
    // A live session (pid 100, matching start time) that owns job1.
    write(
        &r.sessions_dir.join("100.json"),
        format!(r#"{{"pid":100,"sessionId":"{UUID_A}","name":"live one","status":"idle","procStart":"{PROC_START}","updatedAt":{},"cwd":"/x"}}"#, NOW - 5 * HOUR_MS)
            .as_bytes(),
    );
    write(&r.jobs_dir.join("job1/state.json"), format!(r#"{{"sessionId":"{UUID_A}","name":"live job","state":"running"}}"#).as_bytes());
    // job2 is a job whose session is gone.
    write(&r.jobs_dir.join("job2/state.json"), format!(r#"{{"sessionId":"{UUID_B}","name":"dead job","state":"done"}}"#).as_bytes());
    // job3 has no state file, so its owner is unknown.
    let work = r.jobs_dir.join("job1/tmp/work");
    let quiet = r.jobs_dir.join("job1/tmp/quiet");
    let fresh = r.jobs_dir.join("job2/tmp/fresh");
    let stale = r.jobs_dir.join("job2/tmp/stale");
    let unk2d = r.jobs_dir.join("job3/tmp/unk2d");
    let unk4d = r.jobs_dir.join("job3/tmp/unk4d");
    let busy = r.jobs_dir.join("job3/tmp/busy");
    let transcript = r.projects_dir.join("-Users-me").join(format!("{UUID_D}.jsonl"));
    let history = r.file_history_dir.join(UUID_D);
    for p in [&work, &quiet, &fresh, &stale, &unk2d, &unk4d, &busy] {
        write(&p.join("f.txt"), b"x");
    }
    write(&transcript, b"{}\n");
    write(&history.join("v1@v2"), b"x");

    age_tree(&work, NOW - 5 * HOUR_MS); // live owner, written 5 h ago: High
    age_tree(&quiet, NOW - 30 * HOUR_MS); // live owner, quiet for 30 h: Medium
    age_tree(&fresh, NOW - 10 * 60_000); // dead owner, last hour: High
    age_tree(&stale, NOW - 5 * HOUR_MS); // dead owner: Low
    age_tree(&unk2d, NOW - 2 * DAY_MS); // unknown owner, inside 3 days: Medium
    age_tree(&unk4d, NOW - 4 * DAY_MS); // unknown owner, older than 3 days: Low
    age_tree(&busy, NOW - 9 * DAY_MS); // in use: In use, whatever its age
    age_tree(&transcript, NOW - 90 * DAY_MS); // transcript: High
    age_tree(&history, NOW - 2 * DAY_MS); // edit history of a session with a transcript but no live process: Low

    let mut p = probes(NOW);
    p.proc_starts.insert(100, PROC_START.into());
    p.handles.push(Handle { pid: 55, command: "vim".into(), fd: "3".into(), path: busy.join("f.txt").to_string_lossy().to_string() });
    let res = scan_with(&r, &p);

    let sev = |path: &Path| item_at(&res, path).severity;
    assert_eq!(sev(&work), Severity::High, "live owner, 5 h");
    assert_eq!(sev(&quiet), Severity::Medium, "live owner, 30 h");
    assert_eq!(sev(&fresh), Severity::High, "dead owner, 10 min");
    assert_eq!(sev(&stale), Severity::Low, "dead owner, 5 h");
    assert_eq!(sev(&unk2d), Severity::Medium, "unknown owner, 2 days");
    assert_eq!(sev(&unk4d), Severity::Low, "unknown owner, 4 days");
    assert_eq!(sev(&busy), Severity::InUse, "open file");
    assert_eq!(sev(&transcript), Severity::High, "transcript");
    assert_eq!(sev(&history), Severity::Low, "edit history of a session that is not running");

    assert!(item_at(&res, &work).owner.live);
    assert!(!item_at(&res, &stale).owner.live);
    assert_eq!(item_at(&res, &unk2d).owner.kind, OwnerKind::Unknown);
    assert_eq!(item_at(&res, &busy).in_use_by, vec![InUse { pid: 55, command: "vim".into() }]);
}

/* ------------------------------------------------------------------------------------------ */
/*  Deleting                                                                                   */
/* ------------------------------------------------------------------------------------------ */

#[test]
fn delete_removes_exactly_the_requested_item_and_logs_every_attempt() {
    let t = TempDir::new("log");
    let r = t.roots();
    let a = r.jobs_dir.join("job1/tmp/a");
    let b = r.jobs_dir.join("job1/tmp/b");
    write(&a.join("f"), b"aaaa");
    write(&b.join("f"), b"bbbb");
    let res = scan_with(&r, &probes(NOW));
    let items = items_by_id(&res);
    let (ia, ib) = (item_at(&res, &a).clone(), item_at(&res, &b).clone());
    let log = t.path().join("data/sweep-log.jsonl");

    // b comes with a stale fingerprint (skipped), a with the right one (deleted).
    let out = delete_items(
        &env(&r, &no_handles, Some(&log)),
        &items,
        &[(ib.id.clone(), "stale".into()), (ia.id.clone(), ia.fingerprint.clone())],
    );
    assert!(!out[0].ok && out[0].reason.is_some(), "{:?}", out[0]);
    assert!(out[1].ok && out[1].bytes > 0, "{:?}", out[1]);
    assert!(!a.exists(), "the requested item is gone");
    assert!(b.join("f").exists(), "its neighbour is untouched");
    assert!(r.jobs_dir.join("job1/tmp").exists());

    let lines: Vec<serde_json::Value> = fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0]["path"].as_str(), Some(ib.path.as_str()));
    assert_eq!(lines[0]["result"].as_str(), Some("skipped"));
    assert!(lines[0]["reason"].as_str().unwrap().contains("changed"));
    assert_eq!(lines[0]["bytes"].as_u64(), Some(0));
    assert_eq!(lines[0]["time"].as_i64(), Some(NOW));
    assert_eq!(lines[1]["path"].as_str(), Some(ia.path.as_str()));
    assert_eq!(lines[1]["result"].as_str(), Some("deleted"));
    assert_eq!(lines[1]["bytes"].as_u64(), Some(out[1].bytes));
    assert_eq!(lines[1]["source"].as_str(), Some("job"));
    assert_eq!(lines[1]["severity"].as_str(), Some(ia.severity.as_str()));
    assert_eq!(lines[1]["time"].as_i64(), Some(NOW));

    // Asking again reports it gone, and the log is appended to, not replaced.
    let again = delete_items(&env(&r, &no_handles, Some(&log)), &items, &[(ia.id.clone(), ia.fingerprint.clone())]);
    assert!(again[0].ok && again[0].reason.as_deref() == Some("Already gone."));
    let lines: Vec<serde_json::Value> = fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[2]["result"].as_str(), Some("already-gone"));
}

#[test]
fn delete_refuses_everything_when_the_audit_log_cannot_be_opened() {
    let t = TempDir::new("nolog");
    let r = t.roots();
    let a = r.jobs_dir.join("job1/tmp/a");
    write(&a.join("f"), b"aaaa");
    let res = scan_with(&r, &probes(NOW));
    // A plain file where the log's folder should be.
    let blocker = t.path().join("blocker");
    write(&blocker, b"file");
    let log = blocker.join("sweep-log.jsonl");
    let out = delete_items(&env(&r, &no_handles, Some(&log)), &items_by_id(&res), &[request_for(&res, &a)]);
    assert!(!out[0].ok);
    assert!(out[0].reason.as_deref().unwrap().contains("nothing was deleted"), "{:?}", out[0]);
    assert!(a.join("f").exists());
}

#[test]
fn delete_skips_when_the_fingerprint_changed_in_place() {
    let t = TempDir::new("inplace");
    let r = t.roots();
    let work = r.jobs_dir.join("job1/tmp/work");
    write(&work.join("f"), b"1");
    age_tree(&work, NOW - 3 * DAY_MS);
    let res = scan_with(&r, &probes(NOW));
    // Same name, new content, newer time: the same item, but not the same state.
    write(&work.join("f"), b"22222");
    set_mtime(&work.join("f"), NOW - 2 * DAY_MS);
    let out = delete_items(&env(&r, &no_handles, None), &items_by_id(&res), &[request_for(&res, &work)]);
    assert!(!out[0].ok, "{:?}", out[0]);
    assert!(out[0].reason.as_deref().unwrap().contains("changed"), "{:?}", out[0]);
    assert!(work.join("f").exists());
}

#[test]
fn an_open_file_blocks_only_the_item_that_contains_it() {
    let t = TempDir::new("inuse");
    let r = t.roots();
    let work = r.jobs_dir.join("job1/tmp/work");
    let work2 = r.jobs_dir.join("job1/tmp/work2");
    write(&work.join("f"), b"1");
    write(&work2.join("f"), b"2");
    let res = scan_with(&r, &probes(NOW));
    // vim has work2/f open. "work2" is not inside "work" (whole path components only).
    let open = move || -> Result<Vec<Handle>, String> {
        Ok(vec![Handle { pid: 9, command: "vim".into(), fd: "3".into(), path: work2.join("f").to_string_lossy().to_string() }])
    };
    let out = delete_items(
        &env(&r, &open, None),
        &items_by_id(&res),
        &[request_for(&res, &work), request_for(&res, &r.jobs_dir.join("job1/tmp/work2"))],
    );
    assert!(out[0].ok, "work is not in use: {:?}", out[0]);
    assert!(!out[1].ok && out[1].reason.as_deref().unwrap().contains("In use right now: vim (pid 9)"), "{:?}", out[1]);
    assert!(r.jobs_dir.join("job1/tmp/work2/f").exists());
}

#[test]
fn an_unreadable_open_files_check_blocks_the_delete() {
    let t = TempDir::new("lsoffail");
    let r = t.roots();
    let work = r.jobs_dir.join("job1/tmp/work");
    write(&work.join("f"), b"1");
    let res = scan_with(&r, &probes(NOW));
    let broken = || -> Result<Vec<Handle>, String> { Err("lsof broke".into()) };
    let out = delete_items(&env(&r, &broken, None), &items_by_id(&res), &[request_for(&res, &work)]);
    assert!(!out[0].ok && out[0].reason.as_deref().unwrap().contains("Open files could not be checked"), "{:?}", out[0]);
    assert!(work.join("f").exists());
}

#[cfg(unix)]
#[test]
fn delete_skips_when_the_top_folder_became_a_symlink_after_the_scan() {
    let t = TempDir::new("rootlink");
    let r = t.roots();
    let work = r.jobs_dir.join("job1/tmp/work");
    write(&work.join("f"), b"1");
    let res = scan_with(&r, &probes(NOW));
    // Move the jobs folder aside and leave a symlink in its place, pointing at the moved copy.
    let moved = t.path().join("jobs-moved");
    fs::rename(&r.jobs_dir, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &r.jobs_dir).unwrap();
    let out = delete_items(&env(&r, &no_handles, None), &items_by_id(&res), &[request_for(&res, &work)]);
    assert!(!out[0].ok, "{:?}", out[0]);
    assert!(out[0].reason.as_deref().unwrap().contains("symbolic link"), "{:?}", out[0]);
    assert!(moved.join("job1/tmp/work/f").exists(), "nothing behind the link was deleted");
}

#[test]
fn deleting_a_transcript_removes_its_pair_and_nothing_else() {
    let t = TempDir::new("transcript");
    let r = t.roots();
    let dir = r.projects_dir.join("-Users-me");
    let jsonl = dir.join(format!("{UUID_B}.jsonl"));
    let folder = dir.join(UUID_B);
    let sibling = dir.join(format!("{UUID_C}.jsonl"));
    let memory = dir.join("memory/MEMORY.md");
    write(&jsonl, b"{}\n");
    write(&folder.join("tool-results/x.txt"), b"x");
    write(&sibling, b"{}\n");
    write(&memory, b"keep");
    let res = scan_with(&r, &probes(NOW));
    let out = delete_items(&env(&r, &no_handles, None), &items_by_id(&res), &[request_for(&res, &jsonl)]);
    assert!(out[0].ok, "{:?}", out[0]);
    assert!(!jsonl.exists() && !folder.exists(), "both halves of the pair are gone");
    assert!(sibling.exists(), "another transcript is kept");
    assert!(memory.exists(), "memory is never touched");
}

#[test]
fn delete_refuses_a_request_for_an_id_the_scan_did_not_return() {
    let t = TempDir::new("unknownid");
    let r = t.roots();
    write(&r.jobs_dir.join("job1/tmp/work/f"), b"1");
    let res = scan_with(&r, &probes(NOW));
    let out = delete_items(&env(&r, &no_handles, None), &items_by_id(&res), &[("deadbeef".into(), "x".into())]);
    assert!(!out[0].ok);
    assert!(out[0].reason.as_deref().unwrap().contains("Scan again"));
}

/* ------------------------------------------------------------------------------------------ */
/*  Identifier gate                                                                            */
/* ------------------------------------------------------------------------------------------ */

#[test]
fn the_identifier_gate_admits_only_page_sweep() {
    assert_eq!(SWEEP_ID, "io.github.roysinclair.pagesweep");
    assert!(identifier_ok(SWEEP_ID));
    for other in [
        "io.github.roysinclair.pageaura",
        "io.github.roysinclair.pageorbit",
        "",
        "IO.GITHUB.ROYSINCLAIR.PAGESWEEP",
        "io.github.roysinclair.pagesweep ",
        "io.github.roysinclair.pagesweep.dev",
    ] {
        assert!(!identifier_ok(other), "{other:?} must be refused");
    }
    // The Sweep build config carries the gate's identifier, and the other apps' configs do not.
    let sweep: serde_json::Value = serde_json::from_str(include_str!("../tauri.sweep.conf.json")).unwrap();
    assert_eq!(sweep["identifier"].as_str(), Some(SWEEP_ID));
    for conf in [include_str!("../tauri.conf.json"), include_str!("../tauri.orbit.conf.json")] {
        let v: serde_json::Value = serde_json::from_str(conf).unwrap();
        assert_ne!(v["identifier"].as_str(), Some(SWEEP_ID));
    }
}

#[test]
fn the_command_guard_lets_a_sweep_app_through() {
    let mut ctx = tauri::test::mock_context(tauri::test::noop_assets());
    ctx.config_mut().identifier = SWEEP_ID.to_string();
    let app = tauri::test::mock_builder().build(ctx).unwrap();
    assert!(guard(app.handle()).is_ok());
}

/* ------------------------------------------------------------------------------------------ */
/*  Review fixes: git repositories, scratchpad owners, knock-on grammar                        */
/* ------------------------------------------------------------------------------------------ */

/// A live session (pid 100) whose transcript names `claude-501/s/linked`.
fn live_session_naming(r: &Roots, transcript_text: &str) -> Probes {
    write(
        &r.sessions_dir.join("100.json"),
        format!(r#"{{"pid":100,"sessionId":"{UUID_A}","name":"live one","status":"idle","procStart":"{PROC_START}","updatedAt":{},"cwd":"/x"}}"#, NOW - 5 * HOUR_MS)
            .as_bytes(),
    );
    write(&r.projects_dir.join("-Users-me").join(format!("{UUID_A}.jsonl")), transcript_text.as_bytes());
    let mut p = probes(NOW);
    p.proc_starts.insert(100, PROC_START.into());
    p
}

#[test]
fn git_repositories_inside_an_item_are_counted_named_and_raise_it_to_medium() {
    let t = TempDir::new("gitrepos");
    let r = t.roots();
    // A job whose session is gone: its old scratch would be Low, but one child holds a clone.
    write(&r.jobs_dir.join("job2/state.json"), format!(r#"{{"sessionId":"{UUID_B}","name":"dead job","state":"done"}}"#).as_bytes());
    let plain = r.jobs_dir.join("job2/tmp/plain");
    let clone = r.jobs_dir.join("job2/tmp/clone");
    let wt = r.jobs_dir.join("job2/tmp/worktree");
    write(&plain.join("f.txt"), b"x");
    write(&clone.join("repo/.git/HEAD"), b"ref: refs/heads/main\n");
    write(&clone.join("repo/src.rs"), b"fn main() {}");
    write(&wt.join(".git"), b"gitdir: /elsewhere\n"); // a worktree's .git is a file
    // A scratchpad with two clones, and one without; no session is running.
    let pad_git = r.claude_tmp.join("s/padgit");
    let pad_plain = r.claude_tmp.join("s/padplain");
    write(&pad_git.join("scratchpad/export/.git/HEAD"), b"x");
    write(&pad_git.join("scratchpad/review/.git/HEAD"), b"x");
    write(&pad_plain.join("notes.md"), b"n");
    for p in [&plain, &clone, &wt, &pad_git, &pad_plain] {
        age_tree(p, NOW - 10 * DAY_MS);
    }

    assert_eq!(walk_stats(&clone, MAX_WALK_ENTRIES).unwrap().git_repos, 1);
    assert_eq!(walk_stats(&wt, MAX_WALK_ENTRIES).unwrap().git_repos, 1, "a .git file counts too");
    assert_eq!(walk_stats(&pad_git, MAX_WALK_ENTRIES).unwrap().git_repos, 2);
    assert_eq!(walk_stats(&plain, MAX_WALK_ENTRIES).unwrap().git_repos, 0);

    let res = scan_with(&r, &probes(NOW));
    let plain_i = item_at(&res, &plain);
    assert_eq!(plain_i.severity, Severity::Low);
    assert!(plain_i.lose.contains("commits are in the repo"), "{}", plain_i.lose);
    for (p, n) in [(&clone, "1 git repository"), (&wt, "1 git repository"), (&pad_git, "2 git repositories")] {
        let i = item_at(&res, p);
        assert_eq!(i.severity, Severity::Medium, "{} holds a repository, so it is at least Medium", p.display());
        assert!(i.lose.contains(n) && i.lose.contains("not pushed would be lost"), "{}", i.lose);
        assert!(!i.lose.contains("commits are not stored") && !i.lose.contains("commits are in the repo"), "{}", i.lose);
    }
    let pp = item_at(&res, &pad_plain);
    assert_eq!(pp.severity, Severity::Low, "no session is running and nothing inside is a repository");
    assert!(pp.lose.contains("commits are not stored here"), "{}", pp.lose);
}

#[test]
fn unmatched_scratchpads_are_medium_while_a_session_runs_and_a_named_one_gets_its_owner() {
    let t = TempDir::new("scratchowner");
    let r = t.roots();
    let linked = r.claude_tmp.join("s/linked");
    let lost = r.claude_tmp.join("s/lost");
    // "s/linke" must not match "linked", and "s/linked2" must not match it either.
    let p = live_session_naming(&r, r#"{"cwd":"/x","text":"wrote /private/tmp/claude-501/s/linked/scratchpad/plan.md and claude-501/s/linke and claude-501/s/linked2"}"#);
    write(&linked.join("plan.md"), b"p");
    write(&lost.join("notes.md"), b"n");
    age_tree(&linked, NOW - 10 * DAY_MS);
    age_tree(&lost, NOW - 10 * DAY_MS);

    let res = scan_with(&r, &p);
    let l = item_at(&res, &linked);
    assert_eq!(l.owner.kind, OwnerKind::Session, "the running session's transcript names it");
    assert!(l.owner.live);
    assert_eq!(l.owner.session_id.as_deref(), Some(UUID_A));
    assert_eq!(l.severity, Severity::Medium, "live owner, quiet for days");

    let u = item_at(&res, &lost);
    assert_eq!(u.owner.kind, OwnerKind::Unknown);
    assert_eq!(u.severity, Severity::Medium, "nobody matched while a session runs: never Low");
    assert!(u.knock_on.contains("doesn't record which session made it"), "{}", u.knock_on);
    assert!(!u.knock_on.contains("Nothing running"), "{}", u.knock_on);

    // With no session running, the same old ownerless scratchpad is Low.
    fs::remove_file(r.sessions_dir.join("100.json")).unwrap();
    let res = scan_with(&r, &probes(NOW));
    let u = item_at(&res, &lost);
    assert_eq!(u.severity, Severity::Low);
    assert!(u.knock_on.contains("No Claude session is registered as running"), "{}", u.knock_on);
}

#[test]
fn scratch_ids_are_whole_names() {
    let got = scratch_ids_in(b"a claude-501/s/12345/notes b claude-501/s/abc. c claude-501/s/ d claude-502/s/999", b"claude-501/s/");
    let want: HashSet<String> = ["12345", "abc"].iter().map(|s| s.to_string()).collect();
    assert_eq!(got, want);
    assert!(scratch_ids_in(b"short", b"claude-501/s/").is_empty());
}

#[test]
fn the_knock_on_line_agrees_with_the_number_of_processes() {
    let t = TempDir::new("grammar");
    let r = t.roots();
    let one = r.jobs_dir.join("job3/tmp/one");
    let many = r.jobs_dir.join("job3/tmp/many");
    write(&one.join("f.txt"), b"x");
    write(&many.join("f.txt"), b"x");
    let mut p = probes(NOW);
    let h = |pid: i64, cmd: &str, path: &Path| Handle { pid, command: cmd.into(), fd: "3".into(), path: path.join("f.txt").to_string_lossy().to_string() };
    p.handles = vec![h(10, "vim", &one), h(20, "zsh", &many), h(21, "node", &many), h(22, "python3", &many), h(23, "git", &many)];
    let res = scan_with(&r, &p);
    let k1 = &item_at(&res, &one).knock_on;
    let k4 = &item_at(&res, &many).knock_on;
    assert!(k1.contains("(pid 10) has files here open or is working"), "{k1}");
    assert!(k4.contains("and 3 other processes have files here open or are working"), "{k4}");
}

/* ------------------------------------------------------------------------------------------ */
/*  Review fixes: read-only commands, the link-proof remover, freed space                       */
/* ------------------------------------------------------------------------------------------ */

#[cfg(unix)]
#[test]
fn read_only_commands_refuse_an_item_that_became_a_symlink() {
    let t = TempDir::new("readable");
    let r = t.roots();
    let outside = t.path().join("outside");
    write(&outside.join("private.txt"), b"secret");
    let pad = r.claude_tmp.join("s/pad1");
    write(&pad.join("notes.md"), b"n");
    let res = scan_with(&r, &probes(NOW));
    let item = item_at(&res, &pad).clone();
    assert!(readable_item(&r, &item).is_ok());

    fs::rename(&pad, t.path().join("pad-moved")).unwrap();
    std::os::unix::fs::symlink(&outside, &pad).unwrap();
    assert!(readable_item(&r, &item).is_err(), "the listing must not walk through a link");

    // A folder on the way that became a link is refused too.
    let s_dir = r.claude_tmp.join("s");
    fs::remove_file(&pad).unwrap();
    fs::rename(&s_dir, t.path().join("s-moved")).unwrap();
    std::os::unix::fs::symlink(t.path().join("s-moved"), &s_dir).unwrap();
    assert!(readable_item(&r, &item).is_err());
    assert!(outside.join("private.txt").exists());
}

#[cfg(unix)]
#[test]
fn the_remover_never_follows_a_folder_swapped_for_a_link() {
    let t = TempDir::new("fdremove");
    let root = t.path().join("root");
    let outside = t.path().join("outside");
    write(&outside.join("b/item/keep.txt"), b"keep");
    write(&outside.join("target/keep2.txt"), b"keep");

    // A folder on the way swapped for a link: nothing is removed.
    write(&root.join("a/b/item/f.txt"), b"x");
    fs::rename(root.join("a"), root.join("a-real")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("a")).unwrap();
    let mut removed = 0;
    assert!(remove_member(&root, &root.join("a/b/item"), &mut removed).is_err());
    assert_eq!(removed, 0);
    assert!(outside.join("b/item/keep.txt").exists(), "nothing behind the link was deleted");
    assert!(root.join("a-real/b/item/f.txt").exists());

    // The item itself is a link: only the link goes, never what it points at.
    std::os::unix::fs::symlink(outside.join("target"), root.join("item-link")).unwrap();
    remove_member(&root, &root.join("item-link"), &mut removed).unwrap();
    assert!(fs::symlink_metadata(root.join("item-link")).is_err());
    assert!(outside.join("target/keep2.txt").exists());

    // A link deep inside the item is unlinked, not followed; the real item goes.
    write(&root.join("real/item/x/f.txt"), b"x");
    std::os::unix::fs::symlink(outside.join("target"), root.join("real/item/x/to-outside")).unwrap();
    remove_member(&root, &root.join("real/item"), &mut removed).unwrap();
    assert!(!root.join("real/item").exists());
    assert!(root.join("real").is_dir(), "only the item is removed, not its parent");
    assert!(outside.join("target/keep2.txt").exists());

    // Paths that are not below the root are refused.
    assert!(remove_member(&root, &outside.join("b"), &mut removed).is_err());
    assert!(remove_member(&root, &root, &mut removed).is_err());
    assert!(remove_member(&root, &root.join("real/../a-real"), &mut removed).is_err());
    assert!(root.join("a-real/b/item/f.txt").exists());
}

#[test]
fn freed_space_adds_up_every_volume_and_never_goes_below_zero() {
    assert_eq!(freed_between(&[Some(100), Some(50), None], &[Some(150), Some(40), Some(9)]), 40);
    assert_eq!(freed_between(&[Some(100)], &[Some(90)]), 0, "less free space after: never negative");
    assert_eq!(freed_between(&[Some(100), None], &[None, Some(500)]), 0, "a volume read only once is left out");
    assert_eq!(freed_between(&[], &[]), 0);
}

#[test]
fn volume_probes_list_each_volume_once() {
    let t = TempDir::new("volumes");
    let r = t.roots();
    fs::create_dir_all(&r.claude_tmp).unwrap();
    fs::create_dir_all(&r.jobs_dir).unwrap();
    let probes = volume_probes(&r, [Source::Scratchpad, Source::Loose, Source::Job]);
    assert_eq!(probes.len(), 1, "everything here is on one volume: {probes:?}");
    assert_eq!(free_now(&probes).len(), 1);
}
