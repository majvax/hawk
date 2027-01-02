#!/bin/sh
# Builds what's checked out into a folder that hawk-setup installs like a release,
# signed with a key made for this run only. For trying an install before a release:
# see docs/011-testing-an-install.md.
#
#   sh scripts/release/test-release.sh [folder]     target/test-release unless told
#
# It needs a server about as recent as this computer, for its C library. With
# musl-tools installed, TARGET=x86_64-unknown-linux-musl runs on any, as releases do.
set -eu
cd "$(dirname "$0")/../.."
out=${1:-target/test-release}
version=$(cat VERSION)
case $(uname -m) in
  x86_64) arch=x64 ;;
  aarch64) arch=arm64 ;;
  *) echo "releases are for x86_64 and aarch64, not $(uname -m)" >&2; exit 1 ;;
esac

# Only ever empties a folder that this script made.
if [ -e "$out" ] && [ ! -e "$out/try" ]; then
  echo "$out is there and isn't a test release: give another folder" >&2
  exit 1
fi
rm -rf "$out"
mkdir -p "$out"
out=$(cd "$out" && pwd)

(cd dashboard && bun install --frozen-lockfile)
# All at once. Waiting for each by itself is what notices one that failed.
(cd dashboard && bun run build) & dashboard=$!
(cd dashboard && bun run build:website) & website=$!
cargo build --locked --release ${TARGET:+--target "$TARGET"} -p hawk-relay -p hawk-setup -p hawk-agent -p hawk-cli
wait "$dashboard"
wait "$website"
built=target/${TARGET:+$TARGET/}release

package=$(mktemp -d)
trap 'rm -rf "$package"' EXIT
cp "$built/hawk-relay" "$built/hawk-setup" "$package/"
cp -r dashboard/dist "$package/dashboard"
cp -r dashboard/dist-website "$package/website"
archive=hawk-relay-$version-linux-$arch.tar.gz
tar -C "$package" -czf "$out/$archive" hawk-relay hawk-setup dashboard website
cp "$built/hawk-setup" "$out/"
for program in hawk-agent hawk-setup; do cp "$built/$program" "$out/$program-$version-linux-$arch"; done
cp "$built/hawk" "$out/hawk-$version-linux-$arch"

python3 scripts/release/make-manifest.py --version "$version" --repo example/hawk \
  --only "relay-linux-$arch" --only "hawk-linux-$arch" --only "agent-linux-$arch" --only "setup-linux-$arch" "$out"
cargo run --quiet --locked -p hawk-update --example sign-test-release -- "$out/hawk-beta.json" > "$out/key"
git describe --always --dirty > "$out/commit"

cat > "$out/try" <<'T'
#!/bin/sh
# Installs this test release's relay, with hawk-setup's own questions or options;
# or its agent, when that's the first word.
here=$(cd "$(dirname "$0")" && pwd)
part=relay
case ${1:-} in relay|agent) part=$1; shift ;; esac
exec "$here/hawk-setup" install "$part" --from "$here" --channel beta --public-key "$(cat "$here/key")" "$@"
T
chmod +x "$out/try"
echo "$(cat "$out/commit") is ready in $out"
