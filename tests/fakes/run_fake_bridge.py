"""Run a FakeBridge until killed: run_fake_bridge.py PORT '{"id":…, "name":…, "outputs":[…], "inputs":[…], "meta_file":…}'"""
import json, os, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake_bridge import FakeBridge  # noqa: E402

port, cfg = int(sys.argv[1]), json.loads(sys.argv[2])
fb = FakeBridge(port, id=cfg.get("id", "kitchen"), name=cfg.get("name", "Kitchen"), outputs=cfg.get("outputs", []), inputs=cfg.get("inputs", []), key=cfg.get("key"), features=cfg.get("features", []), arch=cfg.get("arch"))
fb.connected.wait(5)
print("connected", flush=True)
# "meta_file": whenever that file changes, its JSON goes out as InputMeta (message 28)
meta_file, seen = cfg.get("meta_file"), None
while not fb.ended.is_set():
    if meta_file and os.path.exists(meta_file):
        m = os.stat(meta_file).st_mtime_ns
        if m != seen:
            seen = m
            try:
                fb.send(28, open(meta_file, "rb").read())
            except OSError:
                pass
    time.sleep(0.2)
