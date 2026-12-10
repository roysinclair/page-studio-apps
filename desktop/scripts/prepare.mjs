// Copies a single-file UI into the desktop bundle. The same Rust core builds three apps:
//   node scripts/prepare.mjs         -> Page Aura  (page-aura.html  -> dist/index.html)
//   node scripts/prepare.mjs orbit   -> Page Orbit (page-orbit.html -> dist-orbit/index.html)
//   node scripts/prepare.mjs sweep   -> Page Sweep (page-sweep.html -> dist-sweep/index.html)
// Each page runs standalone in a browser too; it detects the desktop app at runtime.
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "..", "..");
const apps = {
  aura: { src: "page-aura.html", dir: "dist" },
  orbit: { src: "page-orbit.html", dir: "dist-orbit" },
  sweep: { src: "page-sweep.html", dir: "dist-sweep" },
};
const name = process.argv[2] || "aura";
const app = apps[name];
if (!app) {
  console.error(`Unknown app "${name}". Use one of: ${Object.keys(apps).join(", ")} (no argument means aura).`);
  process.exit(1);
}
const out = resolve(here, "..", app.dir);
mkdirSync(out, { recursive: true });
copyFileSync(resolve(root, app.src), resolve(out, "index.html"));
console.log(`Copied ${app.src} -> ${app.dir}/index.html`);
