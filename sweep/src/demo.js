/* ================= demo workspace =================
   Opens with page-sweep.html?demo. An in-memory stand-in for the Rust commands in docs/sweep/design.md, so anyone can
   look at Page Sweep in a browser: made-up sessions, jobs and folders (nothing is read from your computer, nothing is
   deleted, nothing is sent anywhere), scripted answers for "Ask Claude", and a few items that get skipped on purpose
   so the results screen shows why. Everything resets when the tab is reloaded. */
function demoCore(){
  const MIN = L.MIN, H = L.HOUR, D = L.DAY, MB = 1e6;
  const now0 = Date.now();
  const bootTime = Math.floor((now0 - 11.4 * D) / MIN) * MIN;
  const disk = {total: 494384795648, free: 31800000000};
  const HOME = "/Users/you", TMP = "/private/tmp/claude-501";

  // sessions that are running right now (made up)
  const LIVE = {
    s1:{sessionId:"a1f3c9e2", name:"webshop: fix checkout totals", pid:4821, status:"busy", idleMs:0},
    s2:{sessionId:"b72c40d1", name:"api-gateway load test",        pid:5190, status:"idle", idleMs:30 * H},
    s3:{sessionId:"c09d77a4", name:"docs-site cleanup",            pid:6032, status:"idle", idleMs:3 * H},
    s4:{sessionId:"d4e81b56", name:"mobile-app release notes",     pid:6420, status:"idle", idleMs:52 * H},
  };
  const job = (name, state, detail, sess)=> ({kind:"job", name, state, detail, sess});
  const ses = (name, sess)=> ({kind:"session", name, sess});
  const unknown = {kind:"unknown"};
  const proj = (name)=> `-Users-you-projects-${name}`;

  /* source, label, hours since last write, size in MB, files, owner, extras */
  const RAW = [
    ["job", "pytest-of-you",               30,    1900, 2431,  job("api-gateway load test", "blocked", "waiting for you to approve the staging deploy", "s2"), {hint:"pytest temp copies of the repository", lose:"Build and test copies. The source and commits are in the repo, not here."}],
    ["job", "playwright-artifacts-x7Kq",   0.2,   380,  612,   job("webshop: fix checkout totals", "running", "re-running the browser checks", "s1"), {hint:"screenshots and traces from browser checks", lose:"Screenshots and traces of the last browser run. They are made again by the next run."}],
    ["job", "build-cache-9f2",             52,    1100, 9120,  job("mobile-app release notes", "idle", "drafting the notes", "s4"), {hint:"compiled build output", lose:"Build output. The next build recreates it, only slower."}],
    ["job", "node_modules-copy",           148,   3100, 2000000, job("ml-notebooks nightly eval", "done", "finished 5 Dec", null), {hint:"installed packages", lose:"Installed packages that can be fetched again."}],
    ["job", "browser-profile",             218,   820,  5530,  job("docs-site link checker", "done", "", null), {hint:"a throwaway browser profile", lose:"A disposable browser profile (cookies and cache of the test browser)."}],
    ["job", "checkout-copy",               312,   450,  8300,  job("webshop PR 398 review", "done", "", null), {hint:"a working copy of the repository", git:1, lose:"A working copy of the repository. Holds 1 git repository: any commits or branches not pushed would be lost."}],
    ["job", "dev-server-logs",             5,     120,  40,    job("webshop: fix checkout totals", "running", "dev server is up", "s1"), {hint:"dev server logs", lose:"Log output of the dev server.", inUse:{pid:4902, command:"node"}}],
    ["job", "terraform-plan-cache",        26,    210,  1730,  job("infra: rotate certs", "failed", "the plan was rejected", null), {hint:"downloaded provider plugins", lose:"Plugins that terraform downloads again."}],

    ["session-temp", "webshop: fix checkout totals", 0.1, 260, 185,  ses("webshop: fix checkout totals", "s1"), {proj:"webshop"}],
    ["session-temp", "api-gateway load test",        29,  540, 903,  ses("api-gateway load test", "s2"), {proj:"api-gateway"}],
    ["session-temp", "docs-site cleanup",            3,   38,  71,   ses("docs-site cleanup", "s3"), {proj:"docs-site"}],
    ["session-temp", "webshop PR 398 review",        202, 910, 1240, ses("webshop PR 398 review", null), {proj:"webshop"}],
    ["session-temp", "blog-engine draft posts",      101, 64,  98,   ses("blog-engine draft posts", null), {proj:"blog-engine"}],
    ["session-temp", "data-pipeline backfill",       50,  1380, 3410, ses("data-pipeline backfill", null), {proj:"data-pipeline"}],
    ["session-temp", "infra: rotate certs",          163, 22,  41,   ses("infra: rotate certs", null), {proj:"infra"}],
    ["session-temp", "Session 9ab1e0",               48,  150, 220,  unknown, {proj:"webshop"}],
    ["session-temp", "Session 3f7c52",               180, 87,  130,  unknown, {proj:"api-gateway"}],

    ["scratchpad", "webshop: fix checkout totals", 0.5, 5.2, 14,  ses("webshop: fix checkout totals", "s1"), {}],
    ["scratchpad", "docs-site cleanup",            4,   61,  33,  ses("docs-site cleanup", "s3"), {}],
    ["scratchpad", "mobile-app release notes",     53,  18,  22,  ses("mobile-app release notes", "s4"), {}],
    ["scratchpad", "ml-notebooks nightly eval",    139, 740, 310, ses("ml-notebooks nightly eval", null), {}],
    ["scratchpad", "blog-engine draft posts",      98,  12,  19,  ses("blog-engine draft posts", null), {}],
    ["scratchpad", "data-pipeline backfill",       49,  330, 87,  ses("data-pipeline backfill", null), {}],
    ["scratchpad", "Scratchpad 5d02a8",            254, 45,  60,  unknown, {}],

    ["loose", "cache-break-state-17b2.json", 2,   0.012, 1, unknown, {kind:"marker"}],
    ["loose", "claude-diff-4471.diff",       21,  3.4,   1, unknown, {kind:"diff"}],
    ["loose", "claude-diff-3320.diff",       120, 1.1,   1, unknown, {kind:"diff"}],
    ["loose", "claude-diff-1188.diff",       185, 6.2,   1, unknown, {kind:"diff"}],
    ["loose", "run-2214.out",                151, 28,    1, unknown, {kind:"output"}],
    ["loose", "run-2190.out",                230, 0.41,  1, unknown, {kind:"output"}],
    ["loose", "build-9931.out",              74,  14,    1, unknown, {kind:"output"}],
    ["loose", "test-run-5520.out",           24,  2.2,   1, unknown, {kind:"output"}],
    ["loose", "cache-break-state-0c9a.json", 264, 0.009, 1, unknown, {kind:"marker"}],

    ["transcript", "webshop: fix checkout totals", 0.1, 96,  4,  ses("webshop: fix checkout totals", "s1"), {proj:"webshop"}],
    ["transcript", "api-gateway load test",        29,  210, 12, ses("api-gateway load test", "s2"), {proj:"api-gateway"}],
    ["transcript", "docs-site cleanup",            3,   44,  3,  ses("docs-site cleanup", "s3"), {proj:"docs-site"}],
    ["transcript", "mobile-app release notes",     52,  31,  5,  ses("mobile-app release notes", "s4"), {proj:"mobile-app"}],
    ["transcript", "webshop PR 398 review",        202, 180, 9,  ses("webshop PR 398 review", null), {proj:"webshop"}],
    ["transcript", "ml-notebooks nightly eval",    139, 77,  2,  ses("ml-notebooks nightly eval", null), {proj:"ml-notebooks"}],
    ["transcript", "data-pipeline backfill",       49,  120, 6,  ses("data-pipeline backfill", null), {proj:"data-pipeline"}],
    ["transcript", "infra: rotate certs",          163, 12,  1,  ses("infra: rotate certs", null), {proj:"infra"}],
    ["transcript", "blog-engine draft posts",      336, 53,  3,  ses("blog-engine draft posts", null), {proj:"blog-engine"}],
    ["transcript", "webshop onboarding tour",      650, 66,  4,  ses("webshop onboarding tour", null), {proj:"webshop"}],
    ["transcript", "Untitled session",             912, 4,   0,  unknown, {proj:"scratch"}],

    ["file-history", "webshop PR 398 review",     202, 310, 540, ses("webshop PR 398 review", null), {}],
    ["file-history", "ml-notebooks nightly eval", 139, 45,  62,  ses("ml-notebooks nightly eval", null), {}],
    ["file-history", "data-pipeline backfill",    49,  190, 280, ses("data-pipeline backfill", null), {}],
    ["file-history", "blog-engine draft posts",   336, 28,  41,  ses("blog-engine draft posts", null), {}],
    ["file-history", "webshop onboarding tour",   650, 12,  19,  ses("webshop onboarding tour", null), {}],
    ["file-history", "Untitled session",          912, 1.1, 3,   unknown, {}],
  ];

  const hex = (n, w)=> (n * 2654435761 >>> 0).toString(16).padStart(8, "0").slice(0, w);
  const when = (ms)=> L.fmtDate(ms, now0);
  const owner = (o, i)=>{
    if(o.kind === "unknown") return {kind:"unknown", live:false};
    const s = o.sess ? LIVE[o.sess] : null;
    const base = {kind:o.kind, name:o.name, live:!!s, sessionId: s ? s.sessionId : hex(i + 90, 8)};
    if(o.kind === "job") base.jobId = "j-" + hex(i + 7, 6);
    if(s) Object.assign(base, {pid:s.pid, status:s.status, idleMs:s.idleMs});
    return base;
  };
  const sevOf = (it)=>{
    if(it.inUseBy.length) return "in-use";
    if(it.source === "transcript") return "high";
    const ageH = (now0 - it.lastWrite) / H;
    if(ageH < 1) return "high";
    if(it.owner.kind !== "unknown") return it.owner.live ? (ageH < 24 ? "high" : "medium") : "low";
    return ageH < 72 ? "medium" : "low";
  };
  const live = (o)=> o.live ? `its session is still running (pid ${o.pid}, ${o.status}${o.idleMs ? ", idle " + L.fmtIdle(o.idleMs) : ""})` : "";
  const words = (it, raw)=>{
    const o = it.owner, x = raw[6], files = L.fmtCount(it.files);
    const nobody = o.kind === "unknown" ? "No process has it open, but Claude doesn’t record which session made it, so a running session may still expect it."
      : "Its session isn’t running and no process has it open.";
    if(it.inUseBy.length) return {
      what:`Scratch folder of the background job “${o.name}” (${raw[5].state}${raw[5].detail ? ": “" + raw[5].detail + "”" : ""}). ${files} files, mostly ${x.hint}.`,
      lose:x.lose, knockOn:`The process ${it.inUseBy[0].command} (pid ${it.inUseBy[0].pid}) has files open here. It cannot be deleted while that is so.`};
    switch(it.source){
      case "job": return {
        what:`Scratch folder of the background job “${o.name}” (${raw[5].state}${raw[5].detail ? ", " + raw[5].detail : ""}). ${files} files, mostly ${x.hint}.`,
        lose:x.lose,
        knockOn:o.live ? `The job’s session is still running (pid ${o.pid}, ${o.status}${o.idleMs ? ", idle " + L.fmtIdle(o.idleMs) : ""}). If it reruns these checks it will rebuild them, which is slower but loses nothing.` : nobody};
      case "session-temp": return {
        what: o.kind === "unknown" ? `Temp folder of a session that is no longer listed (there is no matching session file). Holds background-task output and a scratchpad. ${files} files.`
          : `Temp folder of the session “${o.name}” in the project ${x.proj}: background-task output (tasks/*.output) and its scratchpad. ${files} files.`,
        lose:"The output of background commands the session started, such as test logs. The conversation itself is kept separately.",
        knockOn:o.live ? `The session is still running (pid ${o.pid}, ${o.status}). A background command still writing its output here would lose it.` : nobody};
      case "scratchpad": return {
        what: o.kind === "unknown" ? "Scratchpad of a session that is no longer listed: notes and helper files it wrote for itself." : `Scratchpad of the session “${o.name}”: notes, drafts and helper scripts it wrote for itself. ${files} files.`,
        lose:"Working notes and half-finished files. Anything the session wanted to keep was normally saved in the project.",
        knockOn:o.live ? `The session is still running (pid ${o.pid}, ${o.status}${o.idleMs ? ", idle " + L.fmtIdle(o.idleMs) : ""}). It may reread its notes.` : nobody};
      case "loose": return {
        what:`A loose ${x.kind === "diff" ? "diff" : x.kind === "output" ? "command output" : "cache marker"} file in Claude’s temp folder. It is not tied to a session that is still listed.`,
        lose: x.kind === "marker" ? "A small cache marker. Claude recreates it when it needs it." : "A one-off result that is made again by running the command again.",
        knockOn:nobody};
      case "transcript": return {
        what:`The saved conversation of “${o.name || it.label}” (project ${x.proj}), with ${it.files} folder${it.files === 1 ? "" : "s"} of tool results and sub-agent runs.`,
        lose:"The conversation history. You could no longer resume this session.",
        knockOn:o.live ? `This session is running right now (pid ${o.pid}, ${o.status}) and keeps writing to its transcript. Deleting it breaks resuming and its history.` : nobody};
      default: return {
        what:`Copies of files that “${o.name || "a session"}” edited, kept so its edits could be undone. ${files} files.`,
        lose:"The ability to rewind that session’s edits. Your project files themselves are not touched.",
        knockOn:nobody};
    }
  };
  const pathOf = (raw, i, id)=>{
    const [src, label, , , , , x] = raw, sid = hex(i + 31, 8);
    if(src === "job") return `${HOME}/.claude/jobs/j-${hex(i + 7, 6)}/tmp/${label}`;
    if(src === "session-temp") return `${TMP}/${proj(x.proj)}/${sid}`;
    if(src === "scratchpad") return `${TMP}/s/${sid}`;
    if(src === "loose") return `${TMP}/${label}`;
    if(src === "transcript") return `${HOME}/.claude/projects/${proj(x.proj)}/${sid}.jsonl`;
    return `${HOME}/.claude/file-history/${sid}`;
  };

  let items = RAW.map((raw, i)=>{
    const [source, label, ageH, mb, files, o, x] = raw;
    const lastWrite = Math.round(now0 - ageH * H - ((i * 37) % 50) * MIN);
    const it = {id:"i_" + hex(i + 1, 8), source, label,
      path:pathOf(raw, i), bytes:Math.round(mb * MB), files, lastWrite, partial: i === 3,
      owner:owner(o, i), inUseBy: x.inUse ? [x.inUse] : [], fingerprint:"fp-" + hex(i + 5, 8) + "-" + Math.round(mb * MB)};
    it.severity = sevOf(it);
    // Never below Medium when the item holds a git repository, or is a scratchpad nobody could be matched to.
    if(it.severity === "low" && (x.git || (source === "scratchpad" && o.kind === "unknown"))) it.severity = "medium";
    Object.assign(it, words(it, raw));
    it.flaky = i === 5 ? "inuse" : i === 20 ? "changed" : "";   // two items that are skipped when deleted, to show why
    return it;
  });
  const byId = (id)=> items.find(it=> it.id === id);
  const clean = (it)=>{ const { flaky, ...rest } = it; return rest; };   // the page never sees the demo's own flag

  /* the largest entries inside an item (a believable split of its size) */
  const NAMES = {
    "job":["node_modules/.cache","repo-copy/.git","dist/assets","coverage/lcov-report",".pytest_cache","fixtures/db-dump.sql","logs/run.log","tmp/uploads","reports/junit.xml","venv/lib"],
    "session-temp":["tasks/b1c0d2.output","tasks/9e41aa.output","scratchpad/notes.md","tasks/77d0c3.output","scratchpad/fix.patch","tasks/04aa51.output"],
    "scratchpad":["draft-v3.md","scripts/migrate.py","data/sample.json","notes.md","scratch.sql","out/report.html"],
    "loose":["(a single file)"],
    "transcript":["session.jsonl","tool-results/toolu_01.txt","subagents/agent-a3.jsonl","tool-results/toolu_07.txt","subagents/agent-c1.jsonl"],
    "file-history":["src/checkout/totals.ts@v3","src/checkout/totals.ts@v2","package-lock.json@v1","src/api/client.ts@v2","README.md@v1","src/checkout/cart.tsx@v4"],
  };
  const children = (it)=>{
    const names = NAMES[it.source] || NAMES.job, n = Math.min(it.source === "loose" ? 1 : names.length, Math.max(1, it.files));
    let left = it.bytes; const out = [];
    for(let k = 0; k < n; k++){
      const share = k === n - 1 ? left : Math.round(left * (k === 0 ? 0.46 : 0.34));
      out.push({name:names[k], bytes:Math.max(0, share), files: Math.max(1, Math.round(it.files / (k * 3 + 2))), lastWrite: it.lastWrite - k * 2.2 * H});
      left -= share;
    }
    return out.sort((a, b)=> b.bytes - a.bytes);
  };
  const listing = (it)=>{
    const o = it.owner, kids = children(it);
    const lines = [`Path: ${L.tildify(it.path)}`,
      `Kind: ${L.SOURCES.find(s=> s.id === it.source)?.label || it.source} · ${L.fmtCount(it.files)} files · ${L.fmtBytes(it.bytes)} · last written ${L.fmtDateTime(it.lastWrite, now0)}`];
    if(o.kind !== "unknown") lines.push(`Owner: ${o.kind} “${o.name}” (${o.live ? "running" : "not running"})`);
    lines.push("", "Largest entries (path · size · last written):", ...kids.map(c=> `  ${c.name} · ${L.fmtBytes(c.bytes)} · ${L.fmtDateTime(c.lastWrite, now0)}`));
    return lines.join("\n");
  };

  const ANSWERS = {
    "job":"This looks like scratch space a background job used while it worked: installed packages, build output and test copies. Nothing in it is the only copy of anything, because the job’s source and commits live in the repository. If the job’s session is still running and reruns its checks, it will simply rebuild these files, which takes longer but loses nothing.",
    "session-temp":"This is the temp folder of one Claude session: output files from commands it ran in the background, plus a scratchpad. The listing shows logs and notes, not anything you would keep. If a background command is still writing here, you would lose the rest of its output, so wait for it to finish.",
    "scratchpad":"This is the session’s own scratch area: notes, drafts and small scripts it wrote while working. They are normally copied into the project when they matter. You would lose only half-finished working files.",
    "loose":"A single loose file Claude left in its temp folder, such as a diff, a command’s output or a cache marker. It is a one-off result that running the command again would make, so removing it is low risk.",
    "transcript":"This is the saved conversation of a session. Deleting it means you can no longer resume that session or read what was said, and nothing else keeps a copy. Your project files and commits are not stored here, so they are unaffected.",
    "file-history":"These are saved copies of files the session edited, kept so its edits could be undone. Deleting them removes the ability to rewind that session, but your project files as they are now are not touched.",
  };

  return {
    async call(cmd, args){
      await new Promise(r=> setTimeout(r, cmd === "sweep_scan" ? 450 : 90));
      if(cmd === "sweep_overview") return {bootTime, now:Date.now(), disk:{...disk}, platformSupported:true, tmpRoot:"/private/tmp"};
      if(cmd === "sweep_scan") return {scannedAt:Date.now(), items:items.map(clean),
        liveSessions:Object.values(LIVE).map(s=> ({sessionId:s.sessionId, name:s.name, pid:s.pid, status:s.status})), jobs:[],
        warnings:["Couldn’t read 2 entries in /private/tmp/claude-501 (permission denied). They are not listed."]};
      if(cmd === "sweep_detail"){ const it = byId(args.id); if(!it) throw "That item is not in the last scan. Rescan and try again."; return {id:it.id, children:children(it)}; }
      if(cmd === "sweep_listing"){ const it = byId(args.id); if(!it) throw "That item is not in the last scan. Rescan and try again."; return listing(it); }
      if(cmd === "sweep_delete"){
        const results = []; let freed = 0;
        (args.ids || []).forEach((id, k)=>{
          const it = byId(id);
          if(!it) return results.push({id, ok:false, bytes:0, reason:"Not part of the last scan."});
          if(it.severity === "in-use") return results.push({id, ok:false, bytes:0, reason:`In use by ${it.inUseBy[0].command} (pid ${it.inUseBy[0].pid}).`});
          if(args.fingerprints?.[k] !== it.fingerprint) return results.push({id, ok:false, bytes:0, reason:"Changed since the scan, so it was left alone."});
          if(it.partial) return results.push({id, ok:false, bytes:0, reason:"Too large to verify (the scan stopped at 2,000,000 entries), so Page Sweep won’t delete it. Remove it by hand."});
          if(it.flaky === "inuse") return results.push({id, ok:false, bytes:0, reason:"Now in use by node (pid 7011), so it was left alone."});
          if(it.flaky === "changed") return results.push({id, ok:false, bytes:0, reason:"Written to since the scan (it is still changing), so it was left alone."});
          freed += it.bytes; results.push({id, ok:true, bytes:it.bytes}); items = items.filter(x=> x.id !== id);
        });
        disk.free += freed;
        return {results, freedBytes:freed, diskFree:disk.free};
      }
      throw `Unknown command ${cmd}`;
    },
    async keyStatus(){ return true; },
    async ask(listingText){
      await new Promise(r=> setTimeout(r, 900));
      const it = items.find(x=> listingText.includes(L.tildify(x.path)));
      return {ok:true, text:ANSWERS[it?.source] || ANSWERS.job};
    },
  };
}
