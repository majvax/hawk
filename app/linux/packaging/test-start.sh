#!/bin/sh
# Starts an AppImage and waits for its window. Needs a display (xvfb-run) and
# xdotool.
set -eu
"$1" &
app=$!
trap 'kill $app 2>/dev/null || true' EXIT
xdotool search --sync --onlyvisible --name '^Hawk$' > /dev/null &
found=$!
for _ in $(seq 60); do
  if ! kill -0 $found 2>/dev/null; then wait $found; echo "It shows its window"; exit 0; fi
  sleep 0.5
done
echo "No window after 30 seconds" >&2
exit 1
