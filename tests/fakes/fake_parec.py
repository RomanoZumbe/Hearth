"""Fake capture of a Spotify device's sink: follows the file the fake browser plays into (like
`tail -f`) and passes the raw s16le stereo 48 kHz audio on to stdout.
argv: the sink's file."""
import os, sys, time

path = sys.argv[1]
open(path, "ab").close()
out = sys.stdout.buffer
parent = os.getppid()
with open(path, "rb") as f:
    f.seek(0, os.SEEK_END)
    while True:
        b = f.read(65536)
        if not b:
            # A real parec writes all the time (silence too) and ends on a broken pipe when
            # Hearth goes; this one only writes when audio arrives, so it watches its parent
            # instead, or it would outlive the test server.
            if os.getppid() != parent:
                break
            time.sleep(0.005)
            continue
        try:
            out.write(b)
            out.flush()
        except BrokenPipeError:
            break
