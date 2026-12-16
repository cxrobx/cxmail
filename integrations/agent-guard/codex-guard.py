#!/usr/bin/env python3
"""Codex adapter for the Claude guard hooks.

A CXMail ask can be resolved by a separate, synchronous macOS human
review. No other guard can be overruled by that review. Install beside the
existing secret and quarantine guards. See specs/agent-risk.md.
"""
import json
import os
import subprocess
import sys
import time

HOOKS = os.path.dirname(os.path.abspath(__file__))
# Preserve existing trusted 20-second registrations. An outer timeout can
# be fail-open, so bound all children together, including macOS review.
PRE_BUDGET = 15
GUARD_TIMEOUT = 10
SHELL_TOOLS = {"Bash", "exec_command", "functions.exec_command", "shell", "shell_command"}
WEB_TOOLS = {"web_search", "WebSearch", "WebFetch", "web_fetch"}


def guards_for(tool):
    if tool in SHELL_TOOLS:
        return ["deny-secret-exposure.sh", "quarantine-exec-guard.py", "cxmail-taint-check.sh"]
    if tool.startswith("mcp__") or tool in WEB_TOOLS or tool in {"Agent", "Task", "spawn_agent", "apply_patch", "write_stdin"}:
        return ["cxmail-taint-check.sh"]
    return []


def normalize(data):
    """Guards key on Claude's names: shell tools become Bash with a string
    command; web tools become WebSearch/WebFetch."""
    d = dict(data)
    tool = str(d.get("tool_name") or "")
    ti = d.get("tool_input") if isinstance(d.get("tool_input"), dict) else {}
    if tool in SHELL_TOOLS:
        cmd = ti.get("command", ti.get("cmd", ""))
        if isinstance(cmd, list):
            # ["bash", "-lc", "<script>"] -> the script; otherwise join argv.
            cmd = cmd[-1] if len(cmd) >= 3 and cmd[1] in ("-c", "-lc") else " ".join(map(str, cmd))
        d["tool_name"], d["tool_input"] = "Bash", {**ti, "command": str(cmd or "")}
    elif tool in WEB_TOOLS:
        d["tool_name"] = "WebFetch" if "fetch" in tool.lower() else "WebSearch"
    return d


def run_guard(script, payload, deadline):
    path = os.path.join(HOOKS, script)
    # macOS Python 3.9 glob raises re.error on ordinary list literals
    # containing reversed character ranges. Use the newer stdlib when
    # installed. Never retry a failed guard under a different interpreter.
    python = "/usr/bin/python3"
    if script == "quarantine-exec-guard.py" and os.access("/opt/homebrew/bin/python3", os.X_OK):
        python = "/opt/homebrew/bin/python3"
    cmd = [python, "-I", "-S", path] if script.endswith(".py") else [path]
    try:
        p = subprocess.run(cmd, input=json.dumps(payload), capture_output=True, text=True,
                           timeout=min(GUARD_TIMEOUT, max(0.01, deadline - time.monotonic())))
    except Exception:
        return "deny", f"{script} unavailable. Check installation and retry."
    if p.returncode != 0:
        return "deny", f"{script} blocked this call or failed. Check the guard before retrying."
    out = p.stdout.strip()
    if not out:
        return None
    try:
        hso = json.loads(out).get("hookSpecificOutput") or {}
    except Exception:
        try:
            hso = json.loads(out.splitlines()[-1]).get("hookSpecificOutput") or {}
        except Exception:
            return "deny", f"{script} returned invalid output."
    d = hso.get("permissionDecision")
    if script == "cxmail-taint-check.sh" and d not in ("deny", "ask"):
        return "deny", "CXMail returned an unexpected guard decision."
    if d in ("deny", "ask"):
        return d, str(hso.get("permissionDecisionReason") or script)
    return None


CODEX_CONFIG = os.environ.get("CODEX_GUARD_CONFIG") or os.path.join(os.path.expanduser("~"), ".codex", "config.toml")


def prompt_tools(path=CODEX_CONFIG):
    """MCP tools that ~/.codex/config.toml marks approval_mode = "prompt", as
    mcp__<server>__<tool>. Regex, not tomllib: /usr/bin/python3 is 3.9."""
    import re
    try:
        text = open(path).read()
    except Exception:
        return set()
    out = set()
    for m in re.finditer(r'^\[mcp_servers\.("?)([^".\]]+)\1\.tools\.("?)([^".\]]+)\3\]\s*\n'
                         r'(?:[^\[\n].*\n|\s*\n)*?\s*approval_mode\s*=\s*"prompt"', text, re.M):
        out.add(f"mcp__{m.group(2)}__{m.group(4)}")
    return out


def bypass_verdict(data):
    """Live finding 2026-12-03: under full access (approval policy never, which
    Codex reports as permission_mode "bypassPermissions", and which every
    `codex exec` run reports) a tool with approval_mode = "prompt" runs WITHOUT
    asking. Nothing can prompt in that mode, so refuse those tools instead."""
    tool = str(data.get("tool_name") or "")
    if data.get("permission_mode") != "bypassPermissions" or not tool.startswith("mcp__"):
        return None
    if tool in prompt_tools():
        return ("deny", f"{tool} is set to ask first in ~/.codex/config.toml, but this Codex session runs "
                        "with approvals off (full access / exec), where nothing can ask. Refused. Run Codex "
                        "with approvals on, or do it in CXMail or Claude.")
    return None


def human_review(data, reason, deadline):
    if not all(data.get(k) for k in ("session_id", "tool_use_id", "cwd", "tool_name")):
        return False
    # Same invocation only. No reusable token, no persisted command, no
    # model-supplied "confirmed" bit. Show original args before normalization.
    request = {k: data[k] for k in ("session_id", "tool_use_id", "cwd", "tool_name", "tool_input")}
    request["action"] = "Approve only this one tool invocation"
    request["reason"] = reason.split(" For a confirmed false positive")[0]
    try:
        encoded = json.dumps(request, ensure_ascii=True, sort_keys=True)
        remaining = deadline - time.monotonic()
        if len(encoded) > 4096 or remaining < 1:
            return False
        result = subprocess.run([os.path.join(HOOKS, "cxmail-review")], input=encoded,
                                capture_output=True, text=True, timeout=remaining)
        return result.returncode == 0 and result.stdout == "authenticated"
    except (OSError, subprocess.TimeoutExpired):
        return False


def pre(data):
    deadline = time.monotonic() + PRE_BUDGET
    payload = normalize(data)
    verdicts = []
    mail_ask = None
    for guard in guards_for(str(data.get("tool_name") or "")):
        result = run_guard(guard, payload, deadline)
        if result and guard == "cxmail-taint-check.sh" and result[0] == "ask":
            mail_ask = result[1]
        elif result:
            verdicts.append(result)
    bv = bypass_verdict(data)
    if bv:
        verdicts.append(bv)
    if mail_ask and (verdicts or not human_review(data, mail_ask, deadline)):
        verdicts.append(("deny", mail_ask + " Codex did not receive authenticated approval. "
                         "Retry at the unlocked Mac. Review must finish within 15 seconds."))
    if not verdicts:
        return None
    reasons = [r for d, r in verdicts if d == "deny"]
    reasons += ["An independent guard requires interactive review in Claude. "
                "Codex cannot approve this request. " + r
                for d, r in verdicts if d == "ask"]
    return {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny",
                                   "permissionDecisionReason": " | ".join(reasons)}}


def post(data):
    if not str(data.get("tool_name") or "").startswith("mcp__cxmail__"):
        return
    subprocess.run(["/usr/bin/python3", "-I", os.path.join(HOOKS, "cxmail-taint.py"), "--mark"],
                   input=json.dumps(data), capture_output=True, text=True, timeout=GUARD_TIMEOUT, check=True)


def main():
    mode = sys.argv[1] if len(sys.argv) > 1 else "pre"
    try:
        data = json.load(sys.stdin)
    except Exception:
        return 2
    try:
        if mode == "post":
            post(data)
        else:
            out = pre(data)
            if out:
                print(json.dumps(out))
    except Exception:
        sys.stderr.write("CXMail guard failed. Stop and check hook installation.\n")
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
