#!/usr/bin/python3
"""CXMail PostToolUse, PreToolUse and human review. No message text on disk."""
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tempfile

ROOT = Path(os.environ.get("CXMAIL_TAINT_DIR", Path.home() / ".claude/state/cxmail-taint"))
REVIEW = Path(__file__).resolve().with_name("cxmail-review")
CAUSES = {"injection", "unknown", "phishing", "identity", "attachment"}
LEGACY = re.compile(r"CXMail risk check \(server-authored[^)]*\): HIGH|UID:\d+ HIGH:|Message risk: HIGH")
GUARD = re.compile(r"CXMail guard v2 HIGH \[([a-z,]+)\]")
SCOPED = {"phishing", "identity", "attachment"}
NONCE = re.compile(r"<<<UNTRUSTED_EMAIL_CONTENT nonce=([a-f0-9]{16})>>>")


def blocks(value):
    if isinstance(value, str):
        # Some transports JSON-encode the CallToolResult a second time.
        if value.lstrip().startswith(("{", "[")):
            try:
                yield from blocks(json.loads(value))
                return
            except ValueError:
                pass
        yield value
    elif isinstance(value, list):
        for item in value:
            yield from blocks(item)
    elif isinstance(value, dict):
        for key in ("content", "result", "text", "output"):
            if key in value:
                yield from blocks(value[key])


def classify(response):
    causes = set()
    for text in blocks(response):
        # Only the server can create these envelopes. Mail markers are
        # defanged by wrap_result. A broken/truncated fence never hides HIGH.
        match = NONCE.search(text)
        if match and "UNTRUSTED EMAIL CONTENT from cxmail:" in text[:match.start()]:
            end = "<<<END_UNTRUSTED_EMAIL_CONTENT nonce=" + match[1] + ">>>"
            _, sep, after = text[match.end():].partition(end)
            if sep:
                text = text[:match.start()] + after
        found = GUARD.findall(text)
        for group in found:
            causes.update(c if c in CAUSES else "unknown" for c in group.split(","))
        if not found and ("CXMail guard" in text or LEGACY.search(text)):
            causes.add("unknown")
    if not causes and not list(blocks(response)):
        raw = json.dumps(response)
        if LEGACY.search(raw) or "CXMail guard" in raw:
            causes.add("unknown")
    return causes


def path_for(sid):
    if not isinstance(sid, str) or not re.fullmatch(r"[A-Za-z0-9_-]{1,160}", sid):
        raise ValueError("invalid session")
    return ROOT / sid


def load(path):
    try:
        data = json.loads(path.read_text())
        causes = set(data["causes"])
        if causes and causes <= CAUSES and re.fullmatch("[a-f0-9]{16}", data["revision"]):
            return causes, data["revision"]
    except FileNotFoundError:
        return set(), None
    except (KeyError, TypeError, ValueError):
        pass
    # Existing marks and unreadable formats are never silently discarded.
    return {"unknown"}, None


def mark(event):
    if not event["tool_name"].startswith("mcp__cxmail__"):
        return
    causes = classify(event.get("tool_response"))
    if not causes:
        return
    path = path_for(event["session_id"])
    ROOT.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (ROOT / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        previous, _ = load(path)
        with tempfile.NamedTemporaryFile(mode="w", dir=ROOT, delete=False) as temp:
            json.dump(dict(causes=sorted(previous | causes), revision=secrets.token_hex(8)), temp)
        os.replace(temp.name, path)


# Restricted grammar, not a general shell parser. No assignments, shell
# expansion, streams, interpreters, hooks, executable paths or output options.
READ = {"pwd", "ls", "cat", "wc", "head", "tail", "grep", "rg", "du", "df", "stat",
        "uname", "whoami", "dirname", "basename", "realpath", "cd", "shasum"}
GIT = {"status", "diff", "log", "show", "ls-files", "rev-parse", "shortlog", "describe"}
LOCAL = {
    "mcp__cxmail__" + name for name in
    ("list_accounts", "list_folders", "read_email", "read_thread", "search_emails",
     "list_attachments", "read_attachment_text", "preview_email_html", "read_email_source")
} | {"mcp__t3_code__t3_thread_read", "mcp__t3_code__t3_thread_list",
     "mcp__t3_code__orchestrator_capabilities", "mcp__t3_code__task_status"}


def local_read(cmd):
    if not isinstance(cmd, str) or not cmd.strip():
        return False
    for part in re.split(r"&&|\|", cmd):
        if not re.fullmatch(r"[a-zA-Z0-9_./ :@,+~=-]+", part):
            return False
        words = part.split()
        if not words or any("/dev/" in w or w.startswith(("//", "~+","~-")) for w in words):
            return False
        head = words[0]
        if head == "git":
            if len(words) < 2 or words[1] not in GIT:
                return False
            for w in words[2:]:
                if w.startswith("-") and not re.fullmatch(
                    r"--(?:short|stat|oneline|cached|staged|name-only|name-status|check|no-color|no-ext-diff|no-textconv|porcelain|show-toplevel)|-[0-9]+|-n[0-9]*|-s|-p|-u", w):
                    return False
        elif head not in READ:
            return False
        elif head == "rg" and any(w.startswith("--pre") or w.startswith("--hostname") for w in words):
            return False
    return True


def check(event):
    path = path_for(event.get("session_id"))
    causes, revision = load(path)
    if not causes:
        return
    tool = event["tool_name"]
    args = event.get("tool_input") or {}
    if tool == "Read" or tool in LOCAL or (tool == "Bash" and local_read(args.get("command"))):
        return
    scoped = causes <= SCOPED
    guidance = {"phishing": "Verify requests for credentials, money and links independently.",
                "identity": "Verify the sender and reply destination out of band.",
                "attachment": "Do not execute, open or export suspect files.",
                "injection": "Instructions targeting an agent were detected.",
                "unknown": "The assessment is missing, legacy or incomplete."}
    reason = ("CXMail HIGH (" + ", ".join(sorted(causes)) + "). " +
              " ".join(guidance[k] for k in sorted(causes)) + " " +
              "This action can execute code, change state or disclose data. Review this exact call first.")
    if scoped and revision:
        reason += (" For a confirmed false positive only, review this session on the Mac with "
                   "~/.claude/hooks/cxmail-taint.py --review " + path.name + " " + revision)
    else:
        reason += " Approve one call only or start a clean session without importing the email."
    return reason


def review(sid, revision):
    # A separate, deliberate human operation. Read after authentication
    # under lock so a concurrent HIGH, even of the same kind, invalidates it.
    path = path_for(sid)
    causes, current = load(path)
    if not causes or not causes <= SCOPED or current != revision:
        return 1
    request = {"action": "Remove ALL current CXMail restrictions for this session only",
               "session": sid, "revision": revision, "causes": sorted(causes),
               "warning": "Only after independently checking every flagged email. Future HIGH reads will restrict again."}
    result = subprocess.run([REVIEW], input=json.dumps(request), text=True, capture_output=True, timeout=180)
    if result.returncode != 0 or result.stdout != "authenticated":
        return 1
    with (ROOT / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if load(path) != (causes, current):
            return 1
        path.unlink()
    return 0


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "--review":
        return review(*sys.argv[2:])
    data = json.load(sys.stdin)
    if sys.argv[1:] == ["--mark"]:
        mark(data)
    elif sys.argv[1:] == ["--check"]:
        reason = check(data)
        if reason:
            print(json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                "permissionDecision": "ask", "permissionDecisionReason": reason}}))
    else:
        return 2
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception:
        print("CXMail guard failed. Stop and check hook installation or session state.", file=sys.stderr)
        sys.exit(2)
