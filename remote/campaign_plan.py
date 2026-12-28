"""Read-only review of local outreach proposals, separate from live templates."""

import hashlib
import json
from pathlib import Path
import os
import re
import stat
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

DIRECTORY = os.path.expanduser("~/Library/Application Support/CXMail Outreach")
MAX_BYTES = 8_000_000
STALE = {"error": "This proposal is out of date. Refresh the plan on the Mac."}

# Same ordered, integer/text/null projections as the signed helper. Only the
# digest crosses the API. Include even edits within the same timestamp second.
_SNAPSHOT = Path(__file__).with_name("campaign_snapshot.sql").read_text().strip().rstrip(";").split(";")


def _digest(data):
    return hashlib.sha256(data).hexdigest()


def _version(conn, cid):
    rows = [[tuple(row) for row in conn.execute(sql, (cid,))] for sql in _SNAPSHOT]
    return _digest(json.dumps(rows, ensure_ascii=False, separators=(",", ":")).encode())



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
    return _parse(raw.decode("utf-8"), cid), info.st_mtime, f"{info.st_mtime_ns}:{_digest(raw)}"


def _parse(raw, cid):
    plan = json.loads(raw, object_pairs_hook=_unique)
    if (not isinstance(plan, dict) or set(plan) != {"campaign_id", "sender_name", "assignments"}
            or plan["campaign_id"] != cid or not _line(plan["sender_name"], 80)
            or any(c in plan["sender_name"] for c in "<>@")
            or not isinstance(plan["assignments"], dict) or not plan["assignments"]):
        raise ValueError
    for key, arm in plan["assignments"].items():
        if not re.fullmatch("[1-9][0-9]{0,18}", key):
            raise ValueError
        _assignment(arm)
    if not 2 <= len({a["variant"] for a in plan["assignments"].values()}) <= 6:
        raise ValueError
    return plan


def outdated_draft(conn, cid):
    """True when rebuilding the prepared plan could unblock a draft nobody approved.

    Same drafts as `wording_waiting` in the signed helper: approval refuses them
    while an unapplied plan exists, so a stale plan leaves no way forward.
    """
    if not os.path.lexists(os.path.join(DIRECTORY, cid + ".json")) or not conn.execute("""
        SELECT 1 FROM campaigns c WHERE c.id=?
          AND (c.status='draft' OR (c.status NOT IN ('stopped','completed')
               AND NOT EXISTS(SELECT 1 FROM campaign_approvals a WHERE a.campaign_id=c.id)))
          AND NOT EXISTS(SELECT 1 FROM campaign_experiments e WHERE e.campaign_id=c.id)
    """, (cid,)).fetchone():
        return False
    return review(conn, "id=" + cid) == (409, STALE)


def review(conn, query, *, changes=False):
    """Use a single query-only snapshot. Never fall back to live copy."""
    match = re.fullmatch(r"id=(cmp_[0-9a-f]{32})", query)
    if not match:
        return 400, {"error": "Invalid campaign link."}
    cid = match[1]
    missing = 404, {"error": "No prepared plan is available for this campaign."}
    stale = 409, STALE
    conn.execute("BEGIN")
    stored = None
    if conn.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='campaign_experiments'").fetchone():
        stored = conn.execute("SELECT plan FROM campaign_experiments WHERE campaign_id=?", (cid,)).fetchone()
    if changes and not stored:
        # The phone opens the ordinary campaign screen when no plan is usable.
        # An outdated file must not leave a campaign link with nowhere to go.
        stale = missing
    if changes and stored:
        # A previously applied experiment belongs on its progress screen, even
        # after all deliveries finish or the source file has been removed.
        row = conn.execute("SELECT status, needs_reapproval, pause_reason FROM campaigns WHERE id=?", (cid,)).fetchone()
        if row and row["status"] == "paused" and row["pause_reason"] in ("approval_expired", "fingerprint_mismatch"):
            # Only a new approval restarts it, and that lives on the ordinary screen.
            return missing
        if row and tuple(row) != ("paused", 1, "experiment_review"):
            return 200, {"campaign_id": cid, "progress": True}
    try:
        if stored:
            plan = _parse(stored["plan"], cid)
        else:
            plan, prepared, file_version = _read(cid)
    except FileNotFoundError:
        return missing
    except (OSError, ValueError, ZoneInfoNotFoundError, RecursionError, OverflowError):
        return 422, {"error": "Couldn’t read this proposal. Check the plan on the Mac."}

    campaign = conn.execute("""
        SELECT c.id AS campaign_id, c.name, a.email AS sender_email, c.daily_cap,
               c.start_date, c.window_days, c.window_start_hour, c.window_end_hour,
               c.min_gap_seconds, c.max_gap_seconds, c.approval_ttl_days, c.needs_reapproval,
               c.status, CAST(strftime('%s',c.updated_at) AS INTEGER) AS changed
        FROM campaigns c JOIN accounts a ON a.id=c.account_id AND a.is_active=1
        WHERE c.id=? AND c.status IN ('draft','approved','sending','paused')
    """, (cid,)).fetchone()
    if not campaign:
        return stale
    campaign = dict(campaign)
    status, changed = campaign.pop("status"), campaign.pop("changed")
    if changed is None:
        return stale
    if stored and (status != "paused" or not campaign["needs_reapproval"]):
        return 409, {"error": "Already staged. Check the current status in Campaigns."}
    steps = conn.execute("""
        SELECT step_order, delay_days, delay_seconds_override FROM campaign_steps
        WHERE campaign_id=? ORDER BY step_order
    """, (cid,)).fetchall()
    if [s["step_order"] for s in steps] != [1, 2]:
        return stale
    if conn.execute("""
        SELECT 1 FROM campaign_sends s JOIN campaign_recipients r ON r.id=s.recipient_id
        WHERE s.campaign_id=? AND (r.status='pending' OR s.status IN ('pending','sending','unknown')) LIMIT 1
    """, (cid,)).fetchone():
        return 409, {"error": "Delivery is in progress or unresolved. Try again after it finishes."}
    rows = conn.execute("""
        SELECT id, email, CAST(strftime('%s',updated_at) AS INTEGER) AS changed
        FROM campaign_recipients WHERE campaign_id=? AND status='pending' ORDER BY id
    """, (cid,)).fetchall()
    arms = plan["assignments"]
    pending = {str(r["id"]) for r in rows}
    if (not pending.issubset(arms)
            or (not stored and any(r["changed"] is None or r["changed"] > prepared for r in rows))):
        return stale
    # The approved sequence keeps running between plan refreshes. Omit only
    # recipients with a confirmed first send since this file was prepared.
    # Never rewrite the proposal or relax desktop staging/approval checks.
    removed = arms.keys() - pending
    delivered = {}
    if stored:
        # A person may leave somebody out of an applied plan. Nothing sends to them.
        left_out = {str(r[0]) for r in conn.execute("""
            SELECT id FROM campaign_recipients
            WHERE campaign_id=? AND status='excluded' AND exclude_reason='removed'
        """, (cid,))} if removed else set()
        if not removed <= left_out:
            return stale
        removed = set()
    if removed:
        delivered = dict(conn.execute("""
            SELECT CAST(r.id AS TEXT), CAST(strftime('%s', s.claimed_at) AS INTEGER)
            FROM campaign_sends s JOIN campaign_recipients r
              ON r.id=s.recipient_id AND r.campaign_id=s.campaign_id
            WHERE s.campaign_id=? AND s.step_order=1 AND s.status='sent'
              AND CAST(strftime('%s',s.sent_at) AS INTEGER)>=?
              AND r.status IN ('active','done','replied','bounced','unsubscribed')
        """, (cid, int(prepared))))
        if not removed.issubset(delivered):
            return stale
    if not stored and changed > prepared:
        # The first claim also changes the campaign from approved to sending.
        # Require evidence of that transition and reject intervening edits.
        if (status != "sending"
                or not any(delivered[rid] == changed for rid in removed)
                or conn.execute("""
                    SELECT 1 FROM campaign_events WHERE campaign_id=?
                      AND event_type NOT IN ('message_sent','mailing_address_shown','mailing_address_hidden')
                      AND CAST(strftime('%s',created_at) AS INTEGER)>? LIMIT 1
                """, (cid, prepared)).fetchone()):
            return stale
    if not rows:
        if changes and stored:
            # Everyone it was for is out. Follow-ups may still wait, and the
            # ordinary screen is where those are approved.
            return missing
        return 409, {"error": "No recipients are waiting for a first email."}
    assignments = []
    for row in rows:
        arm = arms[str(row["id"])]
        subject = arm["subject"]
        reply = subject if subject.lower().startswith("re:") else "Re: " + subject
        assignments.append(dict(arm, id=row["id"], email=row["email"], followup_subject=reply))
    version = _version(conn, cid)
    if not stored:
        version = _digest(f"proposal-v1:{version}:{file_version}".encode())
    if changes:
        counts = dict(conn.execute("""
            SELECT r.status, count(*) FROM campaign_recipients r
            WHERE r.campaign_id=? AND r.status IN ('active','done')
              AND NOT EXISTS (SELECT 1 FROM campaign_sends s WHERE s.recipient_id=r.id AND s.status='failed')
            GROUP BY r.status
        """, (cid,)))
        campaign.update(continuing=counts.get("active", 0), completed=counts.get("done", 0))
    return 200, dict(campaign, staged=bool(stored), review_sha256=version, sender_name=plan["sender_name"], assignments=assignments,
                     delay_days=steps[1]["delay_days"], delay_seconds_override=steps[1]["delay_seconds_override"])
