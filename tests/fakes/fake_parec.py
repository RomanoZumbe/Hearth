"""Fake capture of a Spotify device's sink: follows the file the fake browser plays into (like
`tail -f`) and passes the raw s16le stereo 48 kHz audio on to stdout.
argv: the sink's file."""
import os, sys, time

path = sys.argv[1]
open(path, "ab").close()
out = sys.stdout.buffer
with open(path, "rb") as f:
    f.seek(0, os.SEEK_END)
    while True:
        b = f.read(65536)
        if not b:
            time.sleep(0.005)
            continue
        try:
            out.write(b)
            out.flush()
        except BrokenPipeError:
            break
