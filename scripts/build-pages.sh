#!/bin/sh
# Builds what GitHub Pages serves into dashboard/dist-pages: the website and
# its docs, with the standalone dashboard at dashboard/.
#
#   scripts/build-pages.sh /hawk/     # the folder it's served under
set -eu
base="${1:-/}"
cd "$(dirname "$0")/../dashboard"

HAWK_BASE="$base" VITE_HAWK_DASHBOARD="${base}dashboard/" bun run build:website --outDir ../dist-pages
VITE_HAWK_DOCS="${base}docs" bun run build:standalone --base "${base}dashboard/" --outDir dist-pages/dashboard

# A static host only answers for files, so each address of the site is one.
cd dist-pages
for page in $(sed -n 's/.*{ slug: "\([a-z-]*\)", doc:.*/\1/p' ../src/pages/Docs.tsx | sort -u) .; do
  mkdir -p "docs/$page"
  cp index.html "docs/$page/index.html"
done
cp index.html 404.html
# What a link to it shows (dashboard/website/index.html).
cp ../website/share.jpg .
# Files that start with an underscore are served too.
touch .nojekyll
