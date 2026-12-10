/* ================= Page Sweep: the desktop bridge (Tauri) =================
   Scanning and deleting happen in the Rust core (desktop/src-tauri/src/sweep.rs); this page only asks and shows.
   Ask Claude goes through the core's api_fetch, which adds the API key from the system keychain, so the key
   never enters this page. Mode order matters: the demo is checked first, so ?demo never calls the real core. */
const DESKTOP = !!(window.__TAURI__ && window.__TAURI__.core);
const MODE = DEMO ? "demo" : DESKTOP ? "desktop" : "browser";
const invoke = DESKTOP ? window.__TAURI__.core.invoke : null;

const bytesToB64 = (u8)=>{ let s = ""; for(let i=0;i<u8.length;i+=0x8000) s += String.fromCharCode.apply(null, u8.subarray(i, i+0x8000)); return btoa(s); };
const b64ToBytes = (b)=> Uint8Array.from(atob(b), c=>c.charCodeAt(0));

/** One non-streaming POST to the Messages API through the core. Resolves {status, text}. */
let fetchSeq = 0;
function coreFetch(url, bodyObj){
  const id = ++fetchSeq;
  return new Promise((resolve, reject)=>{
    let status = 0; const chunks = []; let done = false;
    const ch = new window.__TAURI__.core.Channel();
    const finish = (fn, v)=>{ if(done) return; done = true; fn(v); };
    ch.onmessage = (m)=>{
      if(m.event==="head") status = m.data.status;
      else if(m.event==="chunk") chunks.push(b64ToBytes(m.data.b64));
      else if(m.event==="end"){
        const all = new Uint8Array(chunks.reduce((n, c)=> n + c.length, 0)); let o = 0; for(const c of chunks){ all.set(c, o); o += c.length; }
        finish(resolve, {status, text:new TextDecoder().decode(all)});
      }
      else if(m.event==="error") finish(reject, new Error(m.data.message));
    };
    const body = bytesToB64(new TextEncoder().encode(JSON.stringify(bodyObj)));
    invoke("api_fetch", {id, url, method:"POST", headers:[["content-type","application/json"], ["anthropic-version","2023-06-01"]], body, onEvent:ch})
      .then(()=>{ if(!done) setTimeout(()=> finish(reject, new Error("The connection closed before Claude answered.")), 4000); })   // events can trail the command by a moment
      .catch(e=> finish(reject, new Error(String(e))));
  });
}

/** The commands from docs/sweep/design.md. In the demo they are answered in memory by demo.js. */
const core = MODE==="demo" ? demoCore() : MODE==="desktop" ? {
  call:(cmd, args)=> invoke(cmd, args),
  keyStatus:()=> invoke("key_status").then(Boolean).catch(()=>false),
  async ask(listing){
    const r = await coreFetch("https://api.anthropic.com/v1/messages", L.askRequest(listing));
    return L.parseAskResponse(r.status, r.text);
  },
} : null;

// web links open in the user's browser, not inside the app
if(DESKTOP && !DEMO) document.addEventListener("click", (e)=>{
  const a = e.target.closest?.("a[href]"); if(!a) return;
  const href = a.getAttribute("href");
  if(/^https?:\/\//i.test(href)){ e.preventDefault(); invoke("plugin:opener|open_url",{url:href}).catch(()=>toast("Couldn’t open the link")); }
}, true);

/** Plain words for a failed command (Tauri rejects with a string). */
function errText(e){
  const m = typeof e === "string" ? e : e?.message || String(e);
  return m || "Something went wrong.";
}
