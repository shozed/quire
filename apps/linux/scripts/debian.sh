#!/usr/bin/env bash
# Makes a package for Debian, Ubuntu and what is made from them, of a program that is there already:
#   scripts/debian.sh <quire> <x64 or arm64> <folder>
# It takes dpkg-deb and objdump, of any kind of processor.
set -euo pipefail
program=$(realpath "$1") folder=$(realpath "$3")
case "$2" in x64) cpu=amd64 ;; *) cpu=$2 ;; esac
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# It runs with the glibc that it was made with, and with older ones as far as it makes no use of what is new.
glibc=$(objdump -T "$program" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1)
if [ -z "$glibc" ]; then
  echo "$program does not say which glibc it needs." >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
chmod 755 "$work"
scripts/stage.sh "$program" "$work/usr"
size=$(du -sk "$work/usr" | cut -f 1)
mkdir "$work/DEBIAN"
# The libraries for Wayland and for drawing are only looked for when it runs, and so are all programs.
cat > "$work/DEBIAN/control" << CONTROL
Package: quire
Version: $version
Architecture: $cpu
Maintainer: Quire (https://github.com/shozed/quire/issues)
Installed-Size: $size
Section: editors
Priority: optional
Homepage: https://github.com/shozed/quire
Depends: libc6 (>= ${glibc#GLIBC_}), libgcc-s1, libxcb1, libxkbcommon0, libxkbcommon-x11-0,
 curl, fontconfig, hicolor-icon-theme, libegl1, libvulkan1, libwayland-client0, libwayland-egl1,
 xdg-desktop-portal, xdg-utils
Recommends: fonts-noto-color-emoji, hunspell-en-us, mesa-vulkan-drivers, pkexec, poppler-utils,
 xdg-user-dirs
Suggests: chromium | weasyprint, texlive-latex-recommended
Description: Pages and databases in a folder of your own
 Quire keeps notes, tasks and databases as Markdown files in a folder of your own.
 They stay yours, and other apps, such as Obsidian, can open them too.
CONTROL
# Files are of root in it, whoever makes it.
dpkg-deb --root-owner-group --build "$work" "$folder/quire_${version}_$cpu.deb" > /dev/null
