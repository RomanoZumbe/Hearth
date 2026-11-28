#!/usr/bin/env python3
"""Tests against a real knob running the Hearth firmware (skipped when none is connected).
Uses the firmware's `inject` debug message to act as if the knob were turned, pressed or
touched, so it runs unattended.  Run: python3 tools/knob/test_device.py [--port /dev/ttyACM0]"""
import os, sys, time, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import knobctl  # noqa: E402

PORT = os.environ.get("HEARTH_KNOB", "/dev/ttyACM0")


def connected():
    if not os.path.exists(PORT):
        return False
    try:
        k = knobctl.Knob(PORT)
    except OSError:
        return False
    ok = k.hello(4) is not None
    k.close()
    return ok


@unittest.skipUnless(connected(), f"no Hearth knob on {PORT}")
class Device(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.k = knobctl.Knob(PORT)
        cls.hello = cls.k.hello()
        cls.k.send({"t": "settings", "rest": "vu", "idle_s": 0})
        cls.k.send({"t": "state", "zone": "Test", "volume": 20, "muted": False, "playing": False, "mode": "normal"})

    @classmethod
    def tearDownClass(cls):
        cls.k.send({"t": "menu", "close": True})
        cls.k.send({"t": "settings", "rest": "vu", "led": "volume", "idle_s": 60})
        cls.k.close()

    def ev(self, t, timeout=3):
        return self.k.wait(lambda e: e.get("t") == t, timeout)

    def test_hello(self):
        h = self.hello
        self.assertEqual((h["t"], h["proto"], h["board"], h["w"], h["h"]), ("hello", 1, "crowpanel-1.46", 360, 360))
        self.assertRegex(h["id"], r"^[0-9a-f]{12}$")

    def test_ping(self):
        self.k.send({"t": "ping", "n": 4242})
        self.assertEqual(self.ev("pong")["n"], 4242)

    def test_turn_reports_and_previews(self):
        self.k.send({"t": "inject", "ev": "turn", "steps": 2})
        e = self.ev("turn")
        self.assertEqual(e["steps"], 2)
        self.assertIn("seq", e)
        self.k.send({"t": "state", "volume": 22, "ack": e["seq"]})

    def test_buttons(self):
        for b in ("press", "long_press", "double_press"):
            self.k.send({"t": "inject", "ev": b})
            self.assertIsNotNone(self.ev(b), b)

    def test_touch(self):
        self.k.send({"t": "inject", "ev": "tap", "x": 100, "y": 200})
        e = self.ev("touch")
        self.assertEqual((e["g"], e["x"], e["y"]), ("tap", 100, 200))
        self.k.send({"t": "inject", "ev": "swipe", "dir": "left"})
        self.assertEqual(self.ev("touch")["dir"], "left")

    def test_menu(self):
        self.k.send(dict(knobctl.SAMPLE_MENU, sel=0))
        time.sleep(0.2)
        self.k.send({"t": "inject", "ev": "turn", "steps": 2})  # scrolls locally, no turn event
        self.k.send({"t": "inject", "ev": "press"})
        e = self.ev("menu_select")
        self.assertEqual((e["index"], e["id"]), (2, "next"))
        self.k.send({"t": "inject", "ev": "tap", "x": 180, "y": 180})  # tapping the highlighted row chooses it
        self.assertEqual(self.ev("menu_select")["id"], "next")
        self.k.send({"t": "inject", "ev": "long_press"})
        self.assertIsNotNone(self.ev("menu_back"))
        self.k.send({"t": "inject", "ev": "swipe", "dir": "right"})
        self.assertIsNotNone(self.ev("menu_back"))
        self.k.send({"t": "menu", "close": True})

    def test_cover_and_snapshot(self):
        self.k.send({"t": "settings", "rest": "now"})
        self.k.send({"t": "state", "title": "Test Track", "artist": "Tester", "playing": True, "pos_ms": 1000, "len_ms": 10000})
        self.k.send_cover(9, 150, 150, knobctl.demo_cover())
        time.sleep(0.5)
        w, h, data = self.k.snapshot()
        self.assertEqual((w, h, len(data)), (360, 360, 360 * 360 * 2))
        # the cover's middle is drawn (not the empty placeholder's dark grey)
        cx, cy = 180, 180 - 56
        v = data[(cy * w + cx) * 2] | data[(cy * w + cx) * 2 + 1] << 8
        self.assertNotEqual(v, 0)
        self.k.send({"t": "settings", "rest": "vu"})

    def test_bad_input_is_ignored(self):
        self.k._write(b"\x00garbage\x00" + bytes(range(1, 200)) + b"\x00")
        self.k.send({"t": "nonsense"})
        self.k._write(knobctl.encode(knobctl.MSG, b"{not json"))
        self.k.send({"t": "ping", "n": 1})
        self.assertEqual(self.ev("pong")["n"], 1)


if __name__ == "__main__":
    unittest.main(verbosity=2)
