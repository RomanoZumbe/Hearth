#!/usr/bin/env python3
"""Every "Settings → <page>" in the docs, the web app, the plugins, the server and the Android
app names a page that exists (settings plan): Hearth's own pages (SETTINGS_GROUPS in
web/app.js) or a page a bundled plugin adds (its settings.tab title). Other programs' settings
("discogs.com → Settings → Developers", Claude Desktop's "Settings → Developer") are allowed.
Run from the repository root; exit 1 on a name that doesn't exist."""
import glob
import re
import sys

app = open("web/app.js", encoding="utf-8").read()
block = app[app.index("const SETTINGS_GROUPS = ["):app.index("];\n/// Plugin pages")] if "/// Plugin pages" in app else app[app.index("const SETTINGS_GROUPS = ["):]
block = block[:block.index("\n];")]
pages = set(re.findall(r'\["[a-z]+", "([^"]+)", "[^"]*"\]', block))
for f in glob.glob("plugins/*/web/*.js"):
    for m in re.finditer(r"settings\.tab\(\{\s*title:\s*\"([^\"]+)\"", open(f, encoding="utf-8").read()):
        pages.add(m.group(1))
OTHERS = {"Developer", "Developers", "Apps", "Services"}  # other programs' settings, named in passing (Windows' Settings → Apps, the Sonos app's Settings → Services)

files = (glob.glob("docs/**/*.md", recursive=True) + ["README.md"] + glob.glob("web/*.js") + glob.glob("plugins/*/web/*.js")
         + glob.glob("src/**/*.rs", recursive=True) + glob.glob("crates/**/*.rs", recursive=True)
         + glob.glob("android/app/src/main/java/**/*.kt", recursive=True))
bad = []
for f in files:
    for n, line in enumerate(open(f, encoding="utf-8"), 1):
        for m in re.finditer(r"Settings → ([A-Z][^\n→*`)\]\"\\,.;:]*)", line):
            rest = m.group(1).strip()
            if any(rest == p or rest.startswith(p + " ") for p in pages | OTHERS):
                continue
            bad.append(f"{f}:{n}: Settings → {rest}")
for b in bad:
    print("FAIL", b)
print(f"{len(pages)} Settings pages; {len(bad)} name(s) that don't exist")
sys.exit(1 if bad else 0)
