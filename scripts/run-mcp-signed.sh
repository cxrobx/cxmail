#!/bin/bash
# Launch the loose cxmail-mcp only if it carries the Developer ID signature.
#
# The com.cx.mcp.cxmail LaunchAgent runs src-tauri/target/release/cxmail-mcp.
# Every cargo build re-links that file, which leaves it ad-hoc signed with no
# TeamIdentifier (ship.md step 2b). An ad-hoc binary can't satisfy the
# Keychain items' teamid partition list or their designated-requirement ACL,
# so every Keychain-only read (calendar grants, ai:* settings) pops a
# "CXMail wants to use your confidential information" dialog, with the generic
# EXEC icon (gotcha #31). Clicking Allow saves nothing, so the dialog returns.
#
# So before exec this script checks the team. If the binary is unsigned it signs
# a copy and renames it into place, the same way as step 2b. If signing fails,
# it exits non-zero instead of running an unsigned binary. launchd retries after
# ThrottleInterval, and the reason is in ~/Library/Logs/mcp-cxmail.log.
#
# Per-session stdio launchers (the laptop) set CXMAIL_MCP_ON_SIGN_FAIL=run. A
# session that can't start its MCP just has no mail tools, with nothing to say
# why. So in that mode a failed signing logs a warning and starts the binary
# anyway: prompts beat a silent outage. Everything here writes to stderr only,
# so stdout stays clean for the stdio protocol.
#
# Usage (LaunchAgent ProgramArguments):
#   secret run -k CXMAIL_ANTHROPIC_API_KEY --no-redact -- \
#     <repo>/scripts/run-mcp-signed.sh --http 18704
# Usage (stdio launcher):
#   CXMAIL_MCP_BIN=<binary> CXMAIL_MCP_ON_SIGN_FAIL=run <repo>/scripts/run-mcp-signed.sh
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${CXMAIL_MCP_BIN:-$REPO/src-tauri/target/release/cxmail-mcp}"
TEAM="CCYV5HQZCM"
IDENTITY="Developer ID Application: Christopher Robinson ($TEAM)"

log() { echo "$(date '+%Y-%m-%d %H:%M:%S') run-mcp-signed: $*" >&2; }

team_of() { codesign -dv "$1" 2>&1 | sed -n 's/^TeamIdentifier=//p'; }

if [ ! -x "$BIN" ]; then
  log "REFUSING: $BIN is missing or not executable"
  exit 1
fi

if [ "$(team_of "$BIN")" != "$TEAM" ]; then
  log "$BIN is not signed by team $TEAM (fresh cargo build?); signing it"
  tmp="$BIN.signing.$$"
  trap 'rm -f "$tmp"' EXIT
  cp "$BIN" "$tmp"
  # Same flags as ship.md step 2b, minus --timestamp: that needs network, and
  # this may run at boot before the network is up. The identifier is pinned
  # because codesign derives it from the filename, and the temp name would give
  # "cxmail-mcp.signing". It must stay cxmail-mcp, the same as the bundled copy
  # (gotcha #58).
  codesign --force --identifier cxmail-mcp --sign "$IDENTITY" "$tmp" 2>&1 | sed 's/^/  codesign: /' >&2 || true
  if [ "$(team_of "$tmp")" != "$TEAM" ] && [ "${CXMAIL_MCP_ON_SIGN_FAIL:-}" = "run" ]; then
    rm -f "$tmp"; trap - EXIT
    log "WARNING: signing failed; starting the unsigned binary anyway"
    log "(CXMAIL_MCP_ON_SIGN_FAIL=run). Expect Keychain prompts until it is signed (ship.md step 2b)."
    exec "$BIN" "$@"
  fi
  if [ "$(team_of "$tmp")" != "$TEAM" ]; then
    log "REFUSING to start: signing failed, and an unsigned cxmail-mcp would"
    log "prompt for the Keychain on every calendar/AI read. Sign it by hand"
    log "(ship.md step 2b), then: launchctl kickstart -k gui/\$(id -u)/com.cx.mcp.cxmail"
    exit 1
  fi
  # Rename, don't sign in place: other sessions may be running this inode.
  mv -f "$tmp" "$BIN"
  trap - EXIT
  log "signed: TeamIdentifier=$TEAM"
fi

exec "$BIN" "$@"
