/* Page Sweep logic: the pure date, preset, selection and formatting rules behind the screen (docs/sweep/design.md).
   Classic script, no DOM touched at load, nothing here reads the clock: every function that needs "now" or the boot
   time takes it as an argument, so Node can test it. Built into page-sweep.html as a classic inline script with the id
   "sweep-logic" and exported as window.SweepLogic (browser) and module.exports (Node: require this file, or read the block out of the page).

   Times are milliseconds since the epoch. Dates shown or typed are in the computer's local time zone.
   A "range" is {from, to}: from <= lastWrite < to, and null means no bound. {from:null, to:null} is "any time".
   A "manual" map holds what the user ticked or unticked by hand: id -> true | false. Anything not in it follows the defaults.
   An item is {id, source, path, label, bytes, files, lastWrite, partial, owner, inUseBy, severity, what, lose, knockOn, fingerprint}
   as sweep_scan returns it.

   Signatures
     constants    DAY, HOUR, MIN, SOURCES, SEVERITIES, ASK_MODEL, ASK_SYSTEM, ASK_MAX_TOKENS
     days         clampDays(v) -> int 1..3650 | null        parseDay("YYYY-MM-DD") -> local midnight ms | null
                  dayString(ms) -> "YYYY-MM-DD" | ""         startOfDay(ms) -> ms
     ranges       rangeFromDates(fromStr, toStr) -> {from, to}      (From = start of that day, To = end of that day)
                  presetRange(kind, n, {now, bootTime}) -> {from, to, kind, n} | null     kind: "uptime" | "older" | "newest"
                  anyTime() -> {from:null, to:null}   isOpenRange(range)   rangeError(range) -> string | ""
                  inRange(lastWrite, range) -> bool          describeRange(range, now) -> string
     severity     severityOf(item) -> "in-use"|"high"|"medium"|"low"     severityLabel(sev)     selectable(item)
     selection    defaultChecked(item, range)   isChecked(item, range, manual)   setOverride(manual, id, bool)
                  selectedItems(items, range, manual)   visibleItems(items, range, manual, filter)   totals(list)
     grouping     groupItems(items) -> [{source, label, blurb, items, count, bytes}]
     delete       confirmSummary(selected) -> {count, bytes, files, high, medium, low, partial, needsAck}
                  summariseResults(results, items) -> {deleted, skipped, bytes, rows}
                  resultText(res, sum) -> {heading, lead}      (the result screen's first lines, from sweep_delete's reply and summariseResults)
     disk         diskShares(disk, selectedBytes) -> {usedPct, wouldFreePct, freePct}
     text         fmtBytes(n)  fmtCount(n)  fmtUptime(bootTime, now)  uptimeLine(bootTime, now)  fmtAgo(ms, now)
                  fmtIdle(ms)  fmtDate(ms, now)  fmtDateTime(ms, now)  ownerText(owner)  tildify(path)
     ask          askRequest(listing) -> request body   parseAskResponse(status, text) -> {ok, text} | {ok:false, error} */
(function(){
"use strict";

const MIN = 60e3, HOUR = 36e5, DAY = 864e5;
const MONTHS = ["Jan","Feb","Mar","Apr","May","Jun","Jul","Aug","Sep","Oct","Nov","Dec"];
const WEEKDAYS = ["Sun","Mon","Tue","Wed","Thu","Fri","Sat"];

/** The kinds of item, in the order they are shown. */
const SOURCES = [
  {id:"job",          label:"Job scratch",       blurb:"Scratch folders of background jobs (~/.claude/jobs/…/tmp)"},
  {id:"session-temp", label:"Session temp",      blurb:"Per-session temp folders: background-task output and scratchpads"},
  {id:"scratchpad",   label:"Scratchpads",       blurb:"Scratchpad folders of Claude sessions"},
  {id:"loose",        label:"Loose temp files",  blurb:"Diffs, outputs and cache markers left in Claude’s temp folder"},
  {id:"transcript",   label:"Transcripts",       blurb:"Saved conversations (~/.claude/projects): deleting one means you can no longer resume it"},
  {id:"file-history", label:"Edit history",      blurb:"Copies Claude kept so it could undo edits (~/.claude/file-history)"},
];
const SEVERITIES = {
  "in-use": {label:"In use", rank:0},
  "high":   {label:"High",   rank:1},
  "medium": {label:"Medium", rank:2},
  "low":    {label:"Low",    rank:3},
};

/* ---------------- days ---------------- */

/** A whole number of days from what was typed, 1 to 3650, or null. */
function clampDays(v){
  if(v === null || v === undefined || (typeof v === "string" && v.trim() === "")) return null;
  const n = Math.floor(Number(v));
  return Number.isFinite(n) && n >= 1 ? Math.min(n, 3650) : null;
}
/** "YYYY-MM-DD" (a date input's value) -> midnight local time that day, or null. Impossible dates such as 2026-02-30 give null. */
function parseDay(str){
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(String(str ?? "").trim());
  if(!m) return null;
  const y = +m[1], mo = +m[2], d = +m[3], dt = new Date(y, mo - 1, d);
  return dt.getFullYear() === y && dt.getMonth() === mo - 1 && dt.getDate() === d ? dt.getTime() : null;
}
const pad2 = (n)=> String(n).padStart(2, "0");
/** Local "YYYY-MM-DD" for a date input, or "" for no value. */
function dayString(ms){
  if(ms === null || ms === undefined || !Number.isFinite(Number(ms))) return "";
  const d = new Date(Number(ms));
  return `${String(d.getFullYear()).padStart(4, "0")}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}
function startOfDay(ms){ const d = new Date(ms); return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(); }
/** Midnight at the end of that local day (the start of the next one). Built from the calendar, so a 23 or 25 hour day is right. */
function endOfDay(ms){ const d = new Date(ms); return new Date(d.getFullYear(), d.getMonth(), d.getDate() + 1).getTime(); }

/* ---------------- ranges ---------------- */

const anyTime = ()=> ({from:null, to:null});
const isOpenRange = (r)=> !r || (r.from == null && r.to == null);

/** From/To pickers: From is the start of its day, To is the end of its day, so both days are included. An empty or invalid box is no bound. */
function rangeFromDates(fromStr, toStr){
  const f = parseDay(fromStr), t = parseDay(toStr);
  return {from: f, to: t === null ? null : endOfDay(t)};
}
/** The three presets. Plain millisecond maths (a day is 24 hours); the exact cut-off is shown to the user as text.
      uptime: oldest N days of uptime  -> last written before boot + N days (so anything from before the restart counts)
      older:  older than N days        -> last written before now - N days
      newest: newest N days            -> last written since now - N days
    Returns null for an unusable N, or for "uptime" when the boot time is unknown. */
function presetRange(kind, n, ctx){
  const days = clampDays(n), now = Number(ctx?.now), boot = Number(ctx?.bootTime);
  if(days === null || !Number.isFinite(now)) return null;
  if(kind === "uptime"){ if(!(boot > 0)) return null; return {from:null, to:boot + days * DAY, kind, n:days}; }
  if(kind === "older")  return {from:null, to:now - days * DAY, kind, n:days};
  if(kind === "newest") return {from:now - days * DAY, to:null, kind, n:days};
  return null;
}
/** "" when the range is usable, otherwise a short reason (From after To). */
function rangeError(r){
  if(r && r.from != null && r.to != null && r.from >= r.to) return "The From date is after the To date, so nothing matches.";
  return "";
}
/** from <= lastWrite < to. An item with no usable date matches only "any time". */
function inRange(lastWrite, r){
  if(isOpenRange(r)) return true;
  const t = Number(lastWrite);
  if(lastWrite === null || lastWrite === undefined || !Number.isFinite(t)) return false;
  return (r.from == null || t >= r.from) && (r.to == null || t < r.to);
}
function describeRange(r, now){
  if(isOpenRange(r)) return "Any time";
  if(r.from != null && r.to != null) return `Last written from ${fmtDateTime(r.from, now)} to ${fmtDateTime(r.to, now)}`;
  if(r.to != null) return `Last written before ${fmtDateTime(r.to, now)}`;
  return `Last written since ${fmtDateTime(r.from, now)}`;
}

/* ---------------- severity and selection ---------------- */

/** The severity from the scan; an item with a process using it is "in use" whatever else it says. */
function severityOf(item){
  if(item && Array.isArray(item.inUseBy) && item.inUseBy.length) return "in-use";
  return item && SEVERITIES[item.severity] ? item.severity : "high";   // anything unknown is treated as the careful choice
}
const severityLabel = (sev)=> (SEVERITIES[sev] || SEVERITIES.high).label;
/** In-use items can never be selected, not even by hand. */
const selectable = (item)=> severityOf(item) !== "in-use";
/** Ticked on its own: Low and Medium inside the range (with "any time" every item is in range). High is never ticked for you,
    and neither is a partial item (too large to check completely): the core will not delete it, so it is left for you to remove by hand. */
function defaultChecked(item, range){
  const sev = severityOf(item);
  return (sev === "low" || sev === "medium") && !item.partial && inRange(item.lastWrite, range);
}
function overrideOf(manual, id){
  if(!manual) return undefined;
  const v = manual instanceof Map ? manual.get(id) : manual[id];
  return typeof v === "boolean" ? v : undefined;
}
/** What the checkbox shows: a hand choice wins over the defaults, but an in-use item is never ticked. */
function isChecked(item, range, manual){
  if(!selectable(item)) return false;
  const o = overrideOf(manual, item.id);
  return o === undefined ? defaultChecked(item, range) : o;
}
/** Records a hand choice (mutates and returns the Map). */
function setOverride(manual, id, checked){ manual.set(id, !!checked); return manual; }
const selectedItems = (items, range, manual)=> items.filter(it=> isChecked(it, range, manual));
/** What the list shows: "range" = items inside the range plus anything ticked by hand; "all" = everything. */
function visibleItems(items, range, manual, filter){
  if(filter === "all") return items;
  return items.filter(it=> inRange(it.lastWrite, range) || isChecked(it, range, manual));
}
function totals(list){
  let bytes = 0, files = 0;
  for(const it of list){ bytes += Number(it.bytes) || 0; files += Number(it.files) || 0; }
  return {count:list.length, bytes, files};
}

/* ---------------- grouping ---------------- */

/** Items grouped by source in the order of SOURCES (unknown sources last), each group largest first. Empty groups are left out. */
function groupItems(items){
  const by = new Map();
  for(const it of items){ const k = SOURCES.some(s=>s.id === it.source) ? it.source : "other"; if(!by.has(k)) by.set(k, []); by.get(k).push(it); }
  const order = [...SOURCES, {id:"other", label:"Other", blurb:""}];
  return order.filter(s=> by.has(s.id)).map(s=>{
    const list = by.get(s.id).slice().sort((a, b)=> (Number(b.bytes) || 0) - (Number(a.bytes) || 0) || (Number(a.lastWrite) || 0) - (Number(b.lastWrite) || 0));
    return {source:s.id, label:s.label, blurb:s.blurb, items:list, count:list.length, bytes:totals(list).bytes};
  });
}

/* ---------------- deleting ---------------- */

/** What the confirmation says: count and size, and by name every High and Medium item (largest first). Low items are only counted. */
function confirmSummary(selected){
  const t = totals(selected), pick = (sev)=> selected.filter(it=> severityOf(it) === sev).sort((a, b)=> (Number(b.bytes) || 0) - (Number(a.bytes) || 0))
    .map(it=> ({id:it.id, label:it.label, severity:sev, bytes:Number(it.bytes) || 0, source:it.source}));
  const high = pick("high"), medium = pick("medium");
  return {count:t.count, bytes:t.bytes, files:t.files, high, medium, low:selected.filter(it=> severityOf(it) === "low").length,
    partial:selected.filter(it=> it.partial).length, needsAck: high.length + medium.length > 0};
}
/** The outcome of sweep_delete as rows: ok items are deleted, the rest were skipped with a reason. */
function summariseResults(results, items){
  const byId = new Map((items || []).map(it=> [it.id, it]));
  const rows = (results || []).map(r=>{
    const it = byId.get(r.id);
    return {id:r.id, label: it?.label || r.id, source: it?.source || "", severity: it ? severityOf(it) : "", ok: !!r.ok, bytes: Number(r.bytes) || 0, reason: r.ok ? "" : String(r.reason || "Skipped")};
  });
  const done = rows.filter(r=> r.ok);
  return {deleted:done.length, skipped:rows.length - done.length, bytes:done.reduce((s, r)=> s + r.bytes, 0), rows};
}

/** The first lines of the result screen. "Freed X" comes from the disk's own free space, read before and after on every disk the
    items were on. When that shows no gain although items were deleted (other programs wrote to the disk meanwhile), it says
    what was deleted by size instead of claiming nothing was freed. */
function resultText(res, sum){
  const freed = Number(res?.freedBytes) || 0, n = sum?.deleted || 0, skipped = sum?.skipped || 0;
  const items = (k)=> `${fmtCount(k)} ${k === 1 ? "item" : "items"}`;
  const heading = freed > 0 ? `Freed ${fmtBytes(freed)}` : n > 0 ? `Deleted ${items(n)}` : "Nothing was deleted";
  const bySize = freed <= 0 && n > 0 ? ` (about ${fmtBytes(sum.bytes)} by size; the disk’s free space also changed from other activity, so it can’t show the gain)` : "";
  const free = Number.isFinite(Number(res?.diskFree)) && res?.diskFree !== null && res?.diskFree !== undefined ? ` The disk now has ${fmtBytes(res.diskFree)} free, measured after the delete.` : "";
  return {heading, lead:`${items(n)} deleted${bySize}${skipped ? `, ${items(skipped)} skipped` : ""}.${free}`};
}

/* ---------------- disk ---------------- */

/** Shares of the disk bar in percent: used after the selection is deleted, what the selection would free, and what is free now. */
function diskShares(disk, selectedBytes){
  const total = Number(disk?.total), free = Number(disk?.free);
  if(!(total > 0) || !Number.isFinite(free)) return {usedPct:0, wouldFreePct:0, freePct:0};
  const used = Math.max(0, total - free), would = Math.min(Math.max(0, Number(selectedBytes) || 0), used);
  const pct = (b)=> Math.round(b / total * 10000) / 100;
  return {usedPct:pct(used - would), wouldFreePct:pct(would), freePct:pct(Math.min(free, total))};
}

/* ---------------- text ---------------- */

/** Decimal units, like Finder and Disk Utility: 1 GB = 1,000,000,000 bytes. Three significant figures. */
function fmtBytes(n){
  n = Number(n);
  if(!Number.isFinite(n) || n < 0) return "—";
  if(n < 1000) return `${Math.round(n)} B`;
  const units = ["KB","MB","GB","TB","PB"];
  let v = n, i = -1;
  const show = (x)=> x >= 99.95 ? x.toFixed(0) : x >= 9.995 ? x.toFixed(1) : x.toFixed(2);
  do{ v /= 1000; i++; }while(Number(show(v)) >= 1000 && i < units.length - 1);
  return `${show(v)} ${units[i]}`;
}
/** 12345 -> "12,345". */
function fmtCount(n){
  n = Number(n);
  return Number.isFinite(n) ? String(Math.round(n)).replace(/\B(?=(\d{3})+(?!\d))/g, ",") : "—";
}
const plural = (n, one, many)=> `${n} ${n === 1 ? one : many || one + "s"}`;
/** How long the Mac has been up: whole days from a day on, otherwise hours or minutes. */
function fmtUptime(bootTime, now){
  const ms = Number(now) - Number(bootTime);
  if(!Number.isFinite(ms) || ms < 0) return "—";
  if(ms < MIN) return "under a minute";
  if(ms < HOUR) return plural(Math.floor(ms / MIN), "minute");
  if(ms < DAY) return plural(Math.floor(ms / HOUR), "hour");
  return plural(Math.floor(ms / DAY), "day");
}
function uptimeLine(bootTime, now){
  if(!(Number(bootTime) > 0)) return "Mac uptime unknown";
  return `Mac up ${fmtUptime(bootTime, now)} (since ${fmtDateTime(bootTime, now)})`;
}
/** "Thu 3 Dec", with the year when it is not this year. */
function fmtDate(ms, now){
  const d = new Date(Number(ms));
  if(!Number.isFinite(d.getTime())) return "—";
  const y = Number.isFinite(Number(now)) && new Date(Number(now)).getFullYear() === d.getFullYear() ? "" : ` ${d.getFullYear()}`;
  return `${WEEKDAYS[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]}${y}`;
}
/** "Thu 3 Dec, 14:30" (24-hour). */
function fmtDateTime(ms, now){
  const d = new Date(Number(ms));
  if(!Number.isFinite(d.getTime())) return "—";
  return `${fmtDate(ms, now)}, ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}
/** Short "how long ago": "just now", "5 min ago", "3 h ago", "2 d ago", then the date. */
function fmtAgo(ms, now){
  const t = Number(ms), n = Number(now);
  if(ms === null || ms === undefined || !Number.isFinite(t) || !Number.isFinite(n)) return "—";
  const age = n - t;
  if(age < 90e3) return "just now";
  if(age < HOUR) return `${Math.round(age / MIN)} min ago`;
  if(age < DAY) return `${Math.round(age / HOUR)} h ago`;
  if(age < 14 * DAY) return `${Math.round(age / DAY)} d ago`;
  return fmtDate(t, n);
}
/** A duration idle: "5 min", "30 h", "4 d". */
function fmtIdle(ms){
  ms = Number(ms);
  if(!Number.isFinite(ms) || ms < 0) return "";
  if(ms < HOUR) return `${Math.max(1, Math.round(ms / MIN))} min`;
  if(ms < 2 * DAY) return `${Math.round(ms / HOUR)} h`;
  return `${Math.round(ms / DAY)} d`;
}
/** One line about an item's owner, from the scan's owner object. */
function ownerText(owner){
  if(!owner || owner.kind === "unknown" || !owner.kind) return "Owner unknown";
  const what = owner.kind === "job" ? "Job" : "Session";
  const name = owner.name ? `${what} “${owner.name}”` : `${what} ${owner.kind === "job" ? owner.jobId || "" : owner.sessionId || ""}`.trim();
  if(!owner.live) return `${name} · not running`;
  const st = owner.status ? ` (${owner.status}${owner.idleMs ? ` ${fmtIdle(owner.idleMs)}` : ""})` : "";
  return `${name} · running${st}`;
}
/** Shortens a home folder to ~ for display: /Users/you/x -> ~/x. */
const tildify = (path)=> String(path ?? "").replace(/^\/(?:Users|home)\/[^/]+(?=\/|$)/, "~");

/* ---------------- Ask Claude ---------------- */

const ASK_MODEL = "claude-sonnet-5-5";
const ASK_MAX_TOKENS = 400;
const ASK_SYSTEM = "You help someone decide whether it is safe to delete a folder of old Claude Code session data on their computer. " +
  "You are given only a listing of names, sizes and dates (never file contents) and, when known, a short description of the job or session that made it. " +
  "Answer in at most five short sentences, in plain English: what this most likely is, what could be lost that is not kept anywhere else, and what could be affected if something is still running. " +
  "Say so plainly when the listing is not enough to tell. Do not ask for file contents.";
/** The exact request Ask Claude sends. The screen shows these same strings before anything is sent. */
function askRequest(listing){
  return {model:ASK_MODEL, max_tokens:ASK_MAX_TOKENS, system:ASK_SYSTEM, messages:[{role:"user", content:String(listing ?? "")}]};
}
/** The Messages API reply as {ok, text}, or {ok:false, error} in plain words. */
function parseAskResponse(status, text){
  let body = null;
  try{ body = JSON.parse(text); }catch{ /* not JSON: handled below */ }
  if(status >= 200 && status < 300 && body && Array.isArray(body.content)){
    const out = body.content.filter(b=> b && b.type === "text" && typeof b.text === "string").map(b=> b.text).join("\n").trim();
    return out ? {ok:true, text:out} : {ok:false, error:"Claude sent back no text."};
  }
  const msg = body?.error?.message || "";
  if(status === 401) return {ok:false, error:"Your API key was rejected (401). Check it in Page Aura or Page Orbit."};
  if(status === 429) return {ok:false, error:"Rate limited (429). Wait a moment and try again."};
  if(status === 529 || status === 503) return {ok:false, error:"Anthropic’s service is busy right now. Try again in a moment."};
  return {ok:false, error: msg ? `${msg}${status ? ` (${status})` : ""}` : `The request failed${status ? ` (${status})` : ""}.`};
}

const SweepLogic = {
  MIN, HOUR, DAY, SOURCES, SEVERITIES, ASK_MODEL, ASK_SYSTEM, ASK_MAX_TOKENS,
  clampDays, parseDay, dayString, startOfDay, endOfDay,
  rangeFromDates, presetRange, anyTime, isOpenRange, rangeError, inRange, describeRange,
  severityOf, severityLabel, selectable, defaultChecked, isChecked, setOverride, selectedItems, visibleItems, totals,
  groupItems, confirmSummary, summariseResults, resultText, diskShares,
  fmtBytes, fmtCount, fmtUptime, uptimeLine, fmtAgo, fmtIdle, fmtDate, fmtDateTime, ownerText, tildify,
  askRequest, parseAskResponse,
};
if(typeof window !== "undefined") window.SweepLogic = SweepLogic;
if(typeof module !== "undefined" && module.exports) module.exports = SweepLogic;
})();
