"""Read-only review of local outreach proposals, separate from live templates."""

import json
import os
import re
import stat
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

DIRECTORY = os.path.expanduser("~/Library/Application Support/CXMail Outreach")
MAX_BYTES = 8_000_000


def _unique(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError
    return obj


def _line(value, limit):
    return (isinstance(value, str) and value.strip() and len(value.encode()) <= limit
            and value.isprintable())


def _assignment(arm):
    required = {"variant", "timezone", "subject", "opener", "followup"}
    if (not isinstance(arm, dict) or not required <= arm.keys() <= required | {"district"}
            or not _line(arm["variant"], 48) or arm["variant"] == "Original"
            or not _line(arm["subject"], 250) or not _line(arm["timezone"], 128)
            or arm.get("district") is not None and not _line(arm["district"], 200)):
        raise ValueError
    ZoneInfo(arm["timezone"])
    for key in ("subject", "opener", "followup"):
        text = arm[key]
        if (not isinstance(text, str) or not text.strip() or len(text.encode()) > 16000
                or any(bad in text for bad in ("\0", "<", "{{", "}}"))):
            raise ValueError


def _read(cid):
    # Open the directory and the final component without following symlinks.
    # Nonblocking open also avoids getting stuck on a substituted FIFO.
    directory = os.open(DIRECTORY, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fd = os.open(cid + ".json", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
    finally:
        os.close(directory)
    with os.fdopen(fd, "rb") as source:
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_size > MAX_BYTES:
            raise ValueError
        raw = source.read(MAX_BYTES + 1)
        if len(raw) != info.st_size or os.fstat(fd).st_mtime_ns != info.st_mtime_ns:
            raise ValueError
    plan = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique)
    if (not isinstance(plan, dict) or set(plan) != {"campaign_id", "sender_name", "assignments"}
            or plan["campaign_id"] != cid or not _line(plan["sender_name"], 80)
            or any(c in plan["sender_name"] for c in "<>@")
            or not isinstance(plan["assignments"], dict) or not plan["assignments"]):
        raise ValueError
    for arm in plan["assignments"].values():
        _assignment(arm)
    if not 2 <= len({a["variant"] for a in plan["assignments"].values()}) <= 6:
        raise ValueError
    return plan, info.st_mtime


def review(conn, query):
    """Use a single query-only snapshot. Never fall back to live copy."""
    match = re.fullmatch(r"id=(cmp_[0-9a-f]{32})", query)
    if not match:
        return 400, {"error": "Invalid campaign link."}
    cid = match[1]
    missing = 404, {"error": "No prepared plan is available for this campaign."}
    stale = 409, {"error": "This proposal is out of date. Refresh the plan on the Mac."}
    try:
        plan, prepared = _read(cid)
    except FileNotFoundError:
        return missing
    except (OSError, ValueError, ZoneInfoNotFoundError, RecursionError, OverflowError):
        return 422, {"error": "Couldn’t read this proposal. Check the plan on the Mac."}

    conn.execute("BEGIN")
    campaign = conn.execute("""
        SELECT c.id AS campaign_id, c.name, a.email AS sender_email, c.daily_cap,
               c.start_date, c.window_days, c.window_start_hour, c.window_end_hour
        FROM campaigns c JOIN accounts a ON a.id=c.account_id AND a.is_active=1
        WHERE c.id=? AND c.status IN ('draft','approved','sending','paused')
          AND CAST(strftime('%s',c.updated_at) AS INTEGER)<=?
    """, (cid, prepared)).fetchone()
    if not campaign:
        return stale
    # Older desktop versions have no experiments table yet.
    if (conn.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='campaign_experiments'").fetchone()
            and conn.execute("SELECT 1 FROM campaign_experiments WHERE campaign_id=?", (cid,)).fetchone()):
        return stale
    steps = conn.execute("""
        SELECT step_order, delay_days, delay_seconds_override FROM campaign_steps
        WHERE campaign_id=? ORDER BY step_order
    """, (cid,)).fetchall()
    if [s["step_order"] for s in steps] != [1, 2]:
        return stale
    if conn.execute("""
        SELECT 1 FROM campaign_sends s JOIN campaign_recipients r ON r.id=s.recipient_id
        WHERE s.campaign_id=? AND (r.status='pending' OR s.status='sending') LIMIT 1
    """, (cid,)).fetchone():
        return stale
    rows = conn.execute("""
        SELECT id, email, CAST(strftime('%s',updated_at) AS INTEGER) AS changed
        FROM campaign_recipients WHERE campaign_id=? AND status='pending' ORDER BY id
    """, (cid,)).fetchall()
    arms = plan["assignments"]
    if (set(arms) != {str(r["id"]) for r in rows}
            or any(r["changed"] is None or r["changed"] > prepared for r in rows)):
        return stale
    assignments = []
    for row in rows:
        arm = arms[str(row["id"])]
        subject = arm["subject"]
        reply = subject if subject.lower().startswith("re:") else "Re: " + subject
        assignments.append(dict(arm, id=row["id"], email=row["email"], followup_subject=reply))
    return 200, dict(campaign, sender_name=plan["sender_name"], assignments=assignments,
                     delay_days=steps[1]["delay_days"], delay_seconds_override=steps[1]["delay_seconds_override"])
