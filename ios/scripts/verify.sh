#!/bin/bash
# Seeded tests on one iPhone Duo simulator, closed and open. No real-mail mutations or sends.
# Runs in batches that queue separately. CXMAIL_UNSPLIT=1 runs the suite in one go.
# CXMAIL_QUICK="testName testName" selects unit or UI methods for routine checks.
# Use CXMAIL_FULL_REASON for a release, required gate or explicitly requested full run.
set -euo pipefail
cd "$(dirname "$0")/.."
# Use the mini's verified shared Duo when the caller did not name one. An explicit ID is
# always respected. No device is created or erased.
if [ "$#" -eq 0 ] && command -v cx-sim-pool >/dev/null 2>&1; then
  POOL=$(cx-sim-pool duo)
  set -- "$POOL"
fi
DUO=${1:?Usage: bash scripts/verify.sh iphone-duo-simulator-udid}
export CX_IOS_SIMULATOR_PROFILE=compact
/usr/bin/python3 scripts/simulator_policy.py simulator-policy.json "compact=$DUO"
if [[ -z ${CXMAIL_QUICK:-} && ! ${CXMAIL_FULL_REASON:-} =~ [^[:space:]] ]]; then
  echo "Set CXMAIL_QUICK to the affected methods, or CXMAIL_FULL_REASON for an intentional full run." >&2
  exit 64
fi
SCRATCH=/Volumes/cxb/Offload/tmp
[ -d "$SCRATCH" ] || SCRATCH=${TMPDIR:-/private/tmp}
OUT=${CXMAIL_BUILD_DIR:-$SCRATCH/cxmail-ios-dd}
xcodegen generate
# Keep the preference lock local to these tests.
LOCK_DIR="$HOME/Library/Caches/com.cx.cxmail.simulator"
mkdir -p -m 700 "$LOCK_DIR"
QUICK=${CXMAIL_QUICK:-}
FULL_PASSES="$LOCK_DIR/full-passes"
LAST_FAILURES="$LOCK_DIR/last-failures"
if [ -n "$QUICK" ]; then
  read -r -a WANTED <<< "$QUICK"
  PLAN=$(/usr/bin/python3 -I scripts/simulator_batches.py quick --passes "$FULL_PASSES" "${WANTED[@]}")
fi
(
/usr/bin/python3 -I scripts/keyboard_lock.py
RUN=$(date +%Y%m%d-%H%M%S)-$$
mkdir -p "$OUT"
# The Simulator app can attach the Mac's keyboard, which hides the on-screen one.
# Exercise the actual on-screen keyboard, then restore the user's preference.
CXMAIL_PREVIOUS_HARDWARE_KEYBOARD=$(defaults read com.apple.iphonesimulator ConnectHardwareKeyboard 2>/dev/null || true)
restore_keyboard_preference() {
  if [ -n "$CXMAIL_PREVIOUS_HARDWARE_KEYBOARD" ]; then
    case "$CXMAIL_PREVIOUS_HARDWARE_KEYBOARD" in
      1|true|YES) defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool true ;;
      0|false|NO) defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool false ;;
    esac
  else
    defaults delete com.apple.iphonesimulator ConnectHardwareKeyboard >/dev/null 2>&1 || true
  fi
}
trap restore_keyboard_preference EXIT
defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool false
# The app and test binaries, so a build by someone else between batches is noticed.
built_products() {
  find "$OUT/Build/Products" -type f -path '*.app/*' -perm +111 -exec shasum {} + | sort | shasum
}
LOG="$OUT/duo-$RUN.log"
RESULT="$OUT/duo-$RUN.xcresult"
XCODE=(-project CXMail.xcodeproj -scheme CXMail -configuration Debug
  -destination "platform=iOS Simulator,id=$DUO" -derivedDataPath "$OUT"
  CODE_SIGNING_ALLOWED=YES CODE_SIGN_IDENTITY=-)
if [ -z "$QUICK" ] && [ "${CXMAIL_UNSPLIT:-}" = 1 ]; then
  ACTION=test
  PLAN=$(/usr/bin/python3 -I scripts/simulator_batches.py plan --unsplit)
else
  # Each batch is its own xcodebuild, so it gives up its simulator slot and queues again.
  ACTION=test-without-building
  [ -n "$QUICK" ] || PLAN=$(/usr/bin/python3 -I scripts/simulator_batches.py plan --prioritize-failures "$LAST_FAILURES")
  xcodebuild "${XCODE[@]}" build-for-testing </dev/null > "$LOG" 2>&1 || {
    tail -80 "$LOG"; echo "Build failed: $LOG"; exit 1;
  }
  PRODUCTS=$(built_products)
fi
echo "Log: $LOG"
FAILED=""
FAILED_TESTS=""
STOPPED=""   # set when some batches never ran
BUNDLES=()
LEFT=$(printf '%s\n' "$PLAN" | wc -l)
while IFS=$'\t' read -r -a BATCH; do
  NAME=${BATCH[0]}
  BUNDLE=$RESULT
  if [ "$ACTION" = test-without-building ]; then
    BUNDLE="$OUT/duo-$RUN-$NAME.xcresult"
    if [ "$(built_products)" != "$PRODUCTS" ]; then
      echo "  $NAME: not run, another build replaced the products in $OUT (set CXMAIL_BUILD_DIR to a folder of your own)"
      FAILED="$FAILED $NAME"
      STOPPED=yes; break
    fi
  fi
  # Another project's run may have changed this while the batch was queued.
  defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool false
  echo "== CXMail batch: $NAME ==" >> "$LOG"
  START=$(wc -c < "$LOG")
  STATUS=0
  LEFT=$((LEFT-1))
  CX_XCODEBUILD_BATCH_ID="$RUN" CX_XCODEBUILD_BATCH_NEXT="$((LEFT>0))" \
  xcodebuild "${XCODE[@]}" -resultBundlePath "$BUNDLE" \
    "${BATCH[@]:1}" "$ACTION" </dev/null >> "$LOG" 2>&1 || STATUS=$?
  [ ! -d "$BUNDLE" ] || BUNDLES+=("$BUNDLE")
  # A second build could replace the binaries during the queue wait, even
  # on the last batch where there is no further preflight.
  if [ "$ACTION" = test-without-building ] && [ "$(built_products)" != "$PRODUCTS" ]; then
    echo "  $NAME: another build replaced the products during this batch. Use an isolated CXMAIL_BUILD_DIR."
    FAILED="$FAILED $NAME"
    STOPPED=yes; break
  fi
  RAN=yes
  /usr/bin/python3 -I scripts/simulator_batches.py check "$LOG" "$START" "$NAME" "${BATCH[@]:1}" || RAN=""
  if [ "$STATUS" -ne 0 ] || [ -z "$RAN" ]; then
    FAILED="$FAILED $NAME"
    NEW_FAILS=$(/usr/bin/python3 -I scripts/simulator_batches.py failures "$LOG" "$START" || true)
    [ -z "$NEW_FAILS" ] || FAILED_TESTS="${FAILED_TESTS}${NEW_FAILS}"$'\n'
    tail -c "+$((START + 1))" "$LOG" | tail -80
    echo "  $NAME: xcodebuild exit $STATUS"
    case "$NAME" in
      retry-failed*)
        if [ "$STATUS" -eq 65 ] && [ "${CXMAIL_RUN_ALL:-}" != 1 ]; then
          echo "  $NAME: previously failing tests still fail; stopping early (set CXMAIL_RUN_ALL=1 to run the full suite)"
          STOPPED=yes; break
        fi ;;
    esac
    # 65 with tests run means some failed: finish the suite, as one long run would.
    # Anything else (guard stop, interrupt, no tests) stops here.
    if [ "$STATUS" -ne 65 ] || [ -z "$RAN" ]; then STOPPED=yes; break; fi
  fi
done <<< "$PLAN"
if [ -z "$QUICK" ]; then
  if [ -z "$FAILED" ]; then
    rm -f "$LAST_FAILURES"
  elif [ -n "$FAILED_TESTS" ]; then
    # After a stop the earlier failures stay listed too: some may not have had their turn.
    { [ -z "$STOPPED" ] || cat "$LAST_FAILURES" 2>/dev/null || true; printf '%s' "$FAILED_TESTS"; } |
      awk 'NF && !seen[$0]++' > "$LAST_FAILURES.tmp.$$" && mv -f "$LAST_FAILURES.tmp.$$" "$LAST_FAILURES"
  fi
fi
if [ "$ACTION" = test-without-building ] && [ "${#BUNDLES[@]}" -gt 0 ]; then
  if [ "${#BUNDLES[@]}" -eq 1 ]; then
    mv "${BUNDLES[0]}" "$RESULT"
  elif xcrun xcresulttool merge --output-path "$RESULT" "${BUNDLES[@]}" >> "$LOG" 2>&1; then
    rm -rf "${BUNDLES[@]}"
  else
    RESULT="$OUT/duo-$RUN-*.xcresult"
    echo "  warning: could not merge the results, kept $RESULT"
  fi
fi
if [ -n "$FAILED" ]; then echo "FAILED in:$FAILED ($LOG)"; exit 1; fi
echo "Passed: $RESULT"
) 9>>"$LOCK_DIR/keyboard.lock"
if [ -n "$QUICK" ]; then
  /usr/bin/python3 ../remote/test_server.py Api.test_no_login_is_refused Api.test_wrong_login_is_refused Api.test_post_needs_csrf_header_and_json
else
  /usr/bin/python3 ../remote/test_server.py
fi
PREFLIGHT="$HOME/.claude/skills/ios-design/scripts/preflight.sh"
[ ! -x "$PREFLIGHT" ] || "$PREFLIGHT" "$PWD" --scale 8,12,16 --strict
if [ -z "$QUICK" ]; then /usr/bin/python3 -I scripts/simulator_batches.py passed "$FULL_PASSES"; fi
