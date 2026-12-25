#!/usr/bin/env bash
# Runs the app's device tests on the one device or emulator that adb sees, and
# brings back what they saw: pictures, films, the log. Never on a phone in use:
# it presses keys and opens the app. The CI does it on an emulator.
set -uo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/device}"
adb="${ADB:-adb}"
id=io.generalpawz.lafamilia.dev
mkdir -p "$out"

if [ -z "${LAFAMILIA_DEVICE_TEST_ANYWHERE:-}" ] && ! "$adb" shell getprop ro.kernel.qemu | grep -q 1; then
  echo "this is no emulator; set LAFAMILIA_DEVICE_TEST_ANYWHERE=1 if you mean it" >&2
  exit 2
fi

"$adb" install -r -g android/app/build/outputs/apk/debug/app-debug.apk || exit 1
"$adb" install -r -g android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk || exit 1
"$adb" shell rm -rf /data/local/tmp/lafamilia-shots /data/local/tmp/film
"$adb" shell mkdir -p /data/local/tmp/film
"$adb" logcat -c || true

# A film of everything, in parts, since one may last three minutes at most.
( n=10; while "$adb" shell "screenrecord --size 540x1200 --bit-rate 3000000 --time-limit 170 /data/local/tmp/film/$n.mp4"; do n=$((n + 1)); done ) >/dev/null 2>&1 &
film=$!

"$adb" shell am instrument -w -r "$id.test/io.generalpawz.lafamilia.DemoRunner" | tee "$out/instrument.txt"

"$adb" shell pkill -INT screenrecord || true
sleep 3
kill "$film" 2>/dev/null || true
"$adb" pull /data/local/tmp/lafamilia-shots "$out/" || true
"$adb" pull /data/local/tmp/film "$out/" || true
"$adb" logcat -d > "$out/logcat.txt" || true
"$adb" shell dumpsys gfxinfo "$id" > "$out/gfxinfo.txt" || true

# `am instrument` succeeds whatever the tests say.
grep -q "^OK (" "$out/instrument.txt"
