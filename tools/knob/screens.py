#!/usr/bin/env python3
"""Put every screen of the knob up with sample data and save a snapshot of each as PNG:
waiting, volume, volume-muted, vu, now, menu, kiosk. For checking the firmware and for the docs.

  screens.py OUTDIR [--port /dev/ttyACM0]

Leaves the knob waiting for Hearth again (it stops talking, so after 5 s the knob shows
"Waiting for Hearth")."""
import argparse, math, os, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import knobctl  # noqa: E402


def shot(k, out, name):
    w, h, data = k.snapshot()
    path = os.path.join(out, f"{name}.png")
    with open(path, "wb") as f:
        f.write(knobctl.rgb565_to_png(w, h, data))
    print(path)


def levels(k, secs, t0):
    end = time.time() + secs
    while time.time() < end:
        ph = time.time() - t0
        l = -14 + 6 * math.sin(ph * 3)
        r = -20 + 6 * math.sin(ph * 3 + 1)
        k.send({"t": "levels", "l": [l, l + 6], "r": [r, r + 6]})
        time.sleep(1 / 30)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("out")
    p.add_argument("--port", default=os.environ.get("HEARTH_KNOB", "/dev/ttyACM0"))
    a = p.parse_args()
    os.makedirs(a.out, exist_ok=True)
    k = knobctl.Knob(a.port)
    time.sleep(6)  # let it fall back to "waiting" if something talked to it before
    shot(k, a.out, "waiting")
    k.hello()
    k.send({"t": "settings", "rest": "vu", "led": "vu", "brightness": 70, "idle_s": 0, "accent": "#ff8a3d"})
    k.send({"t": "state", "zone": "Wohnzimmer", "volume": 42, "muted": False, "playing": True, "mode": "normal",
            "title": "Mörk Gryning", "artist": "Ensamhetens Död", "album": "Själens Sånger", "pos_ms": 95_000, "len_ms": 312_000})
    k.send_cover(1, 150, 150, knobctl.demo_cover())
    t0 = time.time()
    levels(k, 2.0, t0)
    shot(k, a.out, "vu")
    k.send({"t": "settings", "rest": "now"})
    levels(k, 0.5, t0)
    shot(k, a.out, "now")
    k.send({"t": "inject", "ev": "turn", "steps": 3})  # shows the volume screen with the preview
    ev = k.wait(lambda e: e.get("t") == "turn", 2)
    time.sleep(0.2)
    shot(k, a.out, "volume-preview")
    k.send({"t": "state", "volume": 45, "ack": ev["seq"] if ev else 0})
    k.send({"t": "settings", "rest": "volume"})
    time.sleep(0.3)
    shot(k, a.out, "volume")
    k.send({"t": "state", "muted": True})
    time.sleep(0.3)
    shot(k, a.out, "volume-muted")
    k.send({"t": "state", "muted": False})
    k.send(dict(knobctl.SAMPLE_MENU, sel=3))
    time.sleep(0.3)
    shot(k, a.out, "menu")
    k.send({"t": "menu", "close": True})
    k.send({"t": "state", "mode": "kiosk"})
    time.sleep(0.3)
    shot(k, a.out, "kiosk")
    k.send({"t": "state", "mode": "normal"})
    k.send({"t": "settings", "rest": "vu", "led": "volume", "idle_s": 60})
    k.close()


if __name__ == "__main__":
    main()
