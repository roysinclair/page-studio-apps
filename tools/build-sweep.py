#!/usr/bin/env python3
"""Builds page-sweep.html from sweep/src.

Page Sweep is written as a few source files (sweep/src/*.css, *.js and shell.html) and shipped, like Page Orbit,
as one self-contained HTML file. This script:

  1. joins the stylesheets: orbit/src/base.css (the shared tokens, buttons, fields and modal, so both apps look
     alike in light and dark) and sweep/src/style.css;
  2. embeds the three fonts from docs/site/fonts as data: URIs (SIL Open Font License), so the page loads nothing
     from the network. The Anthropic SDK, marked, DOMPurify and highlight.js are not needed and not included;
  3. puts the pure date and selection rules (sweep/src/logic.js) in their own classic block,
     <script id="sweep-logic">, which Node tests read, and joins the other scripts into one module;
  4. writes the Content-Security-Policy hashes for every inline script (tools/update-csp.py).

Usage:  python3 tools/build-sweep.py
"""
import base64, pathlib, sys
sys.dont_write_bytecode = True

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "sweep" / "src"
FONTS = ROOT / "docs" / "site" / "fonts"
CSS = [ROOT / "orbit" / "src" / "base.css", SRC / "style.css"]
JS = ["ui.js", "demo.js", "bridge.js", "app.js"]   # order matters only for top-level statements; functions are hoisted
FACES = [  # family, file, weight range (the same faces as the product page)
    ("Bricolage Grotesque", "bricolage-grotesque.woff2", "200 800"),
    ("Geist", "geist.woff2", "100 900"),
    ("Geist Mono", "geist-mono-500.woff2", "500"),
]


def read(path):
    text = path.read_text(encoding="utf-8")
    if "</script" in text.lower() or "</style" in text.lower():
        sys.exit(f"{path.name}: contains a closing </script> or </style> tag")
    return text


def font_css():
    out = []
    for family, name, weight in FACES:
        data = base64.b64encode((FONTS / name).read_bytes()).decode()
        out.append(f'@font-face{{font-family:"{family}";src:url(data:font/woff2;base64,{data}) format("woff2");'
                   f'font-weight:{weight};font-style:normal;font-display:swap}}')
    return "\n".join(out)


html = (SRC / "shell.html").read_text(encoding="utf-8")
parts = {
    "/*@FONTS*/": font_css(),
    "/*@CSS*/": "\n".join(f"/* ---- {p.parent.parent.name}/{p.name} ---- */\n{read(p)}" for p in CSS),
    "<!--@LOGIC-->": '<script id="sweep-logic">\n' + read(SRC / "logic.js") + "</script>",
    "/*@JS*/": "\n".join(f"/* ================= {n} ================= */\n{read(SRC / n)}" for n in JS),
}
for marker, text in parts.items():
    if html.count(marker) != 1:
        sys.exit(f"shell.html: expected one {marker}")
    html = html.replace(marker, text)

out = ROOT / "page-sweep.html"
out.write_text(html, encoding="utf-8")
print(f"Built page-sweep.html ({len(html)//1024} KB)")

import importlib.util
spec = importlib.util.spec_from_file_location("update_csp", ROOT / "tools" / "update-csp.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
mod.update(out)
