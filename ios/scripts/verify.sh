#!/bin/bash
# Sequential, seeded simulator matrix. No real-mail mutations or sends.
# Runs in batches that queue separately. CXMAIL_UNSPLIT=1 runs each suite in one go.
# CXMAIL_QUICK="testName testName" runs the unit tests and those UI tests only, for a phone
# install. Run the full suites straight after. It refuses unverified sending, sign-in or storage code.
set -euo pipefail
cd "$(dirname "$0")/.."
# Use the mini's verified shared pair when the caller did not request specific
# devices. Explicit IDs are always respected. No device is created or erased.
if [ "$#" -eq 0 ] && command -v cx-sim-pool >/dev/null 2>&1; then
  POOL=$(cx-sim-pool duo wide)
  read -r COMPACT WIDE <<< "$POOL"
  set -- "$COMPACT" "$WIDE"
fi
COMPACT=${1:?Usage: bash scripts/verify.sh compact-simulator-udid wide-ipad-simulator-udid}
WIDE=${2:?Pass an iPad simulator for the exact open-Duo viewport}
/usr/bin/python3 scripts/simulator_policy.py simulator-policy.json "compact=$COMPACT" "wide=$WIDE"
SCRATCH=/Volumes/cxb/Offload/tmp
[ -d "$SCRATCH" ] || SCRATCH=${TMPDIR:-/private/tmp}
OUT=${CXMAIL_BUILD_DIR:-$SCRATCH/cxmail-ios-dd}
xcodegen generate
# Keep the preference lock local to the simulator matrix.
LOCK_DIR="$HOME/Library/Caches/com.cx.cxmail.simulator"
mkdir -p -m 700 "$LOCK_DIR"
QUICK=${CXMAIL_QUICK:-}
FULL_PASSES="$LOCK_DIR/full-passes"
if [ -n "$QUICK" ]; then /usr/bin/python3 -I scripts/simulator_batches.py covered "$FULL_PASSES"; fi
(
/usr/bin/python3 -I scripts/keyboard_lock.py
RUN=$(date +%Y%m%d-%H%M%S)-$$
mkdir -p "$OUT"
# iPad search can retain hardware-keyboard focus with no software keyboard.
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
for PROFILE in compact wide; do
  SIM=$COMPACT; [ "$PROFILE" != wide ] || SIM=$WIDE
  LOG="$OUT/$PROFILE-$RUN.log"
  RESULT="$OUT/$PROFILE-$RUN.xcresult"
  XCODE=(-project CXMail.xcodeproj -scheme CXMail -configuration Debug
    -destination "platform=iOS Simulator,id=$SIM" -derivedDataPath "$OUT"
    CODE_SIGNING_ALLOWED=YES CODE_SIGN_IDENTITY=-)
  if [ -n "$QUICK" ]; then
    # shellcheck disable=SC2086 # test names, split on spaces
    PLAN=$(/usr/bin/python3 -I scripts/simulator_batches.py quick "$PROFILE" $QUICK)
    [ -n "$PLAN" ] || continue
  fi
  if [ -z "$QUICK" ] && [ "${CXMAIL_UNSPLIT:-}" = 1 ]; then
    ACTION=test
    PLAN=$(/usr/bin/python3 -I scripts/simulator_batches.py plan --unsplit "$PROFILE")
  else
    # Each batch is its own xcodebuild, so it gives up its simulator slot and queues again.
    # Build per profile: a Debug build keeps only the chosen device's image assets.
    ACTION=test-without-building
    [ -n "$QUICK" ] || PLAN=$(/usr/bin/python3 -I scripts/simulator_batches.py plan "$PROFILE")
    CX_IOS_SIMULATOR_PROFILE="$PROFILE" xcodebuild "${XCODE[@]}" build-for-testing </dev/null > "$LOG" 2>&1 || {
      tail -80 "$LOG"; echo "$PROFILE build failed: $LOG"; exit 1;
    }
    PRODUCTS=$(built_products)
  fi
  echo "$PROFILE: $LOG"
  FAILED=""
  BUNDLES=()
  LEFT=$(printf '%s\n' "$PLAN" | wc -l)
  while IFS=$'\t' read -r -a BATCH; do
    NAME=${BATCH[0]}
    BUNDLE=$RESULT
    if [ "$ACTION" = test-without-building ]; then
      BUNDLE="$OUT/$PROFILE-$RUN-$NAME.xcresult"
      if [ "$(built_products)" != "$PRODUCTS" ]; then
        echo "  $NAME: not run, another build replaced the products in $OUT (set CXMAIL_BUILD_DIR to a folder of your own)"
        FAILED="$FAILED $NAME"
        break
      fi
    fi
    # Another project's run may have changed this while the batch was queued.
    defaults write com.apple.iphonesimulator ConnectHardwareKeyboard -bool false
    echo "== CXMail $PROFILE batch: $NAME ==" >> "$LOG"
    START=$(wc -c < "$LOG")
    STATUS=0
    LEFT=$((LEFT-1))
    CX_XCODEBUILD_BATCH_ID="$RUN" CX_XCODEBUILD_BATCH_NEXT="$((LEFT>0))" \
    CX_IOS_SIMULATOR_PROFILE="$PROFILE" xcodebuild "${XCODE[@]}" -resultBundlePath "$BUNDLE" \
      "${BATCH[@]:1}" "$ACTION" </dev/null >> "$LOG" 2>&1 || STATUS=$?
    [ ! -d "$BUNDLE" ] || BUNDLES+=("$BUNDLE")
    # A second build could replace the binaries during the queue wait, even
    # on the last batch where there is no further preflight.
    if [ "$ACTION" = test-without-building ] && [ "$(built_products)" != "$PRODUCTS" ]; then
      echo "  $NAME: another build replaced the products during this batch. Use an isolated CXMAIL_BUILD_DIR."
      FAILED="$FAILED $NAME"
      break
    fi
    RAN=yes
    /usr/bin/python3 -I scripts/simulator_batches.py check "$LOG" "$START" "$NAME" "${BATCH[@]:1}" || RAN=""
    if [ "$STATUS" -ne 0 ] || [ -z "$RAN" ]; then
      FAILED="$FAILED $NAME"
      tail -c "+$((START + 1))" "$LOG" | tail -80
      echo "  $NAME: xcodebuild exit $STATUS"
      # 65 with tests run means some failed: finish the suite, as one long run would.
      # Anything else (guard stop, interrupt, no tests) stops here.
      if [ "$STATUS" -ne 65 ] || [ -z "$RAN" ]; then break; fi
    fi
  done <<< "$PLAN"
  if [ "$ACTION" = test-without-building ] && [ "${#BUNDLES[@]}" -gt 0 ]; then
    if [ "${#BUNDLES[@]}" -eq 1 ]; then
      mv "${BUNDLES[0]}" "$RESULT"
    elif xcrun xcresulttool merge --output-path "$RESULT" "${BUNDLES[@]}" >> "$LOG" 2>&1; then
      rm -rf "${BUNDLES[@]}"
    else
      RESULT="$OUT/$PROFILE-$RUN-*.xcresult"
      echo "  warning: could not merge the results, kept $RESULT"
    fi
  fi
  if [ -n "$FAILED" ]; then echo "$PROFILE FAILED in:$FAILED ($LOG)"; exit 1; fi
  echo "$PROFILE passed: $RESULT"
done
) 9>>"$LOCK_DIR/keyboard.lock"
/usr/bin/python3 ../remote/test_server.py
PREFLIGHT="$HOME/.claude/skills/ios-design/scripts/preflight.sh"
[ ! -x "$PREFLIGHT" ] || "$PREFLIGHT" "$PWD" --scale 8,12,16 --strict
if [ -n "$QUICK" ]; then echo "Quick check passed. Install, then run the full suites: $0 $COMPACT $WIDE"
else /usr/bin/python3 -I scripts/simulator_batches.py passed "$FULL_PASSES"; fi
