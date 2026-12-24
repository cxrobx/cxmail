#!/bin/bash
# Let macOS open https draft and campaign links in CXMail without a browser.
#
#   scripts/sign-mac-links.sh <CXMail.app> <link host> <Developer ID provisioning profile>
#
# Run on a finished, signed build, before installing it. Universal links need an
# Associated Domains entitlement, which macOS only honours with a matching
# profile inside the app: a mismatch stops the app from launching at all. Both
# belong to one team and host, so they stay out of tauri.conf.json, where they
# would break every other build of this repository.
#
# Only the app itself is signed again. The bundled command-line programs keep
# their own signatures: a restricted entitlement on them would get them killed.
set -euo pipefail

app=${1:?app bundle} host=${2:?link host} profile=${3:?provisioning profile}
here=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d); trap 'rm -r "$work"' EXIT
fail() { echo "STOP: $*" >&2; exit 1; }

[[ $host =~ ^[a-z0-9.-]+\.[a-z]{2,}$ ]] || fail "not a host name: $host"
requirement() { codesign -d -r- "$1" 2>/dev/null | sed -n 's/^designated => //p'; }
before=$(requirement "$app"); [ -n "$before" ] || fail "the app isn't signed yet"
bundle=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")
identity=$(codesign -dvv "$app" 2>&1 | sed -n 's/^Authority=\(Developer ID Application: .*\)/\1/p')
[ -n "$identity" ] || fail "the app isn't signed with a Developer ID"

security cms -D -i "$profile" >"$work/profile.plist" 2>/dev/null || fail "unreadable profile"
app_id=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.application-identifier' "$work/profile.plist")
team=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.developer.team-identifier' "$work/profile.plist")
[ "$app_id" = "$team.$bundle" ] || fail "the profile is for $app_id, not $team.$bundle"
/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.developer.associated-domains' "$work/profile.plist" >/dev/null 2>&1 \
  || fail "the profile doesn't allow Associated Domains"

# macOS refuses to launch an app whose profile has expired or was made for another
# certificate, and codesign says nothing about either.
codesign -d --extract-certificates="$work/cert" "$app" 2>/dev/null
/usr/bin/python3 - "$work/profile.plist" "$work/cert0" "$host" <<'PY' || fail "the profile doesn't fit this app"
import datetime, plistlib, sys
profile = plistlib.load(open(sys.argv[1], "rb"))
signer = open(sys.argv[2], "rb").read()
problems = []
if signer not in profile["DeveloperCertificates"]:
    problems.append("it was made for another signing certificate")
if profile["ExpirationDate"] < datetime.datetime.now():
    problems.append("it has expired")
if not profile.get("ProvisionsAllDevices"):
    problems.append("it isn't a Developer ID profile")
domains = profile["Entitlements"]["com.apple.developer.associated-domains"]
if domains != "*" and f"applinks:{sys.argv[3]}" not in domains:
    problems.append("it doesn't cover this host")
sys.exit("; ".join(problems) or 0)
PY

plist="$work/entitlements.plist"
cp "$here/src-tauri/Entitlements.plist" "$plist"
/usr/libexec/PlistBuddy \
  -c "Add :com.apple.application-identifier string $app_id" \
  -c "Add :com.apple.developer.team-identifier string $team" \
  -c "Add :com.apple.developer.associated-domains array" \
  -c "Add :com.apple.developer.associated-domains:0 string applinks:$host" "$plist"

cp "$profile" "$app/Contents/embedded.provisionprofile"
codesign --force --options runtime --timestamp --entitlements "$plist" --sign "$identity" "$app"
codesign --verify --deep --strict "$app"
codesign -d --entitlements - --xml "$app" 2>/dev/null | grep -q "applinks:$host" || fail "the entitlement is missing"
cmp -s "$profile" "$app/Contents/embedded.provisionprofile" || fail "the profile wasn't embedded"
# The Keychain trusts CXMail by this requirement. A changed one means a password
# prompt for every account.
[ "$(requirement "$app")" = "$before" ] || fail "the signing requirement changed"
for tool in "$app"/Contents/MacOS/*; do
  [ "$(basename "$tool")" = "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")" ] && continue
  ! codesign -d --entitlements - --xml "$tool" 2>/dev/null | grep -q associated-domains || fail "$tool gained the entitlement"
done
echo "CXMail opens https://$host links itself"
