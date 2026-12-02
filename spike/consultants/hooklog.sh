#!/bin/sh
# A hook that logs instead of telling Nodus: appends "<ms> <event> <payload>"
# to $SPIKE_LOG, prints nothing and exits 0, as Nodus's hooks do (HOST-182).
ms=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000')
payload=$(cat | tr '\n' ' ')
printf '%s %s %s\n' "$ms" "$1" "$payload" >> "${SPIKE_LOG:-/dev/null}"
exit 0
