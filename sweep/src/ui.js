/* ================= Page Sweep: small UI helpers =================
   The same helpers Page Orbit uses (h, icon, modal, toast), cut down to what this app needs.
   Text from the scan or from Claude only ever goes in as text nodes (h() and textContent), never as HTML. */
const L = window.SweepLogic;     // the pure rules: sweep/src/logic.js, built into the page as the "sweep-logic" script block
const RELEASES = "https://github.com/roysinclair/page-studio-apps/releases/latest";
const DEMO = (()=>{ try{ return new URLSearchParams(location.search).has("demo"); }catch{ return false; } })();

/* ---- icons: static strings only, never built from data ---- */
const ICONS = {
  // the Page Sweep mark: a broom at 45 degrees (same shapes as docs/sweep/logo.svg)
  mark:'<g fill="currentColor" stroke="none"><g transform="rotate(42 12 12)"><rect x="10.8" y="1.2" width="2.4" height="10.4" rx="1.2"/><path d="M8 10.4h8l1.3 3.2H6.7z"/><path d="M6.4 14.6h11.2l1.1 7H5.3z" opacity=".62"/></g><circle cx="5" cy="5.2" r="1.35"/><circle cx="19.4" cy="19.4" r="1.1" opacity=".6"/></g>',
  refresh:'<path d="M20 11a8 8 0 0 0-14.5-4.5L4 8"/><path d="M4 4v4h4"/><path d="M4 13a8 8 0 0 0 14.5 4.5L20 16"/><path d="M20 20v-4h-4"/>',
  trash:'<path d="M4 7h16"/><path d="M9.5 7V4.5h5V7"/><path d="M6.5 7l.9 12.2a2 2 0 0 0 2 1.8h5.2a2 2 0 0 0 2-1.8L17.5 7"/><path d="M10 11v6M14 11v6"/>',
  check:'<path d="M5 12.5 10 17l9-10"/>',
  x:'<path d="M6 6l12 12M18 6 6 18"/>',
  sun:'<circle cx="12" cy="12" r="4"/><path d="M12 2.5v2M12 19.5v2M4.6 4.6 6 6M18 18l1.4 1.4M2.5 12h2M19.5 12h2M4.6 19.4 6 18M18 6l1.4-1.4"/>',
  moon:'<path d="M20 14.5A8 8 0 1 1 9.5 4a6.5 6.5 0 0 0 10.5 10.5z"/>',
  chevD:'<path d="m7 10 5 5 5-5"/>',
  chevR:'<path d="m10 7 5 5-5 5"/>',
  info:'<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/>',
  alert:'<path d="M12 3 2.5 20h19z"/><path d="M12 10v4M12 17h.01"/>',
  key:'<circle cx="8" cy="15" r="4"/><path d="m11 12 9-9M17 6l3 3M15 8l2 2"/>',
  download:'<path d="M12 4v11M7 10l5 5 5-5"/><path d="M5 20h14"/>',
  play:'<path d="M8 5.5v13l10.5-6.5z" fill="currentColor" stroke="none"/>',
  copy:'<rect x="9" y="9" width="11" height="11" rx="2.5"/><path d="M5 15V6.5A2.5 2.5 0 0 1 7.5 4H15"/>',
  clock:'<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
  shield:'<path d="M12 3 5 6v5.5c0 4.4 3 8.2 7 9.5 4-1.3 7-5.1 7-9.5V6z"/><path d="m9 12 2.2 2.2L15.5 10"/>',
  folder:'<path d="M3 7.5A2.5 2.5 0 0 1 5.5 5H9l2 2.2h7.5A2.5 2.5 0 0 1 21 9.7v7.8a2.5 2.5 0 0 1-2.5 2.5h-13A2.5 2.5 0 0 1 3 17.5z"/>',
  file:'<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/><path d="M9 13h6M9 17h4"/>',
  chat:'<path d="M5 18.5V7a3 3 0 0 1 3-3h8a3 3 0 0 1 3 3v6a3 3 0 0 1-3 3H8.5z"/><path d="M9 9h6M9 12.5h4"/>',
  history:'<path d="M4 12a8 8 0 1 0 2.4-5.7L4 8.5"/><path d="M4 4v4.5h4.5"/><path d="M12 8v4l3 2"/>',
  terminal:'<rect x="3" y="4.5" width="18" height="15" rx="3"/><path d="m7 9.5 3 2.5-3 2.5M12.5 15H17"/>',
  box:'<path d="M12 3 4 7v10l8 4 8-4V7z"/><path d="m4 7 8 4 8-4M12 11v10"/>',
  pen:'<path d="M4 20h4L19 9l-4-4L4 16z"/><path d="m13.5 6.5 4 4"/>',
  lock:'<rect x="5" y="10.5" width="14" height="10" rx="2.5"/><path d="M8 10.5V8a4 4 0 0 1 8 0v2.5"/><path d="M12 14.5v2.5"/>',
  sparkle:'<path d="M12 3.5 13.9 9l5.6 1.9-5.6 1.9L12 18.4l-1.9-5.6L4.5 10.9 10.1 9z"/><path d="M19 3.5v3M17.5 5h3"/>',
  disk:'<rect x="3.5" y="6" width="17" height="12" rx="3"/><path d="M7 14.5h4"/><circle cx="16.5" cy="14.5" r=".8" fill="currentColor" stroke="none"/>',
  power:'<path d="M12 3.5v8"/><path d="M7.2 6.6a7.5 7.5 0 1 0 9.6 0"/>',
};
const SOURCE_ICONS = {"job":"terminal", "session-temp":"box", "scratchpad":"pen", "loose":"file", "transcript":"chat", "file-history":"history", "other":"folder"};
function icon(name, cls=""){
  const s = document.createElementNS("http://www.w3.org/2000/svg","svg");
  s.setAttribute("viewBox","0 0 24 24"); s.setAttribute("fill","none"); s.setAttribute("stroke","currentColor");
  s.setAttribute("stroke-width","1.8"); s.setAttribute("stroke-linecap","round"); s.setAttribute("stroke-linejoin","round");
  s.setAttribute("aria-hidden","true"); s.setAttribute("class","i "+cls); s.innerHTML = ICONS[name]||""; return s;   // ICONS holds fixed strings only
}

/* ---- DOM helpers ---- */
function h(tag, attrs={}, ...kids){
  const el = document.createElement(tag);
  for(const [k,v] of Object.entries(attrs||{})){
    if(k==="class") el.className=v; else if(k==="style") el.setAttribute("style",v);
    else if(k.startsWith("on")) el.addEventListener(k.slice(2),v);
    else if(k==="value") el.value = v ?? "";
    else if(k==="checked" || k==="disabled" || k==="selected") el[k] = !!v;
    else if(v===true) el.setAttribute(k,""); else if(v!==false && v!=null) el.setAttribute(k,v);
  }
  for(const k of kids.flat(Infinity)) if(k!=null && k!==false && k!=="") el.append(k.nodeType? k : document.createTextNode(String(k)));
  return el;
}
function toast(msg, ms=3600){
  document.querySelectorAll(".toast").forEach(t=>t.remove());
  const t = h("div",{class:"toast", role:"status"}, msg); document.body.append(t); setTimeout(()=>t.remove(), ms);
}
function copyText(text){
  navigator.clipboard.writeText(text).then(()=>toast("Copied")).catch(()=>toast("Couldn’t copy"));
}
function modal(content, onClose){
  const bg = h("div",{class:"modalBg"}, content);
  const close = ()=>{ if(bg.locked) return; bg.remove(); onClose?.(); };   // locked while a delete is running
  bg.addEventListener("mousedown", e=>{ if(e.target===bg) close(); });
  const esc = (e)=>{ if(e.key==="Escape" && !e.defaultPrevented) close(); };
  document.addEventListener("keydown", esc);
  document.body.append(bg);
  const origRemove = bg.remove.bind(bg); bg.remove = ()=>{ document.removeEventListener("keydown", esc); origRemove(); };
  bg.close = close;
  return bg;
}
function chip(text, cls="", ic){ return h("span",{class:"chip "+cls}, ic? icon(ic) : "", text); }
const SEV_CLASS = {"in-use":"use", high:"bad", medium:"warn", low:"ok"};
const sevChip = (sev)=> h("span",{class:"chip "+SEV_CLASS[sev]}, L.severityLabel(sev));

/* ---- theme: follows the system until the toggle is used (the same setting as Page Orbit's, kept per app) ---- */
const THEME_KEY = "sweep.theme";
let theme = ""; try{ theme = localStorage.getItem(THEME_KEY) || ""; }catch{}
function isDark(){ return theme ? theme==="dark" : matchMedia("(prefers-color-scheme: dark)").matches; }
function applyTheme(){ if(theme) document.documentElement.dataset.theme = theme; else delete document.documentElement.dataset.theme; }
function toggleTheme(){ theme = isDark() ? "light" : "dark"; try{ localStorage.setItem(THEME_KEY, theme); }catch{} applyTheme(); }
applyTheme();
