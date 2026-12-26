#!/usr/bin/env bash
# Renders the website's film and puts it where the page looks for it:
#
#   website/render-film.sh wide        1600x900, two hours on a laptop
#   website/render-film.sh tall        720x1440, for phones held upright
#
# Needs Blender 5, ffmpeg with libaom, and chromium. It can be
# stopped, and goes on where it was; say FRESH=1 after changing the scene.
set -euo pipefail
cd "$(dirname "$0")"

cut=${1:?wide or tall}
work=${WORK:-${XDG_CACHE_HOME:-$HOME/.cache}/hawk-film}
out=../src/website/film/$cut
[[ $cut == wide || $cut == tall ]] || { echo "wide or tall" >&2; exit 1; }
[[ -z ${FRESH:-} ]] || rm -rf "${work:?}/$cut" "$work/screens"
mkdir -p "$work/screens" "$work/$cut" "$out"

photograph() {
  [[ -s $work/screens/$1.png ]] && return
  local profile
  profile=$(mktemp -d)
  chromium --headless=new --hide-scrollbars --user-data-dir="$profile" --window-size="$2" \
    --screenshot="$work/screens/$1.png" "file://$PWD/screens/desktop.html$3" > /dev/null 2>&1
  rm -rf "$profile"
}
photograph desktop 1920,1080 ""
photograph phone 2340,1080 "#phone"

nice -n 15 "${BLENDER:-blender}" -b --factory-startup -P film.py -- \
  --cut "$cut" --screens "$work/screens" --out "$work/$cut" \
  --samples "${SAMPLES:-32}" --threads "${THREADS:-$(($(nproc) * 3 / 4))}" | { grep --line-buffered "^frame" || true; }  # none if all are there

# What's bright glows, twice: a tight halo and a wide one. Then a breath of
# grain, without which the dark parts would come out in bands.
glow="format=gbrp16le,split=3[base][a][b];\
[a]curves=all='0/0 0.42/0 1/0.75',gblur=sigma=7[near];\
[b]curves=all='0/0 0.42/0 1/0.6',gblur=sigma=48:steps=2[far];\
[near][far]blend=all_mode=screen[halo];[base][halo]blend=all_mode=screen,\
noise=alls=2:allf=t,format=yuv420p10le"
export glow out
encode() {
  ffmpeg -v error -y -i "$1" -filter_complex "$glow" -frames:v 1 \
    -c:v libaom-av1 -still-picture 1 -crf "${CRF:-20}" -cpu-used 4 "$out/$(basename "$1" .png).avif"
}
export -f encode
printf '%s\0' "$work/$cut"/*.png | nice -n 15 xargs -0 -P 4 -I{} bash -c 'encode "$1"' _ {}
du -sh "$out"
