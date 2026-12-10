<p align="center">
  <img src="logo.svg" width="96" height="96" alt="Page Sweep logo">
</p>

<h1 align="center">Page Sweep</h1>

<p align="center">
  <strong>Clear out old Claude session data without restarting your Mac.</strong><br>
  Page Aura and Page Orbit's sister app: it finds the folders Claude Code leaves behind, tells you what each one is,
  what you could lose and what could be affected, and deletes the ones you choose, by date.
</p>

<p align="center">
  <a href="https://roysinclair.github.io/page-studio-apps/page-sweep.html?demo"><strong>▶ Explore the demo in your browser</strong></a> ·
  <a href="https://github.com/roysinclair/page-studio-apps/releases/latest"><strong>⬇ Download</strong></a> ·
  <a href="../../README.md">All the apps</a>
</p>

<p align="center">
  A desktop app for macOS and Linux · no server · no sign-up · needs no API key unless you press the optional <b>Ask Claude</b> button
</p>

> **Why desktop only?** Page Sweep looks at, and deletes, files on your computer. A web page isn't allowed to do that, so `page-sweep.html` opened in a browser only explains this and offers the demo (`?demo`), which uses made-up folders and touches nothing.

<p align="center">
  <img src="overview.png" alt="Page Sweep: the disk gauge, how long the Mac has been up, the date range with its presets, and old Claude session data grouped by where it came from, each item with a severity chip and a tick box" width="100%">
  <br><sub>The whole job on one screen: disk, uptime, a date range, and what would go. (Demo data.)</sub>
</p>

---

## Why this exists

Claude Code is happy to run for days, with many agents at once. Every one of them leaves things behind: scratch folders for background jobs, temp folders for each session, scratchpads, the output of background commands, and the saved conversations. On a Mac that stays on for weeks, that adds up to tens of gigabytes, and most of it is only cleared when the Mac restarts.

You could delete the folders by hand, but that is risky for a good reason: some of them belong to an agent that is running right now. Page Sweep does the checking for you. It shows what is in use, what is safe, and what you could lose, and it will not delete anything that is in use.

## What it cleans

Only Claude's own **session data** (Docker, Xcode, simulators, package caches and your project build folders are out of scope).

| Group | Where it lives (macOS; Linux uses the same layout) | One item is |
|---|---|---|
| **Job scratch** | `~/.claude/jobs/<job>/tmp/<child>` | each folder directly inside a job's `tmp` |
| **Session temp** | `<tmp>/claude-<uid>/<project>/<session>/` (background-task output, scratchpad) | the session's folder |
| **Scratchpads** | `<tmp>/claude-<uid>/s/<id>/` | the folder |
| **Loose temp files** | files directly in `<tmp>/claude-<uid>/` (`*.diff`, `*.out`, cache markers) | each file |
| **Transcripts** | `~/.claude/projects/<project>/<session>.jsonl` and its folder of tool results and sub-agents | the pair |
| **Edit history** | `~/.claude/file-history/<session>/` | the folder |

`<tmp>` is `/private/tmp` on macOS and `/tmp` on Linux (`$CLAUDE_CODE_TMPDIR` overrides it). Windows isn't supported yet: the app opens and says so.

**It never touches** a job's `state.json` and `timeline.jsonl`, the session list in `~/.claude/sessions`, your `settings*.json`, `CLAUDE.md`, skills, plugins, agents, hooks, memory folders, or anything outside the places above.

## What you see for each item

Items are grouped by where they came from and listed largest first, each with its size on disk, when it was last written, who owns it (a session or a background job, running or not) and a **severity** chip. Click an item to open it:

- **What it is**: for example "Scratch folder of the background job *api-gateway load test* (blocked: waiting for you to approve the staging deploy). 2,431 files, mostly pytest temp copies."
- **You'd lose**: for example "Build and test copies. The source and commits are in the repo, not here." For a transcript: "The conversation history. You could no longer resume this session." The "commits are in the repo" line is only said when the scan found no git repository inside the item. If it did, the line is "Holds 2 git repositories: any commits or branches not pushed would be lost." instead, because background jobs and sessions do clone repositories into their scratch folders.
- **Knock-on**: for example "The job's session is still running (pid 5190, idle 30 h). If it reruns these checks it will rebuild them, which is slower but loses nothing." or "Its session isn't running and no process has it open." For something Claude doesn't record an owner for: "No process has it open, but Claude doesn't record which session made it, so a running session may still expect it."
- the **largest things inside** it, with sizes and dates, and the full path.

These lines are written by rules from what the scan found out, not guessed by a model.

<p align="center">
  <img src="item.png" alt="An opened item: what it is, what you'd lose and the knock-on in three boxes, its path, size and owner, the largest folders inside it, and an Ask Claude answer" width="100%">
  <br><sub>An opened item, with an Ask Claude answer at the bottom. (Demo data.)</sub>
</p>

### Severity

| Severity | When | Ticked for you? |
|---|---|---|
| **In use** | a process has a file open in it, or its working folder is inside it | never, and it can't be ticked |
| **High** | a transcript; or its owner is running and wrote anywhere in it in the last 24 hours; or anything inside was written in the last hour | never: you must tick it yourself |
| **Medium** | its owner is running but it hasn't been written for 24 hours or more; or its owner is unknown and it was last written within 3 days; or it would otherwise be Low but holds a git repository, or is a scratchpad with no known owner while any session is running | yes, when it is in your date range |
| **Low** | its owner is not running; or its owner is unknown and it was last written more than 3 days ago | yes, when it is in your date range |

Two things lift an item from Low to **Medium** so that the confirmation names it: it **holds a git repository** (commits or branches that were never pushed would be lost with it), or it is a **scratchpad nobody could be matched to** while a session is running (Claude doesn't record which session made a scratchpad, so Page Sweep looks for the scratchpad's path near the end of each running session's transcript, and when it finds nothing it assumes a quiet session might still expect it). An item too large to check completely (*partial*, see Safety) is never ticked for you, whatever its severity.

"Running" means the session's process exists **and** was started at the time the session file says (process numbers get reused, so the number alone isn't trusted). "Open" means a single check of what every process of yours has open, taken as part of each scan.

An item's **last write** is the newest modification time of anything inside it, not just the folder's own date, and its **size** is what it really takes on disk.

## Choosing by date

At the top of the window you see the **disk** (free and total, as a bar), **how long the Mac has been up** (and since when) and **how much your selection would free**.

Pick what to clear with the date controls. An item matches when its last write falls inside the range:

- **From** and **To**: both days are included. Leave one empty to leave that side open.
- **Oldest N days of uptime**: the Mac started on some day; "oldest 5 days" means everything last written before the start plus 5 days, *including* anything from before the restart. This is the one to use after a long uptime.
- **Older than N days**: last written more than N days ago.
- **Newest N days**: last written within the last N days.
- **Any time**: no range at all, so every item matches. Page Sweep starts on **Older than 7 days** so that it never opens with everything ticked.

The presets fill in the dates, and the exact cut-off ("Last written before Fri 4 Dec, 02:21") is written out below them. Every Low and Medium item in the range is ticked for you; High items never are. You can tick and untick anything by hand (except **In use**), and your choices stay when you change the range. **Reset ticks** goes back to the suggestions, **Untick all** clears everything. The list shows the items in range (or everything, if you switch to **All items**).

## Ask Claude (optional)

An opened item has an **Ask Claude** button. It first shows **exactly** what would be sent: a short instruction plus the item's *listing* (relative paths, sizes and dates of its largest 200 entries, and the owning job's name, state and detail). Never file contents. Only if you then press **Send to Claude** is anything sent, to `api.anthropic.com`, using the API key in your system keychain (the one Page Aura and Page Orbit use) and the model Sonnet 5.5, with a short answer. Claude's answer is shown as plain text; treat it as advice, not a guarantee.

If there is no key, the button is switched off and says where to add one. Everything else in Page Sweep works without a key.

<p align="center">
  <img src="confirm.png" alt="The confirmation: Delete 32 items permanently, with the High and Medium items named, a note that deleting is permanent and does not go to the Bin, and a tick box to confirm" width="100%">
  <br><sub>The confirmation names every High and Medium item. (Demo data.)</sub>
</p>

## Deleting

1. Tick what you want gone. The bar at the bottom shows how many items and how much space.
2. Press **Delete…**. The confirmation says that deleting is **permanent**: it does **not** go to the Bin, because moving a file to the Bin on the same disk frees no space. It shows the count and total size, and **names every High and Medium item**. When there are any, you have to tick a box saying you've read them.
3. Page Sweep deletes, and then shows what happened for **every item**: deleted, or **skipped with the reason**. It also shows the space actually freed, measured from the disk after the delete (not estimated: free space is read before and after on every disk the items were on, and added up), and scans again. If other programs wrote to the disk meanwhile so that its free space doesn't show a gain, the result says how many items were deleted and their size instead of saying nothing was freed.

<p align="center">
  <img src="results.png" alt="The result: Freed 8.41 GB, 29 items deleted, 3 skipped, with the reason each of the three was left alone" width="100%">
  <br><sub>Skipped items are listed with the reason. (Demo data.)</sub>
</p>

## Safety

Deleting files is the one thing in these apps that can't be undone, so Page Sweep is deliberately careful:

- **It can't delete what is in use.** In-use items can't be ticked, and the core checks again.
- **Every item is re-checked right before it is deleted**, and skipped, with a reason, if: its path is no longer exactly what was scanned; its top folder is a link; it would resolve outside the allowed folders; a process has it open now; or its last write or size changed since the scan. The path is checked a second time after the open-files check, just before anything is removed.
- **Too big to check means not deleted.** If a folder holds more than 2,000,000 entries the scan can't measure it completely (it is marked *partial*), so Page Sweep won't delete it, whatever the page asks: it is skipped with a note to remove it by hand. A partial item is never ticked for you.
- **If it can't tell what is open, it deletes nothing.** The open-files check is a single `lsof` pass; if that can't run, the delete is refused instead of guessing.
- **Links are never followed.** A symlink is removed as a link, and the walk never crosses onto another disk. The delete opens each folder from the top folder down without following links, checks that it is the folder it just looked at, and removes things relative to that open folder, so a folder swapped for a link at the last moment makes the delete fail instead of following the link.
- **Only inside Claude's own folders.** Page Sweep refuses anything outside the places listed above, whatever the page asks. Opening an item to see what is inside it, and Ask Claude's listing (which leaves your computer), go through the same path check as a delete, so a folder that has since become a link is never read through.
- **Only Page Sweep can run these commands.** The core refuses unless the app is Page Sweep itself, so Page Aura and Page Orbit can never call them.
- **A log.** Each deletion is written to `sweep-log.jsonl` in the app's data folder: the time, the path, the size, the severity and the result.
- **Nothing leaves your computer** except the Ask Claude request you approved, which goes only to `api.anthropic.com`. The page has a strict Content Security Policy with each script's hash pinned, its fonts are embedded, and it loads nothing else.

If you only ever want to look, never tick anything: Page Sweep changes nothing until you confirm a delete.

## Getting it

Page Sweep is built from the same Rust core as Page Aura and Page Orbit, as its own app with its own name and icon. Download it from the [latest release](https://github.com/roysinclair/page-studio-apps/releases/latest) (files start with `Page.Sweep`), or build it:

```bash
cd desktop
npm ci
npm run build:sweep
```

The installers aren't code-signed, for the same reason as the others. See [Get the apps](../../README.md#get-the-apps) for how to open them and how to check the checksums (`SHA256SUMS-Sweep-*.txt`).

## For developers

| What | Where |
|---|---|
| The design | [`design.md`](design.md) |
| The interface sources | `sweep/src/` (`shell.html`, `style.css`, `ui.js`, `bridge.js`, `demo.js`, `app.js`, and `logic.js` for the pure date, preset and selection rules) |
| Build the page | `python3 tools/build-sweep.py` writes `page-sweep.html` (one file, fonts embedded, script hashes written into its policy) |
| The scanner and deleter | `desktop/src-tauri/src/sweep.rs` |
| Its app config | `desktop/src-tauri/tauri.sweep.conf.json`, icons in `desktop/src-tauri/icons-sweep/` |
| Run the pure logic tests | `node --test tools/sweep.test.mjs` |
| Look at the demo | open `page-sweep.html?demo` in a browser |

The demo screenshots in this folder were taken from `page-sweep.html?demo` in a headless browser.

Not affiliated with Anthropic. *Claude* and *Claude Code* are trademarks of Anthropic, PBC.
