#!/usr/bin/env bash
# Sets the PARTITION LIST on `cxmail` Keychain items. It does NOT stop prompts alone (gotcha #31):
# the ACL trusted list gates them, fixed inside the app by `keychain::repair_keychain_acls()`.
# Run only as a fallback if `bash scripts/audit-keychain-acls.sh` reports a MISSING partition.
# RUN IT YOURSELF (`bash scripts/fix-keychain-partitions.sh`): it needs your login password, never
# paste it into Claude.
# `-k` exposes it briefly to `ps`, accepted on a single-user Mac.
set -uo pipefail

TEAM_ID="CCYV5HQZCM"
SERVICE="cxmail"
PARTITIONS="teamid:${TEAM_ID},apple:"

echo "Collecting '${SERVICE}' Keychain items…"
# NOTE: macOS ships bash 3.2, which has no `mapfile` — read the list the
# portable way. `bash -n` will not catch a mapfile call here, it just runs empty.
ACCOUNTS=()
while IFS= read -r line; do
  [ -n "${line}" ] && ACCOUNTS+=("${line}")
done < <(
  security dump-keychain 2>/dev/null |
    awk -v svc="\"svce\"<blob>=\"${SERVICE}\"" '
      /"acct"<blob>=/ { acct = $0 }
      $0 ~ svc       { print acct }
    ' |
    sed 's/.*"acct"<blob>="\(.*\)"$/\1/' |
    sort -u
)

if [ "${#ACCOUNTS[@]}" -eq 0 ]; then
  echo "No items found for service '${SERVICE}'. Nothing to do."
  exit 0
fi

echo "Found ${#ACCOUNTS[@]} items. They will be granted: ${PARTITIONS}"
printf '  %s\n' "${ACCOUNTS[@]}"
echo

# Read once, never echoed, never leaves this shell.
read -rsp "login keychain password: " KEYCHAIN_PW
echo
if [ -z "${KEYCHAIN_PW}" ]; then
  echo "No password entered — aborting." >&2
  exit 1
fi

ok=0
fail=0
failed_items=()
for acct in "${ACCOUNTS[@]}"; do
  if security set-generic-password-partition-list \
      -S "${PARTITIONS}" -s "${SERVICE}" -a "${acct}" \
      -k "${KEYCHAIN_PW}" >/dev/null 2>&1; then
    ok=$((ok + 1))
  else
    fail=$((fail + 1))
    failed_items+=("${acct}")
  fi
done
unset KEYCHAIN_PW

echo "updated: ${ok}   failed: ${fail}"
if [ "${fail}" -gt 0 ]; then
  printf 'failed: %s\n' "${failed_items[@]}" >&2
  echo "A wrong password fails every item; anything else is usually a stale duplicate." >&2
  exit 1
fi

cat <<'EOF'

Partition lists updated. Quit and relaunch CXMail.

This does NOT by itself stop authorization prompts — the trusted-application
list is what gates them, and this script cannot touch it. Confirm with:

    bash scripts/audit-keychain-acls.sh

Every binary column must read clean. If one does not, the in-app repair has not
run: quit CXMail, delete the marker, and relaunch it.

    rm ~/Library/Application\ Support/com.cxmail.app/keychain-acl-repair-v1.done
EOF
