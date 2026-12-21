"""Hold the preference lock through the matrix shell's EXIT trap."""
import fcntl
import os
from pathlib import Path
import sys

root = Path.home() / "Library/Caches/com.cx.cxmail.simulator"
root.mkdir(mode=0o700, parents=True, exist_ok=True)
fd = os.open(root / "keyboard.lock", os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
try:
    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    print("Waiting for CXMail simulator tests to restore keyboard settings", file=sys.stderr)
    fcntl.flock(fd, fcntl.LOCK_EX)
os.set_inheritable(fd, True)
os.execv("/bin/bash", ["bash", "-seu", "--", *sys.argv[1:]])
