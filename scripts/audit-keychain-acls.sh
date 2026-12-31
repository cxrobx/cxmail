#!/usr/bin/env bash
# Audit which CXMail binaries read each `cxmail` Keychain item without a prompt (gotcha #31):
# needs team
# CCYV5HQZCM signature, partition list (teamid:CCYV5HQZCM) and ACL TRUSTED-APPLICATION LIST. The
# last gates prompts.
# `security dump-keychain -a` can SILENTLY TRUNCATE: **check the item count before trusting the
# report.** Read-only.
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo "Dumping Keychain ACLs — answer any dialogs that appear (Allow is enough)…" >&2
security dump-keychain -a 2>/dev/null | python3 "${HERE}/audit_keychain_acls.py"
