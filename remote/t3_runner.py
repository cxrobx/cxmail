"""Agent Mode's T3 Code runner: the running T3 server's MCP endpoint.

Agent Mode does not use the `t3` CLI to run sessions. The CLI cannot set a
permission mode, cannot interrupt a run, and its `thread send` answers a
pending question with the whole message. This module talks to the T3 server
that is already running on this Mac:

- Origin: `~/.t3/userdata/server-runtime.json` (`origin`). Read-only; nothing
  under `~/.t3/userdata` is ever written. Loopback only.
- Transport: a dedicated opener with no proxies and no redirects. Any 3xx is
  refused, so the bearer can never follow a redirect off this Mac.
- Credential: one short-lived bearer token per run, minted with
  `t3 auth session issue --subject mcp-client --label
  cxmail-agent-mode-<run>-<nonce>` and revoked when the run ends. The exact
  label is journaled (a 0600 file of labels and session ids, never tokens)
  before the CLI runs, so a session minted by an issue that timed out is
  still ours to find. A revoke is verified against `t3 auth session list`;
  `reconcile()` revokes only sessions whose label is in the journal and that
  no live run holds, never another client's session that merely shares the
  prefix. Issuance and cleanup hold one lock, waited for no longer than the
  run's deadline. A journal that cannot be written means nothing is issued;
  an ambiguous issue stays journaled until its TTL has passed. The token lives only in memory
  and is never logged, printed, persisted or put into an exception message.
  A reply that echoes it, raw or JSON-escaped at any layer, is refused.
- Protocol: MCP streamable HTTP at `<origin>/mcp`, read as a bounded stream:
  the whole exchange (connect, headers, body) is shut down when its time runs
  out, and every socket read is limited to the time left before the run's
  monotonic deadline. A string-valued structured output is decoded here and
  secret-checked as a final object. Only the reply whose JSON-RPC id matches the request is
  accepted, and the MCP session id is fixed by `initialize`.

T3 contracts (official `t3` 0.1.14 CLI / 0.1.16 server, checked in the bundle):
- An `mcp-client` session minted by the CLI has no runtime-mode ceiling of its
  own, so T3 caps it at `approval-required`. Nothing broader can launch.
- `clientRequestId` is idempotent per credential session only
  (`client:<sessionId>`); the launch's thread id is derived from that
  namespace and the request id. So an uncertain launch or queued send is
  retried once, with the same request id on the same credential, which
  returns the original rather than starting a second. Nothing is ever
  stopped by title: an interrupt names the exact thread and run.
- `t3_thread_wait` returns no pending question ids; questions come from
  `t3_pending_request` `list` then `read`. Approvals are never listed.

`AgentMode` only sees the `T3Runner` interface (`session(ttl, label, deadline)`
returning a client with the methods below, plus `reconcile()`), so tests
inject a fake and never reach a real server.
"""
import http.client
import json
import math
import os
import re
import socket
import subprocess
import threading
import time
import urllib.error
import urllib.request
import uuid

PROTOCOL_VERSION = "2025-06-18"
# `%`: T3 percent-encodes a thread id inside a run id ("run:thread:mcp%3A…:ordinal:1").
SAFE_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9:._%-]{0,199}$")
THREAD_LINK = re.compile(r"^https://app\.t3\.codes/threads/([A-Za-z0-9][A-Za-z0-9:._-]{0,199})/([A-Za-z0-9][A-Za-z0-9:._-]{0,199})$")
LOOPBACK_ORIGIN = re.compile(r"http://(127\.0\.0\.1|localhost|\[::1\]):\d{1,5}")
TOKEN_LABEL = "cxmail-agent-mode"
# Seconds a run's own credential cleanup may take in total (lock wait, revoke,
# verify). Anything left over stays journaled for the next reconcile pass.
RELEASE_BUDGET = 20
MAX_RESPONSE_BYTES = 4 * 1024 * 1024
# Thread statuses after which a run has nothing more to report.
TERMINAL = {"completed", "interrupted", "failed", "cancelled", "rolled_back"}
# A thread in one of these is busy or waiting on the user: never queue into it.
BUSY = {"preparing", "queued", "starting", "running", "waiting"}
INTERRUPT_CONFIRMED = {"interrupt_requested", "no_active_run"} | TERMINAL


class T3Error(Exception):
    """A T3 call failed. Messages are fixed local text: never the token, never
    text from a T3 response.

    `ambiguous` is True when the call may or may not have taken effect (no
    answer, a timeout, an unreadable reply), False for a definite refusal.
    """

    def __init__(self, message, ambiguous=True):
        super().__init__(message)
        self.ambiguous = ambiguous


class T3Timeout(T3Error, TimeoutError):
    """The run's deadline passed during a T3 call."""


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None  # The default error handler then raises HTTPError(3xx).


class _ClosingResponse(http.client.HTTPResponse):
    def begin(self):
        # http.client leaves a response whose status line or headers failed
        # (a timeout, a shut-down socket) open: close it here.
        try:
            super().begin()
        except BaseException:
            self.close()
            raise


class _DeadlineConnection(http.client.HTTPConnection):
    """An HTTP connection whose whole exchange (connect, a trickled status
    line and headers, the body) ends when its timeout runs out: a timer shuts
    the socket down then. The ordinary socket timeout bounds only each read,
    so a server sending one header byte at a time could otherwise outlast
    the run's deadline (M13)."""

    response_class = _ClosingResponse

    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self._end = time.monotonic() + self.timeout if isinstance(self.timeout, (int, float)) else None
        self._timer = None

    def connect(self):
        super().connect()
        if self._end is None:
            return
        sock = self.sock

        def expire():
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

        self._timer = threading.Timer(max(0.0, self._end - time.monotonic()), expire)
        self._timer.daemon = True
        self._timer.start()

    def close(self):
        if self._timer is not None:
            self._timer.cancel()
        super().close()


class _DeadlineHandler(urllib.request.HTTPHandler):
    def http_open(self, req):
        return self.do_open(_DeadlineConnection, req)


def loopback_urlopen():
    """No proxies (a proxy would see the bearer), no redirects, and every
    request bounded as a whole by its timeout."""
    return urllib.request.build_opener(urllib.request.ProxyHandler({}), _NoRedirect(), _DeadlineHandler()).open


def _safe_id(value):
    return isinstance(value, str) and SAFE_ID.match(value) is not None


def contains_secret(value, secret, depth=0):
    """Whether `secret` appears in any decoded string (or key) of `value`."""
    if not secret or depth > 64:
        return bool(secret) and depth > 64
    if isinstance(value, str):
        return secret in value
    if isinstance(value, dict):
        return any(contains_secret(k, secret, depth + 1) or contains_secret(v, secret, depth + 1)
                   for k, v in value.items())
    if isinstance(value, (list, tuple)):
        return any(contains_secret(v, secret, depth + 1) for v in value)
    return False


def _socket_of(resp):
    """The response's socket, for a per-read timeout (best effort)."""
    fp = getattr(resp, "fp", None)
    raw = getattr(fp, "raw", None)
    return getattr(raw, "_sock", None)


class T3Client:
    """One MCP session with one bearer token. Not shared between threads."""

    def __init__(self, origin, token, urlopen=None, deadline=None):
        self._origin = origin.rstrip("/")
        self._token = token
        self._urlopen = urlopen or loopback_urlopen()
        self._deadline = deadline  # time.monotonic() value, or None
        self._sid = None
        self._n = 0
        # The non-secret T3 credential session id (set by `_Session`), so a
        # run can journal which credential dispatched it.
        self.session_id = None

    # -- transport -------------------------------------------------------
    def _headers(self):
        h = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
            "Authorization": "Bearer " + self._token,
            "MCP-Protocol-Version": PROTOCOL_VERSION,
        }
        if self._sid:
            h["Mcp-Session-Id"] = self._sid
        return h

    def _budget(self, timeout, grace):
        if self._deadline is None or grace:
            return timeout, time.monotonic() + timeout
        remaining = self._deadline - time.monotonic()
        if remaining <= 0:
            raise T3Timeout("The Agent Mode run timed out.")
        t = min(timeout, remaining)
        return t, time.monotonic() + t

    def _read(self, resp, until):
        chunks, total = [], 0
        sock = _socket_of(resp)
        # read1 returns what has arrived (one socket read at most), so a slow
        # trickle cannot keep one call running past the deadline.
        reader = getattr(resp, "read1", None) or resp.read
        while True:
            left = until - time.monotonic()
            if left <= 0:
                raise T3Timeout("T3 Code took too long to answer.")
            if sock is not None:
                try:
                    sock.settimeout(left)
                except OSError:
                    pass
            try:
                chunk = reader(65536)
            except TypeError:
                chunk = resp.read()  # minimal test doubles
                chunks.append(chunk)
                total += len(chunk or b"")
                break
            if not chunk:
                break
            chunks.append(chunk)
            total += len(chunk)
            if total > MAX_RESPONSE_BYTES:
                raise T3Error("T3 Code sent an oversized reply.")
        if total > MAX_RESPONSE_BYTES:
            raise T3Error("T3 Code sent an oversized reply.")
        return b"".join(c for c in chunks if c).decode("utf-8", "replace")

    def _post(self, body, timeout, want_id, initialize=False, grace=False):
        t, until = self._budget(timeout, grace)
        req = urllib.request.Request(self._origin + "/mcp", json.dumps(body).encode(), self._headers(), method="POST")
        try:
            with self._urlopen(req, timeout=t) as resp:
                status = getattr(resp, "status", None) or getattr(resp, "code", None) or 200
                if 300 <= int(status) < 400:
                    raise T3Error("T3 Code tried to redirect the request; it was refused.", ambiguous=False)
                sid = resp.headers.get("Mcp-Session-Id")
                if initialize:
                    if sid is not None and not _safe_id(sid):
                        raise T3Error("T3 Code sent an invalid MCP session.", ambiguous=False)
                    self._sid = sid
                elif sid is not None and sid != self._sid:
                    raise T3Error("T3 Code changed the MCP session mid-run.")
                raw = self._read(resp, until)
        except urllib.error.HTTPError as e:
            # Status only: a response body could echo request headers. The
            # error holds the open response: close it unread.
            try:
                e.close()
            except Exception:
                pass
            if 300 <= e.code < 400:
                raise T3Error("T3 Code tried to redirect the request; it was refused.", ambiguous=False) from None
            raise T3Error("T3 Code refused the request (HTTP {}).".format(e.code),
                          ambiguous=e.code == 408 or e.code >= 500) from None
        except T3Error:
            raise
        except (TimeoutError, OSError, urllib.error.URLError, ValueError):
            if self._deadline is not None and not grace and time.monotonic() >= self._deadline:
                raise T3Timeout("The Agent Mode run timed out.") from None
            raise T3Error("T3 Code is not answering on this Mac.") from None
        if self._token and self._token in raw:
            raise T3Error("T3 Code echoed the credential; the reply was refused.", ambiguous=False)
        if want_id is None:
            return None
        msg = parse_rpc_response(raw, want_id)
        # JSON escapes (a backslash-u sequence) hide an echo from the raw check: look again
        # at every decoded string.
        if contains_secret(msg, self._token):
            raise T3Error("T3 Code echoed the credential; the reply was refused.", ambiguous=False)
        return msg

    def _rpc(self, method, params, timeout=30, initialize=False, grace=False):
        self._n += 1
        rid = self._n
        return self._post({"jsonrpc": "2.0", "id": rid, "method": method, "params": params}, timeout, rid,
                          initialize=initialize, grace=grace)

    def open(self):
        init = self._rpc("initialize", {
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "cxmail-agent-mode", "version": "1"},
        }, initialize=True)
        if not isinstance(init, dict) or "result" not in init:
            raise T3Error("T3 Code did not accept the MCP session.", ambiguous=False)
        self._post({"jsonrpc": "2.0", "method": "notifications/initialized"}, 30, None)
        return self

    def call(self, tool, args, timeout=30, grace=False):
        res = self._rpc("tools/call", {"name": tool, "arguments": args}, timeout=timeout, grace=grace)
        data = tool_result(tool, res)
        # The text block is a second JSON layer: check its decoded strings too.
        if contains_secret(data, self._token):
            raise T3Error("T3 Code echoed the credential; the reply was refused.", ambiguous=False)
        return data

    # -- tools -----------------------------------------------------------
    def projects(self):
        out, cursor = [], 0
        for _ in range(20):
            page = self.call("t3_project_list", {"cursor": cursor, "limit": 100})
            items = page.get("projects") if isinstance(page, dict) else None
            if not isinstance(items, list):
                break
            out.extend(p for p in items if isinstance(p, dict))
            nxt = page.get("nextCursor")
            if type(nxt) is not int or nxt <= cursor:
                break
            cursor = nxt
        return out

    def project_for_path(self, path):
        return project_for_path(self.projects(), path)

    def launch(self, project_id, title, message, runtime_mode, output_schema, client_request_id):
        res = self.call("t3_thread_launch", {
            "projectId": project_id,
            "title": title,
            "message": message,
            "runtimeMode": runtime_mode,
            "interactionMode": "default",
            "workspaceStrategy": {"type": "root"},
            "outputSchema": output_schema,
            "clientRequestId": client_request_id,
        }, timeout=60)
        thread_id = res.get("threadId")
        if not _safe_id(thread_id):
            raise T3Error("T3 Code did not return a thread.")
        run_id = res.get("runId")
        if run_id is not None and not _safe_id(run_id):
            raise T3Error("T3 Code returned an invalid run.")
        return {"thread_id": thread_id, "run_id": run_id, "environment_id": link_environment(res.get("link"))}

    def thread_state(self, thread_id):
        # timeoutMs 1: returns at once with the latest run's status.
        res = self.call("t3_thread_wait", {"threadId": thread_id, "timeoutMs": 1}, timeout=30)
        return self._checked(wait_state(res, thread_id, None))

    def send_queued(self, thread_id, message, output_schema, client_request_id):
        # `queue` starts a new turn; unlike `auto` it can never answer a
        # pending question or steer the running turn.
        res = self.call("t3_thread_send", {
            "threadId": thread_id,
            "message": message,
            "mode": "queue",
            "outputSchema": output_schema,
            "clientRequestId": client_request_id,
        }, timeout=60)
        if res.get("threadId", thread_id) != thread_id:
            raise T3Error("T3 Code queued the message on another thread.", ambiguous=False)
        run_id = res.get("runId")
        if not _safe_id(run_id):
            raise T3Error("T3 Code did not queue the message.")
        return {"run_id": run_id}

    def wait(self, thread_id, run_id, timeout_ms):
        args = {"threadId": thread_id, "timeoutMs": max(1, min(45000, int(timeout_ms)))}
        if run_id:
            args["runId"] = run_id
        res = self.call("t3_thread_wait", args, timeout=max(5, args["timeoutMs"] / 1000.0 + 15))
        return self._checked(wait_state(res, thread_id, run_id))

    def _checked(self, state):
        """The final, decoded object must not carry the credential either."""
        if contains_secret(state, self._token):
            raise T3Error("T3 Code echoed the credential; the reply was refused.", ambiguous=False)
        return state

    def pending_questions(self, thread_id):
        """The thread's pending questions, joined (approvals are never listed)."""
        listed = self.call("t3_pending_request", {"action": "list", "threadId": thread_id})
        ids = [i for i in (listed.get("requestIds") or []) if _safe_id(i)][:5]
        parts = []
        for rid in ids:
            res = self.call("t3_pending_request", {"action": "read", "threadId": thread_id, "requestId": rid})
            text = question_text(res)
            if text:
                parts.append(text)
        return {"ids": ids, "text": " ".join(parts)[:1000]}

    def interrupt(self, thread_id, run_id, reason="CXMail Agent Mode stopped this run."):
        """Interrupt exactly one recorded run. True once T3 confirms:
        interrupt requested, nothing to stop, or ended.

        Never thread-wide: `stop` would end the whole thread, including a
        person's own turn or delegated tasks, so it is never sent, and with
        no recorded run id there is nothing to interrupt.
        """
        if not _safe_id(thread_id) or not _safe_id(run_id):
            raise T3Error("No exact T3 run to interrupt.", ambiguous=False)
        args = {"threadId": thread_id, "runId": run_id, "reason": reason}
        res = self.call("t3_thread_interrupt", args, timeout=20, grace=True)
        return res.get("status") in INTERRUPT_CONFIRMED


class T3Runner:
    """Mints a per-run credential and opens an MCP session to local T3.

    Every credential this runner asks for is journaled by its exact label
    before the CLI runs (`journal_file`, 0600: labels and session ids only,
    never tokens), so cleanup can find a session minted by an issue that
    timed out or a process that crashed. Cleanup revokes only journaled
    labels; a session someone else issued with a similar label is never
    touched. Issuance and cleanup share one lock, so cleanup never sees a
    credential that is minted but not yet marked live.
    """

    def __init__(self, cli, runtime_file=None, run=None, urlopen=None, environment_file=None,
                 journal_file=None):
        self._cli = cli  # callable returning the t3 binary path
        self._runtime_file = runtime_file or os.path.expanduser("~/.t3/userdata/server-runtime.json")
        self._environment_file = environment_file or os.path.expanduser("~/.t3/userdata/environment-id")
        self._run = run or subprocess.run
        self._urlopen = urlopen
        self._journal_file = journal_file
        self._lock = threading.RLock()
        self._budget = threading.local()   # .end: monotonic end of a bounded cleanup
        self._live = set()          # labels of sessions an open run holds
        self._journal = self._load_journal()   # label -> {"sid", "expires"}

    # -- journal -----------------------------------------------------------
    def _load_journal(self):
        if not self._journal_file:
            return {}
        try:
            if os.path.islink(self._journal_file):
                return {}
            with open(self._journal_file, encoding="utf-8") as f:
                data = json.load(f)
        except (OSError, ValueError):
            return {}
        if not isinstance(data, dict):
            return {}
        out = {}
        for k, v in data.items():
            if not (isinstance(k, str) and _safe_label(k)):
                continue
            if isinstance(v, dict):
                sid = v.get("sid") if _safe_id(v.get("sid")) else None
                exp = v.get("expires")
                exp = float(exp) if isinstance(exp, (int, float)) and not isinstance(exp, bool) else None
            else:  # an older journal: label -> session id
                sid, exp = (v if _safe_id(v) else None), None
            out[k] = {"sid": sid, "expires": exp}
        return out

    def _save_journal(self):
        """Write the journal (labels, session ids, expiry; never tokens).
        Returns False when it could not be written."""
        if not self._journal_file:
            return True
        parent = os.path.dirname(self._journal_file) or "."
        try:
            os.makedirs(parent, mode=0o700, exist_ok=True)
            tmp = self._journal_file + ".tmp"
            fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, "w", encoding="utf-8") as f:
                json.dump(self._journal, f)
            os.replace(tmp, self._journal_file)
            return True
        except OSError:
            return False

    def _sid(self, label):
        entry = self._journal.get(label)
        return entry.get("sid") if isinstance(entry, dict) else None

    def _acquire(self, timeout):
        """The credential lock, waited for at most `timeout` seconds (M13)."""
        return self._lock.acquire(timeout=max(0.01, timeout))

    @property
    def dirty(self):
        """A journaled credential that no live run holds still needs cleanup."""
        return any(label not in self._live for label in list(self._journal))

    @dirty.setter
    def dirty(self, value):
        # Kept for callers that mark the runner after a crash: the journal
        # (not a flag) decides what cleanup does.
        pass

    def origin(self):
        try:
            with open(self._runtime_file, encoding="utf-8") as f:
                data = json.load(f)
        except (OSError, ValueError):
            raise T3Error("T3 Code is not running on this Mac.", ambiguous=False) from None
        origin = data.get("origin") if isinstance(data, dict) else None
        if not isinstance(origin, str) or not LOOPBACK_ORIGIN.fullmatch(origin):
            raise T3Error("T3 Code's runtime file has no local origin.", ambiguous=False)
        return origin

    def environment_id(self):
        """This Mac's T3 environment id (read-only), or None."""
        try:
            with open(self._environment_file, encoding="utf-8") as f:
                env = f.read().strip()
        except OSError:
            return None
        return env if _safe_id(env) else None

    def _cmd(self, argv, timeout):
        return self._run([self._cli()] + argv, capture_output=True, text=True,
                         timeout=max(1, timeout), stdin=subprocess.DEVNULL)

    def _issue(self, ttl_seconds, label, timeout, deadline=None):
        """Mint a credential under `label` (journaled first). Returns (token, sid).

        Fail closed: if the journal cannot be written, nothing is issued, so
        a credential can never exist that cleanup does not know about.
        """
        minutes = max(5, int(math.ceil(ttl_seconds / 60.0)))
        if not self._acquire(timeout):
            raise T3Timeout("T3 Code credentials are busy; the run timed out.")
        try:
            if deadline is not None:
                timeout = min(timeout, deadline - time.monotonic())
                if timeout <= 0:
                    raise T3Timeout("The Agent Mode run timed out.")
            # Kept (even if the issue's result is unclear) until the
            # credential would have expired on its own, plus a margin.
            self._journal[label] = {"sid": None, "expires": time.time() + minutes * 60 + 300}
            if not self._save_journal():
                self._journal.pop(label, None)
                raise T3Error("Couldn't record the T3 Code credential; nothing was issued.", ambiguous=False)
            self._live.add(label)
            try:
                p = self._cmd(["auth", "session", "issue",
                               "--scope", "orchestration:read", "--scope", "orchestration:operate",
                               "--subject", "mcp-client", "--ttl", "{}m".format(minutes),
                               "--label", label, "--json"], timeout)
            except (OSError, subprocess.TimeoutExpired):
                # It may have been minted before the timeout: the journaled
                # label lets cleanup find it.
                self._live.discard(label)
                raise T3Error("Couldn't get a T3 Code credential.") from None
            try:
                if p.returncode != 0:
                    raise T3Error("Couldn't get a T3 Code credential.")
                try:
                    data = json.loads(p.stdout)
                except ValueError:
                    raise T3Error("Couldn't read the T3 Code credential.") from None
                if not isinstance(data, dict):
                    data = {}
                token, sid = data.get("token"), data.get("sessionId")
                if not isinstance(token, str) or not token or not _safe_id(sid):
                    raise T3Error("Couldn't read the T3 Code credential.")
            except T3Error:
                self._live.discard(label)
                raise
            self._journal[label]["sid"] = sid
            self._save_journal()  # memory has it either way; the next save retries
            return token, sid
        finally:
            self._lock.release()

    def list_sessions(self):
        """Active sessions, without tokens (`t3 auth session list --json`)."""
        try:
            p = self._cmd(["auth", "session", "list", "--json"], self._step(30))
        except (OSError, subprocess.TimeoutExpired):
            raise T3Error("Couldn't list T3 Code sessions.") from None
        if p.returncode != 0:
            raise T3Error("Couldn't list T3 Code sessions.")
        try:
            data = json.loads(p.stdout)
        except ValueError:
            raise T3Error("Couldn't read the T3 Code sessions.") from None
        if isinstance(data, dict):
            data = data.get("sessions")
        if not isinstance(data, list):
            raise T3Error("Couldn't read the T3 Code sessions.")
        return [s for s in data if isinstance(s, dict)]

    @staticmethod
    def _label_of(session):
        client = session.get("client") if isinstance(session.get("client"), dict) else {}
        label = client.get("label") or session.get("label") or ""
        return label if isinstance(label, str) else ""

    def _matches(self, session, label, sid):
        """Exactly the credential this runner issued under `label`."""
        if session.get("subject") != "mcp-client":
            return False
        if sid is not None:
            return session.get("sessionId") == sid
        return self._label_of(session) == label

    def _step(self, timeout):
        """A CLI step's timeout within the current cleanup budget (M-c)."""
        end = getattr(self._budget, "end", None)
        if end is None:
            return timeout
        left = end - time.monotonic()
        if left <= 0:
            raise subprocess.TimeoutExpired("t3", 0)
        return min(timeout, left)

    def _revoke_label(self, label, sessions=None):
        """Revoke the journaled credential `label`; True once it is verifiably gone."""
        sid = self._sid(label)
        if sid is not None:
            targets = [sid]  # known exactly: revoke it even if listing fails
        else:
            # Minted by an issue that timed out: find it by its exact label.
            try:
                listed = self.list_sessions() if sessions is None else sessions
            except T3Error:
                return False
            targets = [s.get("sessionId") for s in listed
                       if self._matches(s, label, None) and _safe_id(s.get("sessionId"))]
        if not targets and sid is None:
            # Nothing listed under the label yet: the ambiguous issue may
            # still surface (or never have minted). Keep the entry until the
            # credential would have expired on its own (M6).
            exp = (self._journal.get(label) or {}).get("expires")
            if exp is not None and time.time() < exp:
                return False
        ok = True
        for target in targets:
            try:
                ok = self._cmd(["auth", "session", "revoke", target], self._step(30)).returncode == 0 and ok
            except (OSError, subprocess.TimeoutExpired):
                ok = False
        if ok and targets:
            try:
                ok = not any(self._matches(s, label, sid) for s in self.list_sessions())
            except T3Error:
                ok = False
        if ok:
            self._journal.pop(label, None)
            self._save_journal()
        return ok

    def release(self, label, timeout=RELEASE_BUDGET):
        """A run is done with `label`: revoke it now (verified). The whole
        cleanup (lock wait, revoke, verify) is bounded by `timeout` seconds;
        whatever is unfinished then stays journaled for `reconcile()`."""
        self._live.discard(label)
        end = time.monotonic() + timeout
        if not self._acquire(timeout):
            return False
        try:
            if label not in self._journal:
                return True
            self._budget.end = end
            try:
                return self._revoke_label(label)
            finally:
                self._budget.end = None
        finally:
            self._lock.release()

    def reconcile(self, timeout=5):
        """Revoke every journaled credential no live run holds. True when clean."""
        if not self._acquire(timeout):
            return False
        try:
            todo = [label for label in self._journal if label not in self._live]
            if not todo:
                return True
            try:
                sessions = self.list_sessions()
            except T3Error:
                return False
            clean = True
            for label in todo:
                clean = self._revoke_label(label, sessions) and clean
            return clean
        finally:
            self._lock.release()

    def session(self, ttl_seconds, label=None, deadline=None):
        return _Session(self, ttl_seconds, label, deadline)


def _safe_label(label):
    return isinstance(label, str) and label.startswith(TOKEN_LABEL + "-") and _safe_id(label)


class _Session:
    def __init__(self, runner, ttl, label, deadline):
        self._runner, self._ttl, self._deadline = runner, ttl, deadline
        # A per-run label plus a nonce: cleanup matches it exactly, so it can
        # never mistake another client's session (or another run's) for ours.
        stem = label if label and _safe_id(label) and len(label) <= 120 else "run"
        self._label = "{}-{}-{}".format(TOKEN_LABEL, stem, uuid.uuid4().hex[:12])
        self.session_id = None
        self._issued = False

    @property
    def label(self):
        return self._label

    def __enter__(self):
        origin = self._runner.origin()
        timeout = 30
        if self._deadline is not None:
            timeout = min(30, self._deadline - time.monotonic())
            if timeout <= 0:
                raise T3Timeout("The Agent Mode run timed out.")
        token, self.session_id = self._runner._issue(self._ttl, self._label, timeout, self._deadline)
        self._issued = True
        try:
            client = T3Client(origin, token, self._runner._urlopen, self._deadline)
            client.session_id = self.session_id
            return client.open()
        except BaseException:
            self._close()
            raise

    def _close(self):
        self._runner.release(self._label)

    def __exit__(self, *exc):
        if self._issued:
            self._close()
        return False


# -- parsing (pure, unit-tested) -------------------------------------------

def _sse_events(raw):
    """Data payloads of SSE events: multi-line `data:` fields joined with LF."""
    events, data = [], []
    for line in raw.replace("\r\n", "\n").replace("\r", "\n").split("\n"):
        if line == "":
            if data:
                events.append("\n".join(data))
            data = []
        elif line.startswith("data:"):
            value = line[5:]
            data.append(value[1:] if value.startswith(" ") else value)
    if data:
        events.append("\n".join(data))
    return events


def parse_rpc_response(raw, want_id):
    """Streamable HTTP answers with SSE events or plain JSON.

    Only the JSON-RPC response whose id is `want_id` counts; notifications and
    replies to other requests are ignored.
    """
    candidates = []
    text = raw.strip()
    if text.startswith("{"):
        candidates.append(text)
    else:
        candidates.extend(_sse_events(raw))
    for payload in candidates:
        if not payload.strip():
            continue
        try:
            msg = json.loads(payload)
        except ValueError:
            raise T3Error("T3 Code sent an unreadable reply.") from None
        if (isinstance(msg, dict) and type(msg.get("id")) is int and msg["id"] == want_id
                and ("result" in msg or "error" in msg)):
            return msg
    raise T3Error("T3 Code sent no reply to the request.")


def tool_result(tool, res):
    """The tool's structured result. Error text from T3 is never surfaced."""
    if not isinstance(res, dict):
        raise T3Error("T3 Code sent no reply to {}.".format(tool))
    if "error" in res:
        raise T3Error("T3 Code refused {}.".format(tool), ambiguous=False)
    result = res.get("result")
    if not isinstance(result, dict):
        raise T3Error("T3 Code sent no result for {}.".format(tool))
    if result.get("isError"):
        raise T3Error("T3 Code refused {}.".format(tool), ambiguous=False)
    data = result.get("structuredContent")
    if not isinstance(data, dict):
        data = None
        for block in result.get("content") or []:
            if isinstance(block, dict) and block.get("type") == "text":
                try:
                    data = json.loads(block.get("text") or "")
                    break
                except ValueError:
                    continue
    if not isinstance(data, dict):
        raise T3Error("T3 Code sent an unreadable result for {}.".format(tool))
    return data


def wait_state(res, thread_id, run_id):
    """A `t3_thread_wait` result, checked against the thread and run asked for."""
    status = res.get("status") if isinstance(res, dict) else None
    if not isinstance(status, str):
        raise T3Error("T3 Code returned no thread status.")
    if res.get("threadId", thread_id) != thread_id:
        raise T3Error("T3 Code answered for another thread.", ambiguous=False)
    got_run = res.get("runId")
    if got_run is not None and not _safe_id(got_run):
        raise T3Error("T3 Code returned an invalid run.", ambiguous=False)
    if run_id and got_run is not None and got_run != run_id:
        raise T3Error("T3 Code answered for another run.", ambiguous=False)
    output = res.get("output")
    if isinstance(output, str):
        # A string output is a third JSON layer: decode it here, inside the
        # transport, so the secret check sees the final object.
        try:
            output = json.loads(output)
        except ValueError:
            output = None
    if output is not None and not isinstance(output, dict):
        output = None
    return {
        "status": status,
        "run_id": got_run,
        "timed_out": res.get("timedOut") is True,
        "output": output,
        "has_output": output is not None,
    }


def question_text(res):
    questions = res.get("questions") if isinstance(res, dict) else None
    parts = []
    for q in questions or []:
        if isinstance(q, dict):
            text = q.get("question") or q.get("header")
            if isinstance(text, str) and text.strip():
                parts.append(" ".join(text.split()))
    return " ".join(parts)[:1000]


def link_environment(link):
    match = THREAD_LINK.match(link) if isinstance(link, str) else None
    return match.group(1) if match else None


def project_for_path(projects, path):
    """The project whose workspace root is `path`, else one tracking it."""
    if not path:
        return None
    want = os.path.realpath(path)
    tracked = None
    for p in projects:
        pid = p.get("id")
        if not _safe_id(pid) or p.get("deletedAt") or p.get("archivedAt"):
            continue
        root = p.get("workspaceRoot")
        if isinstance(root, str) and os.path.realpath(root) == want:
            return pid
        for f in p.get("trackedFolders") or []:
            fp = f.get("path") if isinstance(f, dict) else None
            if tracked is None and isinstance(fp, str) and os.path.realpath(fp) == want:
                tracked = pid
    return tracked
