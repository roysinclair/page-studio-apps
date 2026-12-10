/* ================= Page Sweep: the screen =================
   One screen: how full the disk is, how long the Mac has been up, a date range, and the old session data grouped by
   where it came from, each with a severity. Nothing is deleted until the confirmation. The date and selection rules are
   in logic.js (L); scanning and deleting are the Rust commands (core). Text from the scan or from Claude only ever
   goes in as text nodes, never as HTML. */
const view = document.getElementById("view");
const state = {
  phase:"loading",          // browser | loading | unsupported | error | ready
  error:"", overview:null, scan:null, items:[], now:Date.now(),
  range:L.anyTime(), preset:{kind:"older", n:7}, presetN:{uptime:5, older:7, newest:3},   // starts on "Older than 7 days" so the app never opens with everything ticked
  manual:new Map(),         // hand ticks and unticks: id -> bool (cleared on every scan: ids are only valid for one scan)
  filter:"range", open:new Set(), detail:new Map(), ask:new Map(), more:new Map(), collapsed:new Set(),
  keyOk:false, scanning:false, deleting:false, dirty:false,
};
let el = {};
const PAGE = 25;            // rows shown per group before "Show more"
const plural = (n, one, many)=> `${L.fmtCount(n)} ${n === 1 ? one : many || one + "s"}`;
const itemById = ()=> new Map(state.items.map(it=> [it.id, it]));
const selection = ()=> L.selectedItems(state.items, state.range, state.manual);

/* ---------------- loading ---------------- */
async function load(){
  if(state.scanning || state.deleting || !core) return;
  const first = state.phase !== "ready";
  state.scanning = true; state.error = "";
  if(first){ state.phase = "loading"; render(); } else setBusy(true);
  try{
    const ov = await core.call("sweep_overview");
    state.overview = ov; state.now = Number(ov.now) || Date.now();
    if(ov.platformSupported === false){ state.phase = "unsupported"; return; }
    const [scan, key] = await Promise.all([core.call("sweep_scan"), core.keyStatus()]);
    state.scan = scan; state.items = Array.isArray(scan.items) ? scan.items : []; state.keyOk = key;
    state.now = Number(scan.scannedAt) || state.now;
    state.manual = new Map(); state.open.clear(); state.detail.clear(); state.ask.clear(); state.more.clear();
    if(state.preset){ state.range = L.presetRange(state.preset.kind, state.preset.n, {now:state.now, bootTime:ov.bootTime}) || L.anyTime(); }   // "newest 3 days" moves with the clock
    state.phase = "ready";
  }catch(e){ state.phase = "error"; state.error = errText(e); }
  finally{ state.scanning = false; render(); }
}
function setBusy(b){ el.wrap?.classList.toggle("busy", b); fillHead(); }

/* ---------------- page frame ---------------- */
function render(){
  const top = view.querySelector(".viewBody")?.scrollTop || 0;
  el = {head:h("div",{class:"viewHead"}), wrap:h("div",{class:"wrap"})};
  const body = h("div",{class:"viewBody"}, el.wrap);
  view.replaceChildren(...(DEMO ? [demoBar()] : []), el.head, body);
  fillHead();
  if(state.phase === "browser") el.wrap.append(browserHero());
  else if(state.phase === "loading") el.wrap.append(h("div",{class:"empty"}, h("div",{class:"ic"}, h("span",{class:"spin big"})), h("b",{},"Looking through Claude’s folders…"), h("p",{},"Sizes and last-write dates come from the files themselves, so a big scan can take a little while.")));
  else if(state.phase === "unsupported") el.wrap.append(h("div",{class:"empty"}, h("div",{class:"ic"}, icon("info")), h("b",{},"Not supported on this system yet"), h("p",{},"Page Sweep can’t scan session data on Windows yet. It works on macOS and Linux.")));
  else if(state.phase === "error") el.wrap.append(h("div",{class:"note bad"}, icon("alert"), h("div",{}, h("b",{},"The scan didn’t work. "), state.error)), h("div",{class:"row", style:"margin-top:14px"}, h("button",{class:"btn primary", onclick:load}, icon("refresh"), "Try again")));
  else renderReady();
  body.scrollTop = top;
}
function renderReady(){
  Object.assign(el, {banner:h("div"), stats:h("div",{class:"stats"}), controls:h("section",{class:"panel"}), toolbar:h("div",{class:"toolbar"}), list:h("div",{class:"groups"}), bar:h("div",{class:"actionBar"})});
  el.wrap.append(el.banner, el.stats, el.controls, el.toolbar, el.list, el.bar, h("p",{class:"hint foot"}, "Page Sweep only touches Claude’s own session folders. Not affiliated with Anthropic."));
  fillBanner(); refreshRange();
}
function demoBar(){
  return h("div",{class:"demoBar"}, icon("info"), h("span",{}, h("b",{},"Demo"), " · made-up sessions and folders. Nothing is read from your computer, deleted or sent anywhere."), h("span",{class:"sp"}),
    h("a",{href:RELEASES, target:"_blank", rel:"noopener noreferrer"}, "Get the desktop app"), h("a",{href:location.pathname}, "Leave the demo"));
}
function fillHead(){
  const ready = state.phase === "ready" || (state.phase === "error");
  const keyText = DEMO ? "Demo: no key needed" : state.keyOk ? "Key in keychain" : "No API key";
  const keyTitle = DEMO ? "The demo answers Ask Claude with scripted text" : state.keyOk ? "Ask Claude uses your API key from the system keychain (shared with Page Aura and Page Orbit)" : "Ask Claude is off. Add your API key in Page Aura or Page Orbit: the apps share it in your system keychain.";
  el.head.replaceChildren(
    h("div",{class:"brand"}, h("div",{class:"mark"}, icon("mark")),
      h("div",{class:"tt"}, h("h1",{}, "Page ", h("em",{}, "Sweep")), h("div",{class:"sub"}, "Clear out old Claude session data without restarting your Mac"))),
    state.phase === "ready" ? h("span",{class:"keyState"+(DEMO || state.keyOk ? " ok" : ""), title:keyTitle}, h("span",{class:"d"}), h("span",{class:"kt"}, keyText)) : "",
    ready ? h("button",{class:"btn", disabled:state.scanning || state.deleting, onclick:load, title:"Look through the folders again"}, state.scanning ? h("span",{class:"spin"}) : icon("refresh"), state.scanning ? "Scanning…" : "Rescan") : "",
    h("button",{class:"iconBtn", title:"Toggle light / dark", "aria-label":"Toggle light or dark", onclick:()=>{ toggleTheme(); fillHead(); }}, icon(isDark() ? "sun" : "moon")));
}
function browserHero(){
  return h("div",{class:"hero"},
    h("div",{class:"note warn", style:"text-align:left;margin:0 0 20px"}, icon("alert"), h("div",{}, h("b",{},"Page Sweep needs the desktop app. "), "It looks at and deletes files on your computer, and a web page can’t do that. Open the demo to see how it works with made-up data.")),
    h("div",{class:"mk"}, icon("mark")),
    h("h1",{}, "Clear out old ", h("em",{}, "Claude data")),
    h("p",{}, "A Mac that stays on for weeks with many Claude agents running piles up scratch folders, temp files, background-task output and old transcripts. Most of it is only cleared by a restart. Page Sweep clears it by date, and tells you what each thing is and what you could lose before anything is deleted."),
    h("div",{class:"row", style:"justify-content:center"},
      h("a",{class:"btn primary", href:"?demo", style:"text-decoration:none"}, icon("play"), "Explore the demo"),
      h("a",{class:"btn", href:RELEASES, target:"_blank", rel:"noopener noreferrer", style:"text-decoration:none"}, icon("download"), "Get the desktop app")),
    h("div",{class:"steps"},
      h("div",{}, h("i",{},"01"), h("b",{},"See what’s there"), h("span",{},"Job scratch folders, session temp, scratchpads, transcripts and edit history, with size, age and who made them.")),
      h("div",{}, h("i",{},"02"), h("b",{},"Choose by date"), h("span",{},"Oldest days of uptime, older than N days, or a From and To you pick. Anything in use is protected.")),
      h("div",{}, h("i",{},"03"), h("b",{},"Delete with eyes open"), h("span",{},"Each item says what it is, what you’d lose and what could be affected. Deleting is permanent and checked again item by item."))),
    h("p",{class:"hint", style:"margin-top:26px"}, "Not affiliated with Anthropic."));
}

/* ---------------- warnings ---------------- */
function fillBanner(){
  const w = state.scan?.warnings || [];
  el.banner.replaceChildren(...(w.length ? [h("details",{class:"warnBox"}, h("summary",{}, icon("alert"), (w.length === 1 ? "1 thing" : plural(w.length, "thing")) + (w.length === 1 ? " couldn’t be read or was skipped" : " couldn’t be read or were skipped")), h("ul",{}, ...w.map(t=> h("li",{}, t))))] : []));
}

/* ---------------- the three tiles ---------------- */
function fillStats(){
  const ov = state.overview, sel = L.totals(selection()), found = L.totals(state.items);
  const disk = ov.disk || {}, sh = L.diskShares(disk, sel.bytes);
  const bar = h("div",{class:"diskBar", role:"img", "aria-label":`${L.fmtBytes(disk.free)} free of ${L.fmtBytes(disk.total)}`},
    h("i",{class:"used", style:`width:${sh.usedPct}%`}), h("i",{class:"would", style:`width:${sh.wouldFreePct}%`}), h("i",{class:"free", style:`width:${sh.freePct}%`}));
  el.stats.replaceChildren(
    h("div",{class:"tile disk"}, h("div",{class:"k"}, icon("disk"), "Disk"), h("div",{class:"v"}, L.fmtBytes(disk.free), h("small",{}, " free of " + L.fmtBytes(disk.total))), bar,
      h("div",{class:"s"}, sel.bytes ? `Deleting your selection would leave ${L.fmtBytes(Number(disk.free) + sel.bytes)} free` : "Tick items below to see how much space they would free")),
    h("div",{class:"tile", title:L.uptimeLine(ov.bootTime, state.now)}, h("div",{class:"k"}, icon("power"), "Mac up"), h("div",{class:"v"}, L.fmtUptime(ov.bootTime, state.now)),
      h("div",{class:"s"}, Number(ov.bootTime) > 0 ? "since " + L.fmtDateTime(ov.bootTime, state.now) : "boot time unknown")),
    h("div",{class:"tile sel"+(sel.count ? " on" : "")}, h("div",{class:"k"}, icon("trash"), "Selected"), h("div",{class:"v"}, L.fmtBytes(sel.bytes)),
      h("div",{class:"s"}, `${plural(sel.count, "item")} of ${L.fmtCount(state.items.length)} · ${L.fmtBytes(found.bytes)} found in all`)));
}

/* ---------------- date controls ---------------- */
function refreshRange(){ fillStats(); fillControls(); fillToolbar(); fillList(); fillBar(); }
function setRange(range, preset){ state.range = range; state.preset = preset || null; refreshRange(); }
function fillControls(){
  const r = state.range, ov = state.overview, err = L.rangeError(r), boot = Number(ov.bootTime) > 0;
  const from = h("input",{type:"date", class:"field date", value:L.dayString(r.from), "aria-label":"From date"});
  const to = h("input",{type:"date", class:"field date", value:r.to == null ? "" : L.dayString(r.to - 1), "aria-label":"To date"});
  const onDates = ()=> setRange(L.rangeFromDates(from.value, to.value), null);
  from.onchange = onDates; to.onchange = onDates;
  const preset = (kind, before, after, hint, disabled)=>{
    const on = state.preset?.kind === kind;
    const inp = h("input",{type:"number", min:1, max:3650, step:1, class:"field mini", value:state.presetN[kind], "aria-label":`${before.trim()} … ${after.trim()}`, disabled});
    const apply = ()=>{
      const n = L.clampDays(inp.value);
      if(n === null){ toast("Type a whole number of days, 1 or more"); inp.focus(); return; }
      state.presetN[kind] = n;
      const range = L.presetRange(kind, n, {now:state.now, bootTime:ov.bootTime});
      if(!range){ toast("That can’t be worked out here"); return; }
      setRange(range, {kind, n});
    };
    inp.onkeydown = (e)=>{ if(e.key === "Enter") apply(); };
    return h("div",{class:"preset"+(on ? " on" : ""), title:hint},
      h("span",{class:"pt"}, before, inp, after), h("button",{class:"btn sm"+(on ? " primary" : ""), disabled, onclick:apply}, on ? icon("check") : "", on ? "Applied" : "Apply"));
  };
  const matches = L.visibleItems(state.items, r, new Map(), "range").length;
  el.controls.replaceChildren(
    h("div",{class:"panelHead"}, h("h2",{}, "Choose by date"), h("span",{class:"hint"}, "An item matches when its last write is inside the range."), h("span",{class:"sp"}),
      h("button",{class:"btn sm ghost", disabled:L.isOpenRange(r), onclick:()=> setRange(L.anyTime(), null)}, icon("x"), "Any time")),
    h("div",{class:"dates"}, h("label",{}, "From", from), h("label",{}, "To", to)),
    h("div",{class:"presets"},
      preset("uptime", "Oldest ", " days of uptime", "Everything last written before your Mac had been up this many days, including anything from before the last restart.", !boot),
      preset("older", "Older than ", " days", "Everything last written more than this many days ago."),
      preset("newest", "Newest ", " days", "Everything last written within this many days.")),
    err ? h("div",{class:"err", style:"margin-top:10px"}, err)
      : h("div",{class:"match"}, h("b",{}, L.describeRange(r, state.now)), L.isOpenRange(r) ? " · every item matches, so every Low and Medium item is ticked. High ones, and ones too large to check, never are." : ` · ${plural(matches, "item")} match. Low and Medium items in range are ticked; High ones, and ones too large to check, never are.`));
}

/* ---------------- list toolbar ---------------- */
const filterLabel = (id)=> id === "range" ? `In range (${L.fmtCount(L.visibleItems(state.items, state.range, state.manual, "range").length)})` : `All items (${L.fmtCount(state.items.length)})`;
function fillToolbar(){
  el.toolbar.replaceChildren(
    h("div",{class:"miniSeg", role:"group", "aria-label":"Which items to list"}, ...["range", "all"].map(id=> h("button",{type:"button", "data-filter":id, class:state.filter === id ? "on" : "", onclick:()=>{ state.filter = id; fillToolbar(); fillList(); }}, filterLabel(id)))),
    h("span",{class:"sp"}),
    h("button",{class:"btn sm ghost", title:"Go back to the suggested ticks for this date range", onclick:()=>{ state.manual = new Map(); refreshSelectionUI(); fillList(); }}, icon("refresh"), "Reset ticks"),
    h("button",{class:"btn sm ghost", onclick:()=>{ for(const it of state.items) if(L.selectable(it)) L.setOverride(state.manual, it.id, false); refreshSelectionUI(); }}, icon("x"), "Untick all"));
}

/* ---------------- the list ---------------- */
function fillList(){
  const vis = L.visibleItems(state.items, state.range, state.manual, state.filter), groups = L.groupItems(vis);
  if(!state.items.length){
    el.list.replaceChildren(h("div",{class:"empty"}, h("div",{class:"ic"}, icon("check")), h("b",{},"Nothing to clear"), h("p",{},"No Claude session data was found in the places Page Sweep looks.")));
    return;
  }
  if(!groups.length){
    el.list.replaceChildren(h("div",{class:"empty"}, h("div",{class:"ic"}, icon("clock")), h("b",{},"Nothing in this date range"), h("p",{},"Change the dates, or show all items."),
      h("button",{class:"btn", onclick:()=>{ state.filter = "all"; fillToolbar(); fillList(); }}, "Show all items")));
    return;
  }
  el.list.replaceChildren(...groups.map(groupEl));
}
function groupTicks(g){
  const sel = g.items.filter(it=> L.isChecked(it, state.range, state.manual));
  return sel.length ? `${sel.length} of ${g.items.length} ticked · ${L.fmtBytes(L.totals(sel).bytes)}` : `${g.items.length} item${g.items.length === 1 ? "" : "s"}`;
}
function groupEl(g){
  const collapsed = state.collapsed.has(g.source), limit = state.more.get(g.source) || PAGE;
  const head = h("button",{class:"groupHead", "aria-expanded":!collapsed, onclick:()=>{ collapsed ? state.collapsed.delete(g.source) : state.collapsed.add(g.source); fillList(); }},
    h("span",{class:"gi"}, icon(SOURCE_ICONS[g.source] || "folder")), h("span",{class:"gt"}, g.label), h("span",{class:"gs"}, g.blurb), h("span",{class:"sp"}),
    h("span",{class:"gn", "data-ticks":g.source}, groupTicks(g)), h("span",{class:"gz"}, L.fmtBytes(g.bytes)), icon("chevD", "chev"));
  const rows = collapsed ? [] : g.items.slice(0, limit).map(itemEl);
  const more = !collapsed && g.items.length > limit ? [h("button",{class:"btn sm more", onclick:()=>{ state.more.set(g.source, limit + 50); fillList(); }}, `Show ${Math.min(50, g.items.length - limit)} more of ${g.items.length - limit}`)] : [];
  return h("section",{class:"group"+(collapsed ? " collapsed" : ""), "data-source":g.source, "data-count":g.items.length}, head, ...rows, ...more);
}
function toggleOpen(it){
  state.open.has(it.id) ? state.open.delete(it.id) : state.open.add(it.id);
  redrawRow(it);
  if(state.open.has(it.id)) fire(loadDetail(it));
}
function redrawRow(it){
  const old = [...el.list.querySelectorAll(".item")].find(r=> r.dataset.id === it.id);
  if(old) old.replaceWith(itemEl(it));
}
function itemEl(it){
  const sev = L.severityOf(it), open = state.open.has(it.id), checked = L.isChecked(it, state.range, state.manual), inRange = L.inRange(it.lastWrite, state.range);
  const cb = h("input",{type:"checkbox", class:"cb", checked, disabled:sev === "in-use", "aria-label":`Select ${it.label}`});
  cb.onchange = ()=>{ L.setOverride(state.manual, it.id, cb.checked); refreshSelectionUI(); };
  const owner = it.owner || {};
  const main = h("button",{class:"itemMain", "aria-expanded":open, onclick:()=> toggleOpen(it)},
    h("span",{class:"ic"}, icon(SOURCE_ICONS[it.source] || "folder")),
    h("span",{class:"tx"},
      h("span",{class:"t"}, it.label, it.partial ? h("span",{class:"chip ghost", title:"Too large to check completely, so Page Sweep won’t delete it"}, "partial") : ""),
      h("span",{class:"s"}, h("span",{class:"own"+(owner.live ? " live" : "")}, L.ownerText(owner)), h("span",{class:"mono", title:it.path}, L.tildify(it.path)))),
    sevChip(sev), h("span",{class:"sz"}, L.fmtBytes(it.bytes)), h("span",{class:"ago", title:L.fmtDateTime(it.lastWrite, state.now)}, L.fmtAgo(it.lastWrite, state.now)), icon("chevR", "chev"));
  return h("div",{class:`item sev-${sev}${checked ? " checked" : ""}${inRange ? "" : " out"}${open ? " open" : ""}`, "data-id":it.id},
    h("div",{class:"itemHead"},
      h("label",{class:"cbWrap", title: sev === "in-use" ? "In use right now, so it can’t be selected" : it.partial ? "Too large to check completely: Page Sweep will skip it even if ticked. Remove it by hand." : sev === "high" ? "High: tick it only if you are sure" : "Select for deletion"}, cb), main),
    open ? itemBody(it) : "");
}

/** Updates ticks, tiles and the bar without rebuilding the rows (so keyboard focus stays where it is). */
function refreshSelectionUI(){
  fillStats(); fillBar();
  el.toolbar.querySelectorAll("[data-filter]").forEach(b=> { b.textContent = filterLabel(b.dataset.filter); });
  const byId = itemById();
  for(const row of el.list.querySelectorAll(".item")){
    const it = byId.get(row.dataset.id); if(!it) continue;
    const on = L.isChecked(it, state.range, state.manual), cb = row.querySelector("input.cb");
    row.classList.toggle("checked", on); if(cb && cb.checked !== on) cb.checked = on;
  }
  for(const g of el.list.querySelectorAll(".group")){
    const src = g.dataset.source, items = L.visibleItems(state.items, state.range, state.manual, state.filter).filter(it=> (L.SOURCES.some(s=> s.id === it.source) ? it.source : "other") === src);
    const n = g.querySelector(".gn"); if(n) n.textContent = groupTicks({items});
  }
}

/* ---------------- one item opened ---------------- */
function itemBody(it){
  const d = state.detail.get(it.id), maxKid = Math.max(1, ...(d?.children || []).map(c=> Number(c.bytes) || 0));
  const kids = !d || d.status === "loading" ? h("div",{class:"hint"}, h("span",{class:"spin"}), " Looking inside…")
    : d.status === "error" ? h("div",{class:"err"}, d.error)
    : !d.children.length ? h("div",{class:"hint"}, "Nothing listed inside.")
    : h("div",{class:"kids"}, ...d.children.map(c=> {
        const row = h("div",{class:"kid"}, h("span",{class:"kn mono", title:c.name}, c.name), h("span",{class:"ks"}, L.fmtBytes(c.bytes)), h("span",{class:"kw"}, L.fmtAgo(c.lastWrite, state.now)));
        row.style.setProperty("--w", Math.max(1, Math.round((Number(c.bytes) || 0) / maxKid * 100)) + "%");
        return row; }));
  const why = (title, text, ic)=> h("div",{class:"why"}, h("h4",{}, icon(ic), title), h("p",{}, text || "—"));
  const by = it.inUseBy || [];
  return h("div",{class:"itemBody"},
    by.length ? h("div",{class:"note warn"}, icon("lock"), h("div",{}, h("b",{},"In use right now. "), "Open by " + by.map(p=> `${p.command} (pid ${p.pid})`).join(", ") + ". It can’t be selected until that stops.")) : "",
    h("div",{class:"whys"}, why("What it is", it.what, "info"), why("You’d lose", it.lose, "alert"), why("Knock-on", it.knockOn, "power")),
    h("dl",{class:"kv"},
      h("dt",{}, "Path"), h("dd",{}, h("span",{class:"mono"}, it.path), " ", h("button",{class:"iconBtn sm", title:"Copy the path", "aria-label":"Copy the path", onclick:()=> copyText(it.path)}, icon("copy"))),
      h("dt",{}, "Size"), h("dd",{}, `${L.fmtBytes(it.bytes)} on disk · ${plural(it.files, "file")}`, it.partial ? " (too large to check completely: the scan stopped at 2,000,000 entries, so the real size and date may be larger. Page Sweep won’t delete it; remove it by hand.)" : ""),
      h("dt",{}, "Last write"), h("dd",{}, `${L.fmtDateTime(it.lastWrite, state.now)} · ${L.fmtAgo(it.lastWrite, state.now)}`),
      h("dt",{}, "Owner"), h("dd",{}, L.ownerText(it.owner))),
    h("div",{class:"sub2"}, h("h4",{}, "Largest inside"), kids),
    askPanel(it));
}
async function loadDetail(it){
  if(state.detail.has(it.id)) return;
  state.detail.set(it.id, {status:"loading"}); redrawRow(it);
  try{ const r = await core.call("sweep_detail", {id:it.id}); state.detail.set(it.id, {status:"ok", children:Array.isArray(r?.children) ? r.children : []}); }
  catch(e){ state.detail.set(it.id, {status:"error", error:errText(e)}); }
  redrawRow(it);
}

/* ---------------- Ask Claude ---------------- */
function setAsk(it, v){ state.ask.set(it.id, v); redrawRow(it); }
function askPanel(it){
  const a = state.ask.get(it.id) || {phase:"idle"}, req = a.listing != null ? L.askRequest(a.listing) : null;
  const head = h("div",{class:"askHead"}, icon("sparkle"), h("b",{}, "Ask Claude"), h("span",{class:"hint"}, "optional"));
  let body;
  if(a.phase === "idle" || a.phase === "cancelled"){
    body = [h("p",{class:"hint"}, "Claude can read a short listing of this item (names, sizes and dates, never file contents) and say what it is and whether deleting it is safe. You see exactly what would be sent first."),
      h("div",{class:"row"}, h("button",{class:"btn sm", disabled:!(state.keyOk || DEMO), onclick:()=> fire(askStart(it))}, icon("sparkle"), "Ask Claude about this"),
        !(state.keyOk || DEMO) ? h("span",{class:"hint"}, "Needs your API key. Add it in Page Aura or Page Orbit: the apps share it in your system keychain.") : "")];
  } else if(a.phase === "listing"){
    body = [h("div",{class:"hint"}, h("span",{class:"spin"}), " Preparing the listing…")];
  } else if(a.phase === "preview"){
    body = [h("p",{class:"hint"}, DEMO ? "In the real app this exact text is what would be sent to api.anthropic.com. In the demo nothing is sent." : `This exact text is what will be sent to api.anthropic.com (model ${req.model}, answer capped at ${req.max_tokens} tokens). Names, sizes and dates only: no file contents.`),
      h("div",{class:"pvLabel"}, "Instruction"), h("pre",{class:"listing"}, req.system),
      h("div",{class:"pvLabel"}, "Listing"), h("pre",{class:"listing"}, req.messages[0].content),
      h("div",{class:"row", style:"margin-top:10px"}, h("button",{class:"btn sm primary", onclick:()=> fire(askSend(it))}, icon("sparkle"), DEMO ? "Show a sample answer" : "Send to Claude"), h("button",{class:"btn sm ghost", onclick:()=> setAsk(it, {phase:"cancelled"})}, "Cancel"))];
  } else if(a.phase === "sending"){
    body = [h("div",{class:"hint"}, h("span",{class:"spin"}), " Asking Claude…")];
  } else if(a.phase === "done"){
    body = [h("div",{class:"answer"}, a.text), h("p",{class:"hint"}, "Claude only saw the listing above and can be wrong. Check before deleting."),
      h("div",{class:"row"}, h("button",{class:"btn sm ghost", onclick:()=> setAsk(it, {phase:"idle"})}, "Ask again"))];
  } else {
    body = [h("div",{class:"err"}, a.error), h("div",{class:"row", style:"margin-top:8px"}, h("button",{class:"btn sm", onclick:()=> setAsk(it, {phase:"preview", listing:a.listing})}, "Back to the listing"))];
  }
  return h("div",{class:"askBox"}, head, ...body);
}
async function askStart(it){
  setAsk(it, {phase:"listing"});
  try{ const listing = await core.call("sweep_listing", {id:it.id}); setAsk(it, {phase:"preview", listing:String(listing ?? "")}); }
  catch(e){ setAsk(it, {phase:"error", error:errText(e)}); }
}
async function askSend(it){
  const a = state.ask.get(it.id); if(!a?.listing) return;
  setAsk(it, {phase:"sending", listing:a.listing});
  try{
    const r = await core.ask(a.listing);
    setAsk(it, r.ok ? {phase:"done", listing:a.listing, text:r.text} : {phase:"error", listing:a.listing, error:r.error});
  }catch(e){ setAsk(it, {phase:"error", listing:a.listing, error:errText(e)}); }
}

/* ---------------- delete ---------------- */
function fillBar(){
  const sel = selection(), t = L.totals(sel), busy = state.scanning || state.deleting;
  el.bar.replaceChildren(
    h("div",{class:"barTx"}, h("b",{}, t.count ? `${plural(t.count, "item")} selected · ${L.fmtBytes(t.bytes)}` : "Nothing selected"), h("span",{class:"hint"}, "Deleting is permanent. Nothing goes to the Bin.")),
    h("span",{class:"sp"}),
    h("button",{class:"btn danger", disabled:!t.count || busy, onclick:confirmDelete}, icon("trash"), "Delete…"));
}
function riskList(title, cls, list){
  if(!list.length) return "";
  return h("div",{class:"risk"}, h("h3",{}, h("span",{class:"chip "+cls}, title), ` ${plural(list.length, "item")}, named here so nothing surprises you`),
    h("ul",{class:"riskList"}, ...list.map(r=> h("li",{}, h("span",{class:"rl"}, r.label), h("span",{class:"rs"}, (L.SOURCES.find(s=> s.id === r.source)?.label || ""), " · ", L.fmtBytes(r.bytes))))));
}
function confirmDelete(){
  const sel = selection(); if(!sel.length || state.deleting) return;
  const sum = L.confirmSummary(sel);
  const ack = h("input",{type:"checkbox"});
  const go = h("button",{class:"btn danger", disabled:sum.needsAck, onclick:()=> fire(runDelete(bg, sel))}, icon("trash"), `Delete ${plural(sum.count, "item")} permanently`);
  ack.onchange = ()=>{ go.disabled = !ack.checked; };
  const bg = modal(h("div",{class:"modal wide"},
    h("h2",{}, `Delete ${plural(sum.count, "item")} permanently?`),
    h("p",{class:"lead"}, `This frees about ${L.fmtBytes(sum.bytes)} (${plural(sum.files, "file")}). Deleting is permanent: nothing goes to the Bin, because moving to the Bin on the same disk frees no space. It can’t be undone.`),
    riskList("High", "bad", sum.high), riskList("Medium", "warn", sum.medium),
    sum.low ? h("p",{class:"hint", style:"margin:12px 0 0"}, `${plural(sum.low, "Low-risk item")}: its owner is not running, or it is old and has no owner.`) : "",
    sum.partial ? h("p",{class:"hint", style:"margin:6px 0 0"}, `${plural(sum.partial, "item")} ${sum.partial === 1 ? "is" : "are"} too large to check completely (the scan stopped at 2,000,000 entries). Page Sweep will skip ${sum.partial === 1 ? "it" : "them"} and tell you; remove ${sum.partial === 1 ? "it" : "them"} by hand.`) : "",
    h("p",{class:"hint", style:"margin:12px 0 0"}, "Each item is checked again just before it is deleted. If it is in use now, or changed since the scan, it is skipped and you are told why."),
    sum.needsAck ? h("label",{class:"check ackRow"}, ack, "I have read the High and Medium items above and want them deleted.") : "",
    h("div",{class:"actions"}, h("button",{class:"btn", onclick:()=> bg.close()}, "Cancel"), go)),
    ()=>{ if(state.dirty){ state.dirty = false; fire(load()); } });   // after a delete has run, however the window is closed, look again
  setTimeout(()=> (sum.needsAck ? ack : go).focus());
}
async function runDelete(bg, sel){
  state.deleting = true; bg.locked = true; fillBar(); fillHead();
  const panel = bg.querySelector(".modal");
  panel.replaceChildren(h("h2",{}, "Deleting…"), h("p",{class:"lead"}, h("span",{class:"spin"}), ` ${plural(sel.length, "item")}. Large folders can take a little while. Please keep this window open.`));
  let res = null, failure = "";
  try{ res = await core.call("sweep_delete", {ids:sel.map(it=> it.id), fingerprints:sel.map(it=> it.fingerprint)}); }
  catch(e){ failure = errText(e); }
  state.deleting = false; bg.locked = false; state.dirty = true;
  const done = ()=> bg.close();
  if(failure){
    panel.replaceChildren(h("h2",{}, "Deleting stopped"), h("div",{class:"note bad"}, icon("alert"), h("div",{}, failure, " Some items may already have been deleted, so Page Sweep will scan again.")),
      h("div",{class:"actions"}, h("button",{class:"btn primary", onclick:done}, "Scan again")));
    return;
  }
  const sum = L.summariseResults(res.results, sel), skipped = sum.rows.filter(r=> !r.ok), okRows = sum.rows.filter(r=> r.ok);
  if(Number.isFinite(Number(res.diskFree))) state.overview.disk = {...state.overview.disk, free:Number(res.diskFree)};
  const row = (r)=> h("li",{class:r.ok ? "ok" : "skip"}, icon(r.ok ? "check" : "alert"), h("span",{class:"rl"}, r.label, h("small",{}, [L.SOURCES.find(x=> x.id === r.source)?.label, r.reason].filter(Boolean).join(" · "))), h("span",{class:"rs"}, r.ok ? L.fmtBytes(r.bytes) : "skipped"));
  const text = L.resultText(res, sum);
  panel.replaceChildren(
    h("h2",{}, text.heading),
    h("p",{class:"lead"}, text.lead),
    skipped.length ? h("div",{class:"risk"}, h("h3",{}, "Skipped: left alone"), h("ul",{class:"results"}, ...skipped.map(row))) : "",
    okRows.length ? h("details",{class:"doneList", open:!skipped.length}, h("summary",{}, `Deleted (${okRows.length})`), h("ul",{class:"results"}, ...okRows.map(row))) : "",
    h("p",{class:"hint"}, "Every deletion is also written to sweep-log.jsonl in the app’s data folder."),
    h("div",{class:"actions"}, h("button",{class:"btn primary", onclick:done}, icon("check"), "Done")));
  bg.querySelector(".btn.primary")?.focus();
}

/* ---------------- start ---------------- */
window.addEventListener("unhandledrejection", e=> toast(errText(e.reason), 6000));
/** Starts a promise without waiting for it, and shows a failure instead of losing it. */
function fire(p){ Promise.resolve(p).catch(e=> toast(errText(e), 6000)); }
if(MODE === "browser"){ state.phase = "browser"; render(); }
else fire(load());
