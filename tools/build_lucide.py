#!/usr/bin/env python3
"""Build web/icons/lucide.svg: Lucide icons (ISC licence, https://lucide.dev) as a sprite with
Hearth's symbol ids, so the web app can switch to them (Settings → Appearance → Icons).

Usage:
    curl -sLO https://registry.npmjs.org/lucide-static/-/lucide-static-1.67.0.tgz
    mkdir lucide && tar -xzf lucide-static-1.67.0.tgz -C lucide
    python3 -I tools/build_lucide.py lucide/package web/icons

Only the shapes are copied (path, circle, rect, line, polyline, polygon, ellipse with their
geometry attributes); everything else in the files is ignored. Hearth's brand flame (i-flame)
stays Hearth's own.
"""
import os
import sys
import xml.etree.ElementTree as ET

# Hearth symbol id → Lucide icon name
MAP = {
    "i-eq": "sliders-horizontal", "i-info": "info", "i-copy": "copy", "i-sidebar": "panel-left",
    "i-expand": "maximize", "i-collapse": "minimize", "i-fullscreen": "fullscreen", "i-wave": "audio-waveform",
    "i-clock": "clock", "i-tag": "tag", "i-list": "list-plus", "i-moon": "moon", "i-play": "play",
    "i-pause": "pause", "i-next": "skip-forward", "i-prev": "skip-back", "i-shuffle": "shuffle",
    "i-repeat": "repeat", "i-volume": "volume-2", "i-mute": "volume-x", "i-queue": "list-video",
    "i-speaker": "speaker", "i-album": "disc-3", "i-artist": "mic-vocal", "i-search": "search", "i-plus": "plus",
    "i-next-up": "list-start", "i-x": "x", "i-chevron": "chevron-down", "i-link": "link", "i-unlink": "unlink",
    "i-gear": "settings", "i-radio": "radio", "i-heart": "heart", "i-heart-fill": "heart", "i-pencil": "pencil",
    "i-check": "check", "i-move": "arrow-right-to-line", "i-more": "ellipsis", "i-palette": "palette", "i-vu": "gauge",
    "z-speaker": "speaker", "z-sofa": "sofa", "z-tv": "tv", "z-kitchen": "chef-hat", "z-dining": "utensils",
    "z-bed": "bed-double", "z-bath": "bath", "z-office": "briefcase", "z-laptop": "laptop",
    "z-headphones": "headphones", "z-kids": "toy-brick", "z-garden": "flower-2", "z-patio": "sun",
    "z-garage": "car", "z-cellar": "wine", "z-gym": "dumbbell", "z-music": "music", "z-party": "party-popper",
    "z-book": "book-open", "z-home": "house",
}
# Icons Hearth shows filled (playing controls, a set favourite)
FILLED = {"i-play", "i-pause", "i-heart-fill"}
SHAPES = {"path", "circle", "rect", "line", "polyline", "polygon", "ellipse"}
GEOMETRY = {"d", "cx", "cy", "r", "rx", "ry", "x", "y", "x1", "y1", "x2", "y2", "width", "height", "points"}
NS = "{http://www.w3.org/2000/svg}"


def main():
    src, out_dir = sys.argv[1], sys.argv[2]
    version = "?"
    try:
        import json
        version = json.load(open(os.path.join(src, "package.json")))["version"]
    except Exception:
        pass
    parts = []
    for hid, name in MAP.items():
        root = ET.parse(os.path.join(src, "icons", f"{name}.svg")).getroot()
        shapes = []
        for el in root.iter():
            tag = el.tag.replace(NS, "")
            if tag not in SHAPES:
                continue
            attrs = " ".join(f'{k}="{v}"' for k, v in el.attrib.items() if k in GEOMETRY)
            shapes.append(f"<{tag} {attrs}/>")
        fill = ' fill="currentColor"' if hid in FILLED else ' fill="none"'
        parts.append(
            f'<symbol id="{hid}" viewBox="0 0 24 24"{fill} stroke="currentColor" stroke-width="2" '
            f'stroke-linecap="round" stroke-linejoin="round">{"".join(shapes)}</symbol>'
        )
    os.makedirs(out_dir, exist_ok=True)
    with open(os.path.join(out_dir, "lucide.svg"), "w") as f:
        f.write(f"<!-- Lucide v{version} (ISC licence, see LICENSE-lucide), mapped to Hearth's icon ids by tools/build_lucide.py -->\n")
        f.write('<svg xmlns="http://www.w3.org/2000/svg">\n' + "\n".join(parts) + "\n</svg>\n")
    with open(os.path.join(src, "LICENSE")) as lic, open(os.path.join(out_dir, "LICENSE-lucide"), "w") as f:
        f.write(lic.read())
    print(f"wrote {len(parts)} icons to {out_dir}/lucide.svg (Lucide {version})")


if __name__ == "__main__":
    main()
