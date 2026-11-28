"""Runs the Home Assistant integration's tests (pytest with HA's test harness) and prints the
last line tests/run.sh reads. Skips, saying why, when the harness isn't installed.

    python tests/ha/run.py test_players.py test_library.py
"""

import os
import re
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
PY = os.environ.get("HEARTH_HA_PYTHON") or os.path.join(HERE, ".venv", "bin", "python")

def ready() -> bool:
    return os.path.exists(PY) and subprocess.run([PY, "-c", "import pytest_homeassistant_custom_component"], capture_output=True).returncode == 0


# first run: set up tests/ha/.venv with uv (as the UI tests install jsdom), when uv is there
if not ready() and not os.environ.get("HEARTH_HA_PYTHON") and shutil.which("uv"):
    venv = os.path.join(HERE, ".venv")
    env = {**os.environ, "VIRTUAL_ENV": venv}
    subprocess.run(["uv", "venv", "-q", "-p", "3.14", venv], capture_output=True)
    subprocess.run(["uv", "pip", "install", "-q", "-r", os.path.join(HERE, "requirements.txt")], env=env, capture_output=True)

if not ready():
    print(f"SKIP Home Assistant's test harness isn't installed ({PY}); see tests/ha/requirements.txt")
    print('{"failures":0,"skipped":true}')
    sys.exit(0)

files = sys.argv[1:] or ["."]
res = subprocess.run([PY, "-m", "pytest", "-c", os.path.join(HERE, "pytest.ini"), "-p", "no:cacheprovider", "-rA", "-q", *files], cwd=HERE, capture_output=True, text=True)
out = res.stdout + res.stderr
print("\n".join("  | " + l for l in out.splitlines()))
passed = [l for l in out.splitlines() if re.match(r"^PASSED \S+::", l)]
failed = [l for l in out.splitlines() if re.match(r"^(FAILED|ERROR) \S+::", l)]
for l in passed:
    print("PASS", l.split(" ", 1)[1])
for l in failed:
    print("FAIL", l.split(" ", 1)[1])
bad = len(failed) or (res.returncode != 0 and 1) or 0
print(f'{{"failures":{bad}}}')
