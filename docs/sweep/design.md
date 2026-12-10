# Page Sweep — design

Page Sweep is the third Page Studio app, next to Page Aura and Page Orbit. It clears out **old Claude
session data** that piles up while a Mac stays on for days or weeks with many agents running: job
scratch folders, session temp folders, scratchpads, background-task output and old transcripts. Most of
it is only cleared by a restart. Page Sweep lets you clear it without restarting, by date, and tells you
before you delete anything:

- **what it is** and which session or job made it,
- **what you could lose**,
- **the knock-on effect** on anything still running,
- **how risky** that is (severity).

It is desktop only (it reads and deletes local files), built from the same Rust core as Aura and Orbit
with its own config, like Orbit.

## Scope (v1): session data only

| Source | Where (macOS; Linux uses the same layout) | One item = |
|---|---|---|
| Job scratch | `~/.claude/jobs/<job>/tmp/<child>` | each direct child of `tmp` |
| Session temp | `<tmp>/claude-<uid>/<project-slug>/<session-id>/` (holds `tasks/*.output`, `scratchpad/`) | the session folder |
| Scratchpads | `<tmp>/claude-<uid>/s/<id>/` | the folder |
| Loose temp files | files directly in `<tmp>/claude-<uid>/` (`*.diff`, `*.out`, `cache-break-state-*.json`…) | each file |
| Transcripts | `~/.claude/projects/<slug>/<session-id>.jsonl` plus its `<session-id>/` folder (tool results, sub-agents) | the pair |
| Edit history | `~/.claude/file-history/<session-id>/` | the folder |

`<tmp>` is `/private/tmp` on macOS and `/tmp` on Linux; `$CLAUDE_CODE_TMPDIR` overrides it when set.
Docker, Xcode, simulators, package caches and project build folders are **out of scope** for v1.
Windows: the app opens and says session scanning is not supported there yet.

Never items: `~/.claude/jobs/<job>/state.json` and `timeline.jsonl`, `~/.claude/sessions/*`,
`settings*.json`, `CLAUDE.md`, `skills/`, `plugins/`, `agents/`, `hooks/`, memory folders
(`~/.claude/projects/*/memory/`), and anything outside the roots above.

## What is alive

Read once per scan:

1. **Live sessions:** `~/.claude/sessions/<pid>.json` gives `pid`, `sessionId`, `name`, `cwd`, `status`
   (idle/busy), `updatedAt` and `procStart`. A session is live only if the pid exists **and** its start
   time matches `procStart` (pids are reused). Read the process start time with `ps -o lstart= -p <pid>`
   (or `libc`/`sysctl`), compared to the minute.
2. **Jobs:** `~/.claude/jobs/<job>/state.json` gives `sessionId`, `name`, `state`, `detail`, `cwd`,
   `updatedAt`, `fan` (background tasks). The job's owner is live if its `sessionId` is a live session.
3. **Open handles:** one `lsof -nP -F pfn` over all processes (current user). Any process with an open
   file or its current directory inside an item makes that item **in use**. Record which process
   (pid + command) for the explanation.
4. **Scratchpad owners:** Claude does not record which session made a scratchpad. A job whose task
   labels name the folder, or a live session whose working folder is inside it, owns it; otherwise the
   scan looks for `claude-<uid>/s/<id>` near the end (the last 8 MB) of each live session's transcript and
   of its newest sub-agent transcripts, and the first live session that names it owns it. Scratchpads
   with no match keep an unknown owner.

## Last used

An item's **last write** is the newest modification time of anything inside it, found recursively with
`lstat` (never following symlinks). Folder mtimes are not enough. Size is real disk usage
(`st_blocks × 512`), so sparse files are not overcounted. Walks stop at 2,000,000 entries per item and
mark the item "partial" if they do. A partial item is never ticked by default and is **never deleted**: the
walk did not see everything, and the re-measure before a delete stops at the same entry, so a write beyond
it would go unnoticed. The walk also counts entries named `.git` (a folder, or the file a linked worktree
has) as git repositories.

## Severity

| Severity | When | Default |
|---|---|---|
| **In use** | a process has a file open or its working folder inside it | can't be selected |
| **High** | a transcript; or its owner is live and wrote anywhere in the item in the last 24 h; or anything inside was written in the last hour | not selected; needs a deliberate tick |
| **Medium** | its owner is live but the item hasn't been written for 24 h+; or the owner is unknown and the last write is within 3 days | selected if inside the date range |
| **Low** | its owner is not running; or the owner is unknown and the last write is older than 3 days | selected if inside the date range |

Two floors lift an item from Low to at least **Medium** (never lower one): it holds one or more git
repositories (unpushed commits or branches would be lost), or it is a scratchpad with an unknown owner while
any session is running (a running but quiet session may still expect it). Partial items are never ticked.

Every item carries three short plain-English lines, written by rules from what the scan knows:

- **What it is** — e.g. "Scratch folder of the background job *fota-monorepo PR 253 task edit*
  (blocked since 5 Dec: 'browser check awaits your sign-in'). 2,431 files, mostly pytest temp copies."
- **You'd lose** — e.g. "Build and test copies. The source and commits are in the repo, not here." (said
  only when no git repository was found inside; otherwise "Holds 2 git repositories: any commits or
  branches not pushed would be lost.") For transcripts: "The conversation history; you could no longer
  resume this session."
- **Knock-on** — e.g. "The job's session is still running (pid 29906, idle 30 h). If it reruns these
  checks it will rebuild them, which is slower but loses nothing." / "Its session isn't running and no
  process has it open." / for an item with no known owner while a session runs: "No process has it open,
  but Claude doesn't record which session made it, so a running session may still expect it."

**Ask Claude (optional, per item).** A button sends the item's *listing* (relative paths, sizes and
dates of its largest 200 entries, plus the owning job's `name`/`state`/`detail`) — never file contents —
to Claude through the existing keychain key and `api_fetch`, and shows a short explanation. It says what
is sent before sending. Off if no key is set.

## Choosing by date

- **From / To** date pickers: an item matches when its last write falls inside the range.
- **Presets** fill the pickers:
  - **Oldest N days of uptime**: the Mac booted on day B (from `sysctl kern.boottime`); "oldest 5 days"
    means last written before B + 5 days, including anything from before the restart.
  - **Older than N days**: last written more than N days ago.
  - **Newest N days**.
- The top of the window shows: disk free / total, Mac up for N days (since date), and how much the
  current selection would free.

## Deleting

- Deletion is **permanent**, not to the Bin: moving to the Bin on the same disk frees nothing. The
  confirmation says so and lists the count, total size, and any Medium/High items by name.
- Right before deleting each item the core checks again and **skips** it (with the reason) if:
  - it is *partial* (the scan stopped at the entry cap), whatever the page sends;
  - its path is no longer exactly what was scanned, or its root is a symlink, or it resolves outside the
    allowed roots (checked again after the `lsof` pass, just before anything is removed);
  - it is now in use (fresh `lsof` on that path);
  - its last write or size changed since the scan (fingerprint = newest mtime + total bytes).
- Deletion walks with `lstat`, unlinks symlinks rather than following them, and never crosses into
  another filesystem. On unix it opens each folder from the root down with `O_NOFOLLOW | O_DIRECTORY`,
  compares the opened folder with what `lstat` reported (device and inode), and unlinks relative to the open
  folder (`unlinkat`), so a folder swapped for a symlink between the check and the delete fails the delete
  instead of being followed.
- Each deletion is appended to `sweep-log.jsonl` in the app's data folder: time, path, bytes, severity,
  result.
- Freed space is reported from `statvfs`, not estimated: free space is read before and after on every
  distinct volume the requested items live on (the temp folder can be on another volume from the home
  folder) and the gains are added up, never below zero. When that shows no gain although items were deleted,
  the page says how many were deleted and their size by bytes instead of "Nothing was freed".

## Commands (Rust core ↔ page)

All commands refuse to run unless the app's bundle identifier is Page Sweep's
(`io.github.roysinclair.pagesweep`), so Aura and Orbit can never call them.

```
sweep_overview() -> { bootTime: ms, now: ms, disk: { total, free }, platformSupported: bool,
                      tmpRoot: string }
sweep_scan() -> { scannedAt: ms, items: Item[], liveSessions: Session[], jobs: Job[], warnings: string[] }
  Item = { id, source: "job"|"session-temp"|"scratchpad"|"loose"|"transcript"|"file-history",
           path, label, bytes, files, lastWrite: ms, partial: bool,
           owner: { kind: "session"|"job"|"unknown", sessionId?, jobId?, name?, live: bool,
                    pid?, status?, idleMs? },
           inUseBy: [{ pid, command }], severity: "in-use"|"high"|"medium"|"low",
           what, lose, knockOn, fingerprint }
sweep_detail(id) -> { id, children: [{ name, bytes, files, lastWrite }] (largest 50) }
  sweep_detail and sweep_listing run the same path check as a delete (no link on the way or at the item),
  because the listing leaves the machine.
sweep_delete(ids, fingerprints) -> { results: [{ id, ok, bytes, reason? }], freedBytes, diskFree }
sweep_listing(id) -> string   // the text "Ask Claude" would send, shown before sending
```

`id` is an opaque hash of the path, valid only for the scan that produced it.

## How it is built

- `sweep/src/` (`shell.html`, `style.css`, `app.js`) → `tools/build-sweep.py` → `page-sweep.html`
  (single file, strict CSP with script hashes, no network except `api.anthropic.com` for Ask Claude).
- `desktop/src-tauri/src/sweep.rs` holds the scanner, classifier and deleter; pure functions
  (classification, date matching, path checks) are unit-tested with temporary folders.
- `desktop/src-tauri/tauri.sweep.conf.json`: name Page Sweep, identifier
  `io.github.roysinclair.pagesweep`, `frontendDist ../dist-sweep`, its own icons (`icons-sweep/`).
  `scripts/prepare.mjs sweep` copies the page; `npm run dev:sweep` / `build:sweep`.
- The look follows Page Orbit (same palette, type and components).
