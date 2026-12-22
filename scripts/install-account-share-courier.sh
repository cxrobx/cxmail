#!/bin/bash
# Install on the mini only. The laptop runs the identical code over SSH stdin.
set -euo pipefail
umask 077
label=com.cx.cxmail-account-share
domain="gui/$(id -u)"
dir="$HOME/Library/Application Support/com.cxmail.app/AccountShareCourier"
plist="$HOME/Library/LaunchAgents/$label.plist"
script="$dir/account_share_courier.py"
source_file="$(dirname "$0")/account_share_courier.py"
test -f "$(dirname "$dir")/cxmail.db"
mkdir -p "$dir" "$HOME/Library/LaunchAgents"
chmod 700 "$dir"
install -m 600 "$source_file" "$script.new"
/usr/bin/python3 -I - "$label" "$script" "$plist.new" <<'PY'
import plistlib
import sys

label, script, dest = sys.argv[1:]
with open(script + ".new", "rb") as source:
    compile(source.read(), script, "exec")
with open(dest, "wb") as output:
    plistlib.dump(dict(Label=label, ProgramArguments=["/usr/bin/python3", "-I", script],
                       ProcessType="Background", LowPriorityIO=True, RunAtLoad=True,
                       StartInterval=60), output)
PY
plutil -lint "$plist.new"
if launchctl print "$domain/$label" >/dev/null 2>&1; then
    launchctl bootout "$domain/$label"
fi
mv "$script.new" "$script"
mv "$plist.new" "$plist"
launchctl bootstrap "$domain" "$plist"
