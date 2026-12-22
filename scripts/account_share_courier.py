#!/usr/bin/env python3
"""Carry sealed account-sharing files between two Macs. Run on the mini.

Moves files from each Mac's AccountShare/outbox to the other's inbox. They are
sealed with a key this program never sees, so all it can check is a file's name
and size. A file leaves an outbox only after the other Mac says it has it. If
that answer is lost the file is delivered twice, and CXMail ignores the copy.

Nothing moves unless both Macs have turned sharing on: CXMail creates the inbox
then, and removes it when sharing is turned off.
"""

import base64
import fcntl
import json
import os
from pathlib import Path
import re
import shlex
import signal
import stat
import subprocess
import sys
import time

ROOT = Path.home() / "Library/Application Support/com.cxmail.app"
SHARE = "AccountShare"
# This job's own lock and status. Not in AccountShare, which CXMail deletes.
PRIVATE = "AccountShareCourier"
NAME = re.compile(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}\.cxshare")
MAX_FILE = 64 * 1024
MAX_FILES = 50
# One message between the two ends: every file at its largest, in base64.
MAX_LINE = 2 * MAX_FILES * MAX_FILE


def is_on(root):
    """CXMail made both folders, and neither is a link to somewhere else."""
    folders = [root / SHARE, root / SHARE / "inbox", root / SHARE / "outbox"]
    return all(f.is_dir() and not f.is_symlink() for f in folders)


def outgoing(root):
    """Files waiting to leave this Mac, as {name: base64}."""
    files = {}
    folder = root / SHARE / "outbox"
    for name in sorted(os.listdir(folder)):
        if len(files) == MAX_FILES:
            break
        if not NAME.fullmatch(name):
            continue
        try:
            fd = os.open(folder / name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        except OSError:
            continue
        with os.fdopen(fd, "rb") as file:
            if stat.S_ISREG(os.fstat(fd).st_mode):
                data = file.read(MAX_FILE + 1)
                if len(data) <= MAX_FILE:
                    files[name] = base64.b64encode(data).decode()
    return files


def deliver(root, files):
    """Put the other Mac's files in this inbox. Returns the names that arrived."""
    got = []
    inbox = root / SHARE / "inbox"
    for name, data in files.items():
        if len(got) == MAX_FILES:
            break
        if not NAME.fullmatch(name):
            continue
        data = base64.b64decode(data, validate=True)
        if len(data) > MAX_FILE:
            continue
        part = inbox / (name + ".part")
        try:
            part.unlink()
        except FileNotFoundError:
            pass
        fd = os.open(part, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
        with os.fdopen(fd, "wb") as file:
            file.write(data)
            file.flush()
            os.fsync(fd)
        os.replace(part, inbox / name)
        got.append(name)
    if got:
        # The other Mac deletes its copies on this answer, so be sure first.
        fd = os.open(inbox, os.O_RDONLY)
        os.fsync(fd)
        os.close(fd)
    return got


def delivered(root, names, sent):
    """The other Mac has these, so they can go. Only ones we really sent."""
    for name in names:
        if name in sent:
            (root / SHARE / "outbox" / name).unlink(missing_ok=True)


def send(stream, data):
    stream.write(json.dumps(data, separators=(",", ":")).encode() + b"\n")
    stream.flush()


def receive(stream):
    line = stream.readline(MAX_LINE)
    if not line.endswith(b"\n"):
        raise ConnectionError()
    return json.loads(line)


def peer(root):
    if not is_on(root):
        send(sys.stdout.buffer, None)
        return
    sent = outgoing(root)
    send(sys.stdout.buffer, sent)
    answer = receive(sys.stdin.buffer)
    delivered(root, answer["got"], sent)
    send(sys.stdout.buffer, deliver(root, answer["files"]))


def sync(root, command):
    # The other Mac runs this same program from standard input: nothing to
    # install there, no listener, no shell seeing a file name.
    source = Path(__file__).read_bytes()
    loader = f"import sys; exec(compile(sys.stdin.buffer.read({len(source)}), 'courier', 'exec'))"
    with subprocess.Popen(command(loader), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as proc:
        try:
            proc.stdin.write(source)
            proc.stdin.flush()
            theirs = receive(proc.stdout)
            if theirs is None:
                return {"other_mac": "off"}
            got = deliver(root, theirs)
            ours = outgoing(root)
            send(proc.stdin, {"got": got, "files": ours})
            arrived = receive(proc.stdout)
            delivered(root, arrived, ours)
            return {"other_mac": "on", "received": len(got), "sent": len(arrived)}
        finally:
            if proc.poll() is None:
                proc.kill()


def laptop(loader):
    return ["/usr/bin/ssh", "-T", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes",
            "-oConnectTimeout=8", "-oClearAllForwardings=yes", "-oForwardAgent=no",
            "laptop", "/usr/bin/python3 -I -c " + shlex.quote(loader) + " --peer"]


def timeout(*_):
    raise TimeoutError()


def run(root, command):
    if not is_on(root):
        return 0
    folder = root / PRIVATE
    folder.mkdir(mode=0o700, exist_ok=True)
    with (folder / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        status = folder / "status.json"
        report = json.loads(status.read_text()) if status.exists() else {}
        report["attempt"] = int(time.time())
        try:
            report.update(sync(root, command))
            report.update(result="ok", last_success=int(time.time()))
        except Exception as error:
            # The kind of failure only. No names, contents or SSH output.
            report["result"] = type(error).__name__
        temp = folder / "status.tmp"
        temp.unlink(missing_ok=True)
        with open(temp, "x") as file:
            file.write(json.dumps(report) + "\n")
        temp.replace(status)
        return int(report["result"] != "ok")


if __name__ == "__main__":
    os.umask(0o077)
    signal.signal(signal.SIGALRM, timeout)
    signal.alarm(35)
    if sys.argv[1:] == ["--peer"]:
        peer(ROOT)
    elif len(sys.argv) == 1:
        sys.exit(run(ROOT, laptop))
    else:
        sys.exit(2)
