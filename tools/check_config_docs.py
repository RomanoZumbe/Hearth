#!/usr/bin/env python3
"""docs/configuration.md agrees with the code (finalization plan, phase 3).

- Every config key (`KEYS` in src/config.rs, which a unit test keeps in step with `Config`) has
  a row in one of the option tables, and every option row names a real key.
- The Default column agrees with the code's default where it is a plain value (true/false,
  a number, a quoted string; "–" for keys without one).
- Every `HEARTH_*` variable the server, the bridge or the plugin crate reads is documented in
  docs/ (configuration.md, or the page of its feature), or is a test hook listed in TEST_HOOKS
  below; every `HEARTH_*` variable docs/configuration.md names is read somewhere (or is
  `HEARTH_<KEY>` of a real key).
- Every key in hearth.example.toml (commented out or not) is a real key, and the complete
  example in configuration.md parses as TOML with real keys only.

Run from anywhere: python3 tools/check_config_docs.py. Exit status 1 on any mismatch.
"""
import os
import re
import sys
import tomllib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# Variables that only tests, builds or developers set: fake services' addresses, shortened
# timers, test-only routes. They are deliberately not user documentation.
TEST_HOOKS = {
    # fake online services (tests/fakes)
    "HEARTH_MB_API", "HEARTH_COVER_CAA", "HEARTH_COVER_ITUNES", "HEARTH_COVER_DEEZER", "HEARTH_COVER_DISCOGS",
    "HEARTH_ACOUSTID_API", "HEARTH_ACCURATERIP", "HEARTH_TIDAL_AUTH", "HEARTH_TIDAL_API", "HEARTH_RADIO_API",
    "HEARTH_SPOTIFY_ACCOUNTS", "HEARTH_SPOTIFY_API", "HEARTH_SPOTIFY_SDK",
    # fake programs and devices
    "HEARTH_FPCALC", "HEARTH_CDINFO", "HEARTH_CDPARANOIA", "HEARTH_EJECT", "HEARTH_CD_STATUS_DIR", "HEARTH_BUSCTL",
    "HEARTH_SERIAL_DEVICES", "HEARTH_INPUT_DIR", "HEARTH_IPA_FAKE_GSS",
    # shortened timers and scales
    "HEARTH_PLAYS_SCALE", "HEARTH_RECOGNIZE_SCALE", "HEARTH_SESSION_END_SECS", "HEARTH_SESSION_IDLE_SECS",
    "HEARTH_ANALYSIS_IDLE_SECS", "HEARTH_SCREEN_MINUTE_MS", "HEARTH_UPDATE_CONFIRM_SECS", "HEARTH_BRIDGE_CD_WAIT_S",
    "HEARTH_TEST_AUTO_SPEED",
    # test-only routes and measurements
    "HEARTH_TEST_LEVELS", "HEARTH_TEST_DRAFTS", "HEARTH_TEST_FULL_DISK", "HEARTH_TEST_SERIAL", "HEARTH_TEST_PLUGIN_MESSAGES", "HEARTH_TEST_VERSION",
    # benchmarks and debugging
    "HEARTH_FLAC_BENCH", "HEARTH_FLAC_RATE", "HEARTH_ANALYSIS_BENCH", "HEARTH_TABLES",
    # stamped in at build time by build.rs and tools/build_id.sh (HEARTH_RELEASE is documented)
    "HEARTH_BUILD", "HEARTH_GIT",
}


def read(p):
    with open(os.path.join(ROOT, p), encoding="utf-8") as f:
        return f.read()


def rust_files():
    for base in ("src", "crates"):
        for d, _, files in os.walk(os.path.join(ROOT, base)):
            for f in files:
                if f.endswith(".rs"):
                    yield os.path.join(d, f)


errors = []
cfg_src = read("src/config.rs")
keys = re.findall(r'^\s+"([a-z_]+)",$', cfg_src.split("pub const KEYS")[1].split("];")[0], re.M)
if len(keys) < 40:
    sys.exit(f"could not read KEYS from src/config.rs ({len(keys)})")

# ---- the code's defaults
struct = cfg_src.split("pub struct Config")[1].split("\n}\n")[0]
defaults = {}
for m in re.finditer(r'#\[serde\(default(?: = "(\w+)")?\)\]\s*(?:///[^\n]*\n\s*)*pub (\w+): ([^,\n]+),', struct):
    fn, field, ty = m.groups()
    defaults[field] = (fn, ty.strip())


def const_value(name):
    """A constant's literal value, looked up in its module's file (crate::proto::DEFAULT_PORT:
    a proto.rs), else anywhere in the Rust code."""
    parts = name.split("::")
    short = parts[-1]
    module = parts[-2] if len(parts) > 1 else None
    files = sorted(rust_files(), key=lambda p: 0 if module and (p.endswith(f"/{module}.rs") or p.endswith(f"/{module}/mod.rs")) else 1)
    for p in files:
        m = re.search(rf"const {short}: [^=]+= ([^;]+);", open(p, encoding="utf-8").read())
        if m:
            return m.group(1).strip()
    return None


def code_default(field):
    fn, ty = defaults.get(field, (None, None))
    if fn is None:
        if ty is None:
            return None
        if ty == "bool":
            return "false"
        if ty.startswith("Option<"):
            return "–"
        if ty.startswith("Vec<"):
            return "[]"
        if re.fullmatch(r"u\d+|i\d+", ty):
            return "0"
        if ty in ("String", "PathBuf"):
            return '""'
        return None
    if fn == "default_true":
        return "true"
    body = re.search(rf"fn {fn}\(\) -> [^{{]+\{{\s*(.+?)\s*\}}", cfg_src, re.S)
    if not body:
        return None
    v = body.group(1)
    v = re.sub(r"\.into\(\)$|\.to_string\(\)$", "", v)
    if re.fullmatch(r"[A-Za-z_:]+", v):
        v = const_value(v) or v
    if re.fullmatch(r"\d+", v):
        return v
    if v.startswith('"'):
        return v
    return None


# ---- the doc's option tables
doc = read("docs/configuration.md")
rows = {}
for line in doc.splitlines():
    m = re.match(r"\|\s*(`[a-z_]+`(?:,\s*`[a-z_]+`)*)\s*\|\s*([^|]*)\|", line)
    if not m:
        continue
    for k in re.findall(r"`([a-z_]+)`", m.group(1)):
        rows[k] = m.group(2).strip()
for k in keys:
    if k not in rows:
        errors.append(f"config key `{k}` has no row in docs/configuration.md")
for k in rows:
    if k not in keys:
        errors.append(f"docs/configuration.md documents `{k}`, which is not a config key")
for k, d in rows.items():
    if k not in keys:
        continue
    want = code_default(k)
    shown = d.split("(")[0].strip()
    m = re.match(r"`([^`]*)`", shown)
    shown = m.group(1) if m else shown
    if want is None or shown in ("detected", "") or not (re.fullmatch(r'true|false|\d+|"[^"]*"|–|\[\]', shown)):
        continue
    if want in ('""', "[]") and shown == "–":
        continue
    if shown != want:
        errors.append(f"`{k}`: docs say the default is {shown}, the code says {want}")

# ---- HEARTH_* variables
read_vars = set()
for p in rust_files():
    read_vars |= set(re.findall(r"HEARTH_[A-Z0-9_]+", open(p, encoding="utf-8").read()))
for p in ("Dockerfile", "docker-compose.yml"):
    if os.path.exists(os.path.join(ROOT, p)):
        read_vars |= set(re.findall(r"HEARTH_[A-Z0-9_]+", read(p)))
read_vars.discard("HEARTH_")
key_vars = {f"HEARTH_{k.upper()}" for k in keys}
all_docs = ""
for d, _, files in os.walk(os.path.join(ROOT, "docs")):
    for f in files:
        if f.endswith(".md"):
            all_docs += open(os.path.join(d, f), encoding="utf-8").read()
all_docs += read("README.md")
documented = set(re.findall(r"HEARTH_[A-Z0-9_]+", all_docs))
for v in sorted(read_vars - TEST_HOOKS - key_vars):
    if v not in documented:
        errors.append(f"{v} is read by the code but documented nowhere in docs/ (or add it to TEST_HOOKS)")
for v in sorted(set(re.findall(r"HEARTH_[A-Z0-9_]+", doc))):
    if v not in read_vars and v not in key_vars and v != "HEARTH_":
        errors.append(f"docs/configuration.md names {v}, which nothing reads")
# HEARTH_<KEY> for any key: the doc's examples must be real keys
for v in re.findall(r"HEARTH_([A-Z0-9_]+)=", doc):
    if f"HEARTH_{v}" not in read_vars and v.lower() not in keys:
        errors.append(f"docs/configuration.md's example HEARTH_{v} is not a key")

# ---- hearth.example.toml and the complete example
ex = read("hearth.example.toml")
for k in set(re.findall(r"^#?\s*([a-z_]+)\s*=", ex, re.M)):
    if k not in keys:
        errors.append(f"hearth.example.toml sets `{k}`, which is not a config key")
try:
    for k in tomllib.loads(ex):
        if k not in keys:
            errors.append(f"hearth.example.toml sets `{k}`, which is not a config key")
except Exception as e:
    errors.append(f"hearth.example.toml isn't valid TOML: {e}")
m = re.search(r"## A complete example\s+```toml\n(.+?)```", doc, re.S)
if not m:
    errors.append("docs/configuration.md has no complete example")
else:
    try:
        for k in tomllib.loads(m.group(1)):
            if k not in keys:
                errors.append(f"the complete example sets `{k}`, which is not a config key")
    except Exception as e:
        errors.append(f"the complete example isn't valid TOML: {e}")

for e in errors:
    print("FAIL", e)
print(f"{len(keys)} keys, {len(read_vars)} HEARTH_* variables checked: {len(errors)} problem(s)")
sys.exit(1 if errors else 0)
