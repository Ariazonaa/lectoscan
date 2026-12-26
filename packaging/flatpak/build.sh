#!/bin/sh
# Makes Lectoscan.flatpak from the .deb of the same version:
#   packaging/flatpak/build.sh path/to/Lectoscan_<version>_amd64.deb out/
# Needs flatpak, flatpak-builder and the Flathub remote (for GNOME's runtime and SDK).
set -eu
deb=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
here=$(cd "$(dirname "$0")" && pwd)
version=$(dpkg-deb -f "$deb" Version)
work=${FLATPAK_WORK:-"$here/build"}
mkdir -p "$work"
cp "$deb" "$here/lectoscan.deb"
meta="$here/com.lectoscan.Lectoscan.metainfo.xml"
cp "$meta" "$work/metainfo.keep"
trap 'cp "$work/metainfo.keep" "$meta"; rm -f "$here/lectoscan.deb"' EXIT
sed -i "s/VERSION/$version/; s/DATE/$(date +%F)/" "$meta"
flatpak-builder --force-clean --disable-rofiles-fuse --install-deps-from=flathub \
  --state-dir="$work/state" --repo="$work/repo" "$work/app" "$here/com.lectoscan.Lectoscan.yml"
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  "$work/repo" "$out/Lectoscan_${version}_x86_64.flatpak" com.lectoscan.Lectoscan
