#!/usr/bin/env python3
"""Builds the browser extension for Chromium (Manifest V3) and Firefox (Manifest V2, a
persistent background page holds the connection there).

    python3 browser/build.py [OUT_DIR]

Writes OUT_DIR/chromium/ and OUT_DIR/firefox/ (unpacked, for "Load unpacked" and "Load
temporary add-on") and OUT_DIR/hearth-browser-chromium-<version>.zip and
OUT_DIR/hearth-browser-firefox-<version>.xpi. The version is Hearth's (tools/version.sh --base).
Browsers want up to four numbers, increasing with every build Mozilla signs, so the pre-release
becomes the fourth: X.Y.Z-alpha.N → X.Y.Z.N, -beta.N → X.Y.Z.(200+N), -rc.N → X.Y.Z.(500+N), and
the release itself is X.Y.Z.1000. Chromium also shows Hearth's own version (`version_name`).
"""

import json
import re
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
FILES = [
    "background.js", "content.js", "offscreen.html", "offscreen.js", "popup.html", "popup.js",
    "options.html", "options.js", "ui.css", "src/hep.js", "src/framer.js", "src/capture.js", "src/hub.js",
    "src/worklet.js",
    "icons/icon-16.png", "icons/icon-32.png", "icons/icon-48.png", "icons/icon-128.png",
]
GECKO_ID = "browser@hearth.romanozumbe.github.io"
DESCRIPTION = "Play a tab's sound (YouTube and other video and music sites) in a Hearth zone."
ICONS = {s: f"icons/icon-{s}.png" for s in ("16", "32", "48", "128")}
CONTENT = [{
    "matches": ["<all_urls>"],
    "js": ["src/framer.js", "src/capture.js", "content.js"],
    "all_frames": True,
    "run_at": "document_idle",
}]


def numeric(full):
    m = re.match(r"^(\d+\.\d+\.\d+)(?:-(alpha|beta|rc)\.(\d+))?$", full)
    if not m:
        sys.exit(f"build.py: odd version {full!r}")
    base, label, n = m.groups()
    fourth = 1000 if not label else {"alpha": 0, "beta": 200, "rc": 500}[label] + int(n)
    return f"{base}.{fourth}"


def version():
    full = subprocess.run([str(ROOT / "tools/version.sh"), "--base"], capture_output=True, text=True, check=True).stdout.strip()
    return numeric(full), full


def chromium(v, name):
    return {
        "manifest_version": 3,
        "name": "Hearth",
        "description": DESCRIPTION,
        "version": v,
        "version_name": name,
        "homepage_url": "https://romanozumbe.github.io/Hearth/browser-extension/",
        "minimum_chrome_version": "116",
        "icons": ICONS,
        "action": {"default_popup": "popup.html", "default_icon": ICONS, "default_title": "Play in Hearth"},
        "background": {"service_worker": "background.js"},
        "permissions": ["tabCapture", "offscreen", "storage", "contextMenus", "activeTab"],
        "host_permissions": ["<all_urls>"],
        "content_scripts": CONTENT,
        # the tap's worklet, loaded by pages' audio graphs (src/capture.js)
        "web_accessible_resources": [{"resources": ["src/worklet.js"], "matches": ["<all_urls>"]}],
        "options_ui": {"page": "options.html", "open_in_tab": True},
    }


def firefox(v, name):
    return {
        "manifest_version": 2,
        "name": "Hearth",
        "description": DESCRIPTION,
        "version": v,
        "homepage_url": "https://romanozumbe.github.io/Hearth/browser-extension/",
        "icons": ICONS,
        "browser_action": {"default_popup": "popup.html", "default_icon": ICONS, "default_title": "Play in Hearth"},
        "background": {"scripts": ["src/hep.js", "src/framer.js", "src/capture.js", "src/hub.js", "background.js"], "persistent": True},
        "permissions": ["storage", "menus", "activeTab", "<all_urls>"],
        "content_scripts": CONTENT,
        "web_accessible_resources": ["src/worklet.js"],
        "options_ui": {"page": "options.html", "open_in_tab": True},
        "browser_specific_settings": {"gecko": {"id": GECKO_ID, "strict_min_version": "115.0"}},
    }


def build(out, kind, manifest, skip=()):
    d = out / kind
    shutil.rmtree(d, ignore_errors=True)
    for f in FILES:
        if f in skip:
            continue
        (d / f).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(HERE / f, d / f)
    (d / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return d


def pack(d, path):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
        for f in sorted(d.rglob("*")):
            if f.is_file():
                z.write(f, f.relative_to(d).as_posix())


def main():
    out = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "dist"
    out.mkdir(parents=True, exist_ok=True)
    v, name = version()
    c = build(out, "chromium", chromium(v, name))
    f = build(out, "firefox", firefox(v, name), skip=("offscreen.html", "offscreen.js"))
    pack(c, out / f"hearth-browser-chromium-{name}.zip")
    pack(f, out / f"hearth-browser-firefox-{name}.xpi")
    print(f"browser extension {name}: {out}/hearth-browser-chromium-{name}.zip, {out}/hearth-browser-firefox-{name}.xpi")


if __name__ == "__main__":
    main()
