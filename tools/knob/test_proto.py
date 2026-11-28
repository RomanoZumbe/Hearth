#!/usr/bin/env python3
"""Unit tests of the knob protocol framing: knobctl.py's Python implementation, and the
firmware's C implementation (frame.c) compiled for the host and compared byte for byte.
No device needed.  Run: python3 tools/knob/test_proto.py"""
import os, shutil, subprocess, sys, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import knobctl  # noqa: E402

FW_MAIN = os.path.join(HERE, "..", "..", "plugins", "knob", "firmware", "main")


def vectors():
    return [
        b"",
        b'{"t":"ping","n":7}',
        bytes(10),
        bytes(i % 255 + 1 for i in range(300)),
        bytes((i * 37) & 0xFF for i in range(600)),
    ]


class Framing(unittest.TestCase):
    def test_crc_check_value(self):
        self.assertEqual(knobctl.crc16(b"123456789"), 0x29B1)

    def test_round_trip_and_no_zero_inside(self):
        for v in vectors():
            enc = knobctl.encode(knobctl.MSG, v)
            self.assertEqual(enc[-1], 0)
            self.assertNotIn(0, enc[:-1])
            self.assertEqual(knobctl.decode(enc[:-1]), (knobctl.MSG, v))

    def test_resync_after_garbage_and_damage(self):
        rx = knobctl.Receiver()
        good = knobctl.encode(knobctl.MSG, b'{"t":"hello"}')
        bad = bytearray(knobctl.encode(knobctl.MSG, b'{"t":"x"}'))
        bad[3] ^= 0x01
        frames = rx.feed(b"ESP-ROM:esp32s3\r\nload:0x3fce\r\n\x00" + bytes(bad) + good)
        self.assertEqual(frames, [(knobctl.MSG, b'{"t":"hello"}')])
        self.assertEqual(rx.bad, 2)

    def test_split_across_reads(self):
        rx = knobctl.Receiver()
        enc = knobctl.encode(knobctl.LOG, b"hello log")
        out = []
        for i in range(len(enc)):
            out += rx.feed(enc[i:i + 1])
        self.assertEqual(out, [(knobctl.LOG, b"hello log")])

    def test_blob_header(self):
        p = knobctl.blob(knobctl.BLOB_COVER, 0x1234, 70000, 45000, b"abc")
        self.assertEqual(knobctl.unblob(p), (knobctl.BLOB_COVER, 0x1234, 70000, 45000, b"abc"))

    def test_png(self):
        png = knobctl.rgb565_to_png(2, 1, bytes([0x00, 0xF8, 0x1F, 0x00]))  # red, blue
        self.assertTrue(png.startswith(b"\x89PNG\r\n\x1a\n"))


class MatchesFirmware(unittest.TestCase):
    def test_c_encoder_matches_python(self):
        cc = shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
        if not cc:
            self.skipTest("no C compiler")
        with tempfile.TemporaryDirectory() as d:
            exe = os.path.join(d, "test_frame")
            subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", FW_MAIN, os.path.join(HERE, "test_frame.c"),
                            os.path.join(FW_MAIN, "frame.c"), "-o", exe], check=True)
            r = subprocess.run([exe], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            c_lines = r.stdout.split()
        py_lines = [knobctl.encode(knobctl.MSG, v).hex() for v in vectors()]
        self.assertEqual(c_lines, py_lines)


if __name__ == "__main__":
    unittest.main(verbosity=2)
