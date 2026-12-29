#!/bin/bash
# Builds the website into public/: the start page at the top, the documentation (mdBook) under docs/.
# Usage: website/build.sh   (needs mdbook in the PATH and Python 3)
# SITE_URL is the public address, for the tags that need a full one. The workflow takes it from the Pages settings, so a
# new domain needs no change here.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
site="$root/website"
public="$root/public"
site_url="${SITE_URL:-https://freakydude.github.io/sailhand}"

rm -rf "$public"
mkdir -p "$public/assets/icons"
cp -r "$site/home/." "$public/"
cp "$root/assets/logo/sailhand.svg" "$public/assets/"
# Only the icons the start page names.
grep -oE 'assets/icons/[a-z-]+\.svg' "$site/home/index.html" | sort -u | while read -r icon; do
  name="$(basename "$icon")"
  cp "$root/assets/icons/${name%%-*}/$name" "$public/assets/icons/"
done
mdbook build "$site"
python3 "$site/finish.py" "$root/docs" "$public" "$site_url"
