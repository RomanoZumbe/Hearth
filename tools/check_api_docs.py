#!/usr/bin/env python3
"""docs/api.md agrees with the routes the server registers (finalization plan, phase 3).

- Server routes: every `.route("…", …)` in src/ (src/api.rs and the `routes()` of the other
  modules), with its methods. Test-only routes (registered only with a HEARTH_TEST_* variable,
  or under /api/test/) are left out.
- Plugin routes: the routes the plugins that come with Hearth answer under
  `/api/plugins/<id>/r/…`, read from their `http` export where they match on literal
  `("METHOD", "/path")` or `("METHOD", ["a", var])` patterns.
- Checks:
  1. every registered route is documented in docs/api.md (a path in a table row), and with
     each of its methods;
  2. every path in docs/api.md is a registered route (no stale rows), and every method a row
     names exists for at least one of the row's paths;
  3. every plugin route read from the source is documented in the "Plugin routes" table, and
     every documented plugin route names a plugin that exists.

Paths in the doc may use `[/{x}]` (optional part), `{a\\|b}` (either word, or a parameter
there), `?query` (ignored) and a path relative to the cell's previous one (`/albums/{id}` after
`/api/services/{svc}/search`). A method word right before a path (`POST /api/x`, also in the
last column) gives that path's method; otherwise the row's Method column does.

Run from anywhere: python3 tools/check_api_docs.py. Exit status 1 on any mismatch.
"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
METHODS = ("GET", "POST", "PUT", "PATCH", "DELETE")
TEST_ONLY = re.compile(r"^/api/test/|^/api/serial/test/|^/api/drafts/test$|/test-message$")
ABSOLUTE = ("/api/", "/app/", "/bridge/", "/stream/", "/plugins/", "/serial/")


def norm(path):
    """Parameters all look alike: /api/zones/{id} == /api/zones/{zone}; {*rest} too."""
    return re.sub(r"\{[^}]*\}", "{}", path.rstrip("/") or "/")


# ---------- the server's routes
def server_routes():
    routes = {}  # norm path -> (path, set of methods)
    for d, _, files in os.walk(os.path.join(ROOT, "src")):
        for f in files:
            if not f.endswith(".rs"):
                continue
            text = open(os.path.join(d, f), encoding="utf-8").read()
            for m in re.finditer(r'\.route\(\s*"([^"]+)",', text):
                path = m.group(1)
                # the handler expression: up to the matching parenthesis
                i, depth = m.end(), 1
                while depth and i < len(text):
                    depth += {"(": 1, ")": -1}.get(text[i], 0)
                    i += 1
                handlers = text[m.end():i]
                line = text.rfind("\n", 0, m.start())
                context = text[text.rfind("\n", 0, line - 1):i]
                if TEST_ONLY.search(path) or "HEARTH_TEST_" in context:
                    continue
                methods = {h.upper() for h in re.findall(r"\b(get|post|put|patch|delete|any)\(", handlers)}
                if not methods:
                    continue
                old = routes.get(norm(path), (path, set()))
                routes[norm(path)] = (path, old[1] | methods)
    return routes


# ---------- plugin routes
def plugin_routes():
    out = set()  # (plugin, METHOD, /path)
    for base in ("plugins",):
        for pid in sorted(os.listdir(os.path.join(ROOT, base))):
            src = os.path.join(ROOT, base, pid, "src", "lib.rs")
            if not os.path.exists(src):
                continue
            text = open(src, encoding="utf-8").read()
            if "fn http(" not in text:
                continue
            # only the http export's first level of patterns (nested matches are relative)
            pat = re.compile(r'^( *)\("(GET|POST|PUT|PATCH|DELETE)",\s*("/[^"]*"|\[[^\]]+\])\)\s*=>', re.M)
            hits = list(pat.finditer(text))
            top = min((len(h.group(1)) for h in hits), default=0)
            for h in hits:
                if len(h.group(1)) != top:
                    continue
                meth, what = h.group(2), h.group(3)
                if what.startswith('"'):
                    out.add((pid, meth, what.strip('"')))
                    continue
                parts = what[1:-1]
                segs = []
                for p in (x.strip() for x in parts.split(",") if x.strip()):
                    if p.startswith('"'):
                        segs.append(p.strip('"'))
                    elif re.fullmatch(r"\w+", p):
                        segs.append("{" + p + "}")
                    else:
                        segs = None
                        break
                if segs:
                    out.add((pid, meth, "/" + "/".join(segs)))
    return out


# ---------- the doc
def expand(path):
    """[/{x}] optional parts and {a\\|b} alternatives: a list of variants, each a list of
    alternatives that may stand for the same place ({a|b} also as a parameter)."""
    path = path.split("?")[0].strip()
    out = [path]
    m = re.search(r"\[([^\]]+)\]", path)
    if m:
        out = expand(path[: m.start()] + path[m.end():]) + expand(path[: m.start()] + m.group(1) + path[m.end():])
        return out
    m = re.search(r"\{([^}]*\\?\|[^}]*)\}", path)
    if m:
        words = [w.strip("\\") for w in re.split(r"\\?\|", m.group(1))]
        param = path[: m.start()] + "{p}" + path[m.end():]
        return [("alt", param, [path[: m.start()] + w + path[m.end():] for w in words])]
    return out


def doc_rows(text):
    rows = []
    for line in text.splitlines():
        if not line.startswith("|") or line.startswith("|---") or line.startswith("| Method") or line.startswith("| Plugin"):
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        # cells may contain escaped pipes (\|) inside backticks: rejoin those
        joined, cur = [], ""
        for c in cells:
            cur = cur + "|" + c if cur else c
            if cur.count("`") % 2 == 0:
                joined.append(cur)
                cur = ""
        if cur:
            joined.append(cur)
        rows.append(joined)
    return rows


def methods_of(cell):
    c = cell.upper()
    if "ANY" in c:
        return {"ANY"}
    found = {m for m in METHODS if re.search(rf"\b{m}\b", c)}
    if "WS" in c.split() or "WEBSOCKET" in c:
        found.add("GET")
    return found


def paths_in(cell, row_methods, base=None):
    """[(path, methods)] for every backticked path in the cell."""
    out = []
    for m in re.finditer(r"`(/[^`]+)`", cell):
        p = m.group(1).replace("\\|", "|").replace("|", "\\|")
        before = cell[: m.start()].rstrip()
        word = re.search(r"((?:\b(?:GET|POST|PUT|PATCH|DELETE)\b\s*[/,]?\s*)+)$", before)
        meth = set(re.findall(r"GET|POST|PUT|PATCH|DELETE", word.group(1))) if word else set(row_methods)
        # "(PUT: …)" right after a path in the last column
        after = re.match(r"\s*\((GET|POST|PUT|PATCH|DELETE)\b", cell[m.end():])
        if after and not word:
            meth = {after.group(1)}
        if not p.startswith(ABSOLUTE) and base:
            p = base + p
        elif p.startswith(ABSOLUTE):
            base = p.split("?")[0].rsplit("/", 1)[0]
        out.append((p, meth))
    return out


def instance_of(path):
    """A documented literal path that is an instance of a route with a parameter there
    (`/api/services/tidal` of `/api/services/{svc}`): that route's normalised path."""
    segs = norm(path).split("/")
    for n in routes:
        rs = n.split("/")
        if len(rs) == len(segs) and all(a == b or b == "{}" for a, b in zip(segs, rs)):
            return n
    return None


errors = []
routes = server_routes()
if len(routes) < 200:
    sys.exit(f"could only read {len(routes)} routes from src/")
doc = open(os.path.join(ROOT, "docs/api.md"), encoding="utf-8").read()
main_doc, _, plugin_doc = doc.partition("## Plugin routes")

documented = {}  # norm path -> methods
for row in doc_rows(main_doc):
    if len(row) < 2:
        continue
    row_methods = methods_of(row[0])
    mentions = paths_in(row[1], row_methods)
    if len(row) > 2:
        mentions += [x for x in paths_in(row[2], set()) if x[0].startswith(ABSOLUTE)]
    row_paths = []
    for path, meth in mentions:
        for v in expand(path):
            if isinstance(v, tuple):
                _, param, words = v
                if norm(param) in routes:
                    cands = [param]
                else:
                    cands = words
            else:
                cands = [v]
            for c in cands:
                n = norm(c)
                if n not in routes:
                    n = instance_of(c) or n
                row_paths.append(n)
                if n not in routes:
                    errors.append(f"docs/api.md documents {c}, which the server doesn't have")
                    continue
                documented.setdefault(n, set()).update(meth)
    have = set()
    for n in row_paths:
        if n in routes:
            have |= routes[n][1]
    for m in row_methods:
        if row_paths and m not in have and "ANY" not in have:
            errors.append(f"docs/api.md row {row[1][:60]!r} names {m}, which none of its paths has")

for n, (path, meths) in sorted(routes.items()):
    if n not in documented:
        errors.append(f"route {'/'.join(sorted(meths))} {path} is not in docs/api.md")
        continue
    for m in sorted(meths):
        if m not in documented[n] and "ANY" not in documented[n]:
            errors.append(f"route {m} {path}: docs/api.md doesn't list {m} for it")

# ---------- plugin routes
plugins_here = {d for d in os.listdir(os.path.join(ROOT, "plugins")) if os.path.isdir(os.path.join(ROOT, "plugins", d))}
doc_plugin = set()
for row in doc_rows(plugin_doc):
    if len(row) < 3:
        continue
    pid = row[0].strip("` ")
    for path, meth in paths_in(row[2], methods_of(row[1])):
        m = re.match(r"/api/plugins/([^/]+)/r(/.*)?$", path.split("?")[0])
        if not m:
            errors.append(f"plugin route {path} isn't under /api/plugins/<id>/r/")
            continue
        if m.group(1) != pid or pid not in plugins_here:
            errors.append(f"plugin route {path}: no plugin {pid!r} in plugins/")
        for x in meth:
            doc_plugin.add((pid, x, norm(m.group(2) or "/")))
found = plugin_routes()
for pid, meth, path in sorted(found):
    if (pid, meth, norm(path)) not in doc_plugin:
        errors.append(f"plugin route {meth} /api/plugins/{pid}/r{path} is not in docs/api.md's plugin routes")

for e in errors:
    print("FAIL", e)
print(f"{len(routes)} server routes, {len(found)} plugin routes read from the source: {len(errors)} problem(s)")
sys.exit(1 if errors else 0)
