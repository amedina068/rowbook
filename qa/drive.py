#!/usr/bin/env python3
"""Sends UI commands to a running copy of the app. Reads one command from each line of stdin.

Usage: qa/drive.py <socket> <<'EOF'
click label:"New connection"
type hello
screenshot /tmp/one.png
EOF

Commands: click, move, drag, scroll, key, type, wait <ms>, find, windows, screenshot <path>,
resize <width> <height>, appearance light|dark. A target is `x y`, `label:"Text"`, `id:"name"`,
or `role:button`. Add `count=2` for a double click and `button=right` for a right click.
"""
import glob
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time


def screenshot(path):
    """The driver has no screenshots on Linux, so the compositor makes them."""
    time.sleep(0.4)
    run = os.path.dirname(os.path.abspath(sys.argv[1]))
    with tempfile.TemporaryDirectory(dir=run) as directory:
        env = {**os.environ, "XDG_RUNTIME_DIR": run, "WAYLAND_DISPLAY": "wl", "XDG_PICTURES_DIR": directory}
        program = os.environ.get("WESTON_SCREENSHOOTER", "weston-screenshooter")
        subprocess.run([program], cwd=directory, env=env, capture_output=True, timeout=20)
        files = glob.glob(directory + "/*.png")
        if not files:
            return "FAILED"
        shutil.move(files[0], path)
        return "saved"


connection = socket.socket(socket.AF_UNIX)
connection.settimeout(120)
connection.connect(sys.argv[1])
stream = connection.makefile("rw", encoding="utf-8")
for line in sys.stdin:
    line = line.strip()
    if not line or line.startswith("#"):
        continue
    if sys.platform == "linux" and line.startswith("screenshot "):
        print(f"{line} => {screenshot(line.split(None, 1)[1])}")
        continue
    stream.write(line + "\n")
    stream.flush()
    reply = stream.readline().strip()
    if not reply:
        sys.exit(f"The app stopped at: {line}")
    print(f"{line} => {reply}")
