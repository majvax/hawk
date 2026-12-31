#!/bin/sh
# Packages the built app (flutter build linux --release) twice: as an AppImage,
# one file that runs on most distributions and updates itself
# (app/rust/src/update.rs), and as a .tar.gz for packages such as Arch's.
#
#   sh app/linux/packaging/package.sh <version> <folder for both>
#
# Needs mksquashfs (squashfs-tools), readelf (binutils) and curl.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
app=$(cd "$here/../.." && pwd)
version=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
bundle=$app/build/linux/x64/release/bundle
name=hawk-app-$version-linux-x64

# What starts an AppImage. It's kept to one release, whatever is newest.
runtime=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
id=io.github.majvax.hawk

# Nothing in it may look for libraries where it was built: whoever has that
# folder on another computer would choose what the app loads.
for file in "$bundle/hawk" "$bundle"/lib/*.so; do
  if readelf -d "$file" | grep -E 'R(UN)?PATH' | grep -vE '\[\$ORIGIN(/lib)?\]'; then
    echo "$file looks for libraries elsewhere" >&2
    exit 1
  fi
done

# As it's laid out below /usr.
root=$work/root/usr
mkdir -p "$root/lib/hawk-app" "$root/bin" "$root/share/applications" "$root/share/icons/hicolor/128x128/apps" \
  "$root/share/icons/hicolor/256x256/apps" "$root/share/icons/hicolor/scalable/apps" "$root/share/licenses/hawk-app"
cp -r "$bundle/." "$root/lib/hawk-app/"
ln -s ../lib/hawk-app/hawk "$root/bin/hawk-app"
cp "$here/$id.desktop" "$root/share/applications/"
cp "$app/../assets/icons/128x128.png" "$root/share/icons/hicolor/128x128/apps/$id.png"
cp "$app/../assets/icons/128x128@2x.png" "$root/share/icons/hicolor/256x256/apps/$id.png"
cp "$app/../assets/icon.svg" "$root/share/icons/hicolor/scalable/apps/$id.svg"
cp "$app/../LICENSE" "$root/share/licenses/hawk-app/LICENSE"
tar -C "$work/root" --owner=0 --group=0 -czf "$out/$name.tar.gz" usr

# The same, with what an AppImage has at its top.
ln -s usr/lib/hawk-app/hawk "$work/root/AppRun"
cp "$here/$id.desktop" "$work/root/"
cp "$root/share/icons/hicolor/256x256/apps/$id.png" "$work/root/"
ln -s "$id.png" "$work/root/.DirIcon"
curl -fsSL -o "$work/runtime" "$runtime"
echo "$sum  $work/runtime" | sha256sum -c - > /dev/null
mksquashfs "$work/root" "$work/files" -root-owned -noappend -no-progress -comp zstd > /dev/null
cat "$work/runtime" "$work/files" > "$out/$name.AppImage"
chmod +x "$out/$name.AppImage"
ls -l "$out/$name.AppImage" "$out/$name.tar.gz"
