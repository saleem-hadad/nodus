#!/bin/bash
# Starts or stops the fake machine (27 MOB-197) the app's UI tests talk to.
# The Nodus scheme's test action starts it before the tests and stops it
# after. It listens on a free port of 127.0.0.1, which the simulator shares,
# answers from apps/ios/Fixtures with token `dev`, and writes its address to
# target/nodus-mobile/fake-machine/url, where the tests read it. The calls
# it gets go to calls.jsonl beside it. Its times are live: a need from 12
# minutes before the fixtures' now has waited 12 minutes, as the screenshots
# should read. Its spares, in a state of their own, are the same.
#
#   apps/ios/scripts/fake-machine.sh start|stop|link
#
# `link` prints a pairing link with a fresh code (MOB-011), naming the fake
# machine as the Mac its hello says it is:
#
#   xcrun simctl openurl booted "$(apps/ios/scripts/fake-machine.sh link)"
#
# A test run on several simulators starts and stops it once for each, at
# their own times, so they share one: `start` counts a user in, `stop`
# counts one out, and the last one out stops it. build-rust.sh builds it.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../../.." && pwd)
dir="$repo/target/nodus-mobile/fake-machine"
binary="$repo/target/debug/examples/fake-machine"

# One start or stop at a time. A lock left by one that was killed goes
# after 10 seconds.
lock() {
  mkdir -p "$dir"
  for _ in $(seq 200); do
    if mkdir "$dir/lock" 2>/dev/null; then
      trap 'rmdir "$dir/lock" 2>/dev/null || true' EXIT
      return
    fi
    sleep 0.05
  done
  rmdir "$dir/lock" 2>/dev/null || true
  lock
}

# Whether its pid is still the fake machine: pids get reused.
alive() {
  [ -f "$dir/pid" ] && [[ "$(ps -p "$(cat "$dir/pid")" -o command= 2>/dev/null || true)" == *fake-machine* ]]
}

# Whether it's up and said where it listens.
running() {
  alive && [ -f "$dir/url" ]
}

kill_it() {
  if alive; then
    kill "$(cat "$dir/pid")" 2>/dev/null || true
  fi
  rm -f "$dir/pid" "$dir/url" "$dir/users"
}

case "${1:-}" in
  start)
    lock
    if running; then
      echo $(($(cat "$dir/users" 2>/dev/null || echo 0) + 1)) >"$dir/users"
      echo "Fake machine on $(cat "$dir/url"), for $(cat "$dir/users") test runs"
      exit 0
    fi
    kill_it
    if [ ! -x "$binary" ]; then
      echo "No fake machine at $binary: run apps/ios/scripts/build-rust.sh first." >&2
      exit 1
    fi
    rm -f "$dir/calls.jsonl"
    # In a session of its own, so it outlives the shell that starts it.
    /usr/bin/perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV or die "$!"' -- \
      "$binary" --fixtures "$repo/apps/ios/Fixtures" --bind 127.0.0.1:0 --record "$dir/calls.jsonl" --live-times \
      </dev/null >"$dir/out" 2>&1 &
    echo $! >"$dir/pid"
    # "Fake machine listening on http://127.0.0.1:<port> with token dev, …"
    for _ in $(seq 100); do
      url=$(grep -o 'http://[^ ]*' "$dir/out" 2>/dev/null | head -1 || true)
      if [ -n "$url" ]; then
        echo "$url" >"$dir/url"
        echo 1 >"$dir/users"
        echo "Fake machine on $url"
        exit 0
      fi
      sleep 0.1
    done
    echo "The fake machine didn't start:" >&2
    cat "$dir/out" >&2
    kill_it
    exit 1
    ;;
  stop)
    lock
    users=$(($(cat "$dir/users" 2>/dev/null || echo 1) - 1))
    if [ "$users" -gt 0 ] && running; then
      echo "$users" >"$dir/users"
    else
      kill_it
    fi
    ;;
  link)
    if ! running; then
      echo "No fake machine running: $0 start" >&2
      exit 1
    fi
    curl -fsS "$(cat "$dir/url")/fake/pair-link"
    echo
    ;;
  *)
    echo "usage: $0 start|stop|link" >&2
    exit 2
    ;;
esac
