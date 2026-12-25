#!/usr/bin/env bash
# Runs the app's device tests on the one device or emulator that adb sees, and
# brings back what they saw: pictures, films, the log. Never on a phone in use:
# it presses keys and opens the app. The CI does it on an emulator.
#
# With LAFAMILIA_FAMILY_SERVER (the address under which the emulator reaches a
# running scripts/family-stack.sh, http://10.0.2.2:8787) it also runs the
# family on two phones: the app with its real core against that server, from
# a clean start, and afterwards looks into the server's files.
set -uo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/device}"
adb="${ADB:-adb}"
id=io.generalpawz.lafamilia.dev
in=io.generalpawz.lafamilia
# Every class with the demo family; the real app has a run of its own below.
tests="$in.DeviceTest,$in.PlanTest,$in.SensorTest,$in.WidgetTest"
mkdir -p "$out"

if [ -z "${LAFAMILIA_DEVICE_TEST_ANYWHERE:-}" ] && ! "$adb" shell getprop ro.kernel.qemu | grep -q 1; then
  echo "this is no emulator; set LAFAMILIA_DEVICE_TEST_ANYWHERE=1 if you mean it" >&2
  exit 2
fi

"$adb" install -r -g android/app/build/outputs/apk/debug/app-debug.apk || exit 1
"$adb" install -r -g android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk || exit 1
# `-g` said yes to everything, health data included; the tests ask for that
# through Android's own question (a yes that Health Connect did not hear of
# keeps an app out of its sums), and taking it back from inside would end them.
for kind in EXERCISE STEPS WEIGHT SLEEP; do
  for way in READ WRITE; do "$adb" shell pm revoke "$id" "android.permission.health.${way}_$kind" || true; done
done
"$adb" shell rm -rf /data/local/tmp/lafamilia-shots /data/local/tmp/film /data/local/tmp/lafamilia-real-app
"$adb" shell mkdir -p /data/local/tmp/film
"$adb" logcat -c || true

# A device that has just started is busy with itself for a while. The runner
# makes the demo family while the app starts, and Android ends an app that
# takes too long over that: so wait until less waits than there are processors.
for _ in $(seq 1 36); do
  load="$("$adb" shell cat /proc/loadavg | cut -d. -f1)"
  [ "${load:-9}" -lt 3 ] && break
  sleep 5
done
echo "the load of the device is ${load:-unknown}"

# A film of everything, in parts, since one may last three minutes at most.
( n=10; while "$adb" shell "screenrecord --size 540x1200 --bit-rate 3000000 --time-limit 170 /data/local/tmp/film/$n.mp4"; do n=$((n + 1)); done ) >/dev/null 2>&1 &
film=$!

"$adb" shell am instrument -w -r -e class "${LAFAMILIA_DEVICE_TESTS:-$tests}" "$id.test/io.generalpawz.lafamilia.DemoRunner" | tee "$out/instrument.txt"

family=0
if [ -n "${LAFAMILIA_FAMILY_SERVER:-}" ]; then
  # The browser of the sign-in goes without its first-run pages, and the app
  # starts with nothing: no sign-in, no database, no key.
  "$adb" shell "echo '_ --no-first-run --disable-fre --no-default-browser-check' > /data/local/tmp/chrome-command-line; chmod 755 /data/local/tmp/chrome-command-line"
  "$adb" shell am set-debug-app --persistent com.android.chrome
  "$adb" shell pm grant com.android.chrome android.permission.POST_NOTIFICATIONS || true
  "$adb" shell am force-stop com.android.chrome
  "$adb" shell pm clear "$id"
  # Says to the runner: the app as it is, not the one with the demo family.
  "$adb" shell touch /data/local/tmp/lafamilia-real-app
  "$adb" shell am instrument -w -r -e class io.generalpawz.lafamilia.FamilyTest -e server "$LAFAMILIA_FAMILY_SERVER" \
    "$id.test/io.generalpawz.lafamilia.DemoRunner" | tee "$out/family-instrument.txt"
  "$adb" shell rm -f /data/local/tmp/lafamilia-real-app
  grep -q "^OK (" "$out/family-instrument.txt" && family=1
  # The words the test says it wrote, as it logs them.
  "$adb" logcat -d -s LaFamiliaWords:I > "$out/words-log.txt" || true
fi

"$adb" shell pkill -INT screenrecord || true
sleep 3
kill "$film" 2>/dev/null || true
"$adb" pull /data/local/tmp/lafamilia-shots "$out/" || true
"$adb" pull /data/local/tmp/film "$out/" || true
"$adb" logcat -d > "$out/logcat.txt" || true
"$adb" shell dumpsys gfxinfo "$id" > "$out/gfxinfo.txt" || true

# What the family test says it wrote down, and the server's files.
words=0
if [ -n "${LAFAMILIA_FAMILY_SERVER:-}" ]; then
  sed -n 's/.*LaFamiliaWords[^:]*: //p' "$out/words-log.txt" | grep -E "^(clear|hidden) " > "$out/words.txt" || true
  # Both kinds, or the search would prove nothing.
  if grep -q "^clear " "$out/words.txt" && grep -q "^hidden " "$out/words.txt" && scripts/family-stack.sh look "$out/words.txt" | tee "$out/server-files.txt"; then words=1; fi
fi

# `am instrument` succeeds whatever the tests say.
grep -q "^OK (" "$out/instrument.txt" || exit 1
if [ -n "${LAFAMILIA_FAMILY_SERVER:-}" ]; then [ "$family" = 1 ] && [ "$words" = 1 ]; fi
