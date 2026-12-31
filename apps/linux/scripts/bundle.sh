#!/usr/bin/env bash
# Builds Quire. Without anything it makes dist/quire; the rest is told by --help.
set -euo pipefail
cd "$(dirname "$0")/.."

help() {
  cat << 'HELP'
scripts/bundle.sh             makes dist/quire, to be put anywhere
scripts/bundle.sh --install   installs it for you, in ~/.local
scripts/bundle.sh --fedora    makes an RPM in dist
scripts/bundle.sh --arch      makes a package for pacman in dist; anything after it goes to makepkg
scripts/bundle.sh --debian    makes a package for apt in dist, for Debian, Ubuntu and those made from them

--fedora, --arch and --debian can be given together, and take the kinds of processor they are for. All that is asked
for at once is compiled only once:

  --x64     Intel and AMD
  --arm64   ARM

Without one, it is for that of this computer. What this computer cannot build by itself is built in a
container, such as all packages on a Mac. That takes OrbStack there, and Podman or Docker elsewhere.
HELP
}

# What `uname -m` says, in the words of the options.
cpu_here() {
  case "$(uname -m)" in
  x86_64) echo x64 ;;
  aarch64 | arm64) echo arm64 ;;
  *) uname -m ;;
  esac
}

# Whether this is that system, or one made from it, with what makes its packages. Others can have rpmbuild too.
can_build() {
  [ "$(uname -s)" = Linux ] && [ "$2" = "$(cpu_here)" ] || return 1
  grep -Eq "^ID(_LIKE)?=.*\\b$1" /etc/os-release || return 1
  case "$1" in
  fedora) command -v rpmbuild > /dev/null ;;
  arch) command -v makepkg > /dev/null ;;
  debian) command -v dpkg-deb > /dev/null && command -v objdump > /dev/null ;;
  esac
}

fedora() {
  version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
  rpmbuild -bb --build-in-place --define "_rpmdir $PWD/dist" --define "quire_version $version" \
    --define '_build_name_fmt %%{NAME}-%%{VERSION}-%%{RELEASE}.%%{ARCH}.rpm' packaging/fedora/quire.spec
}

arch() {
  (cd packaging/arch && PKGDEST="$PWD/../../dist" BUILDDIR="${BUILDDIR:-/tmp/quire-makepkg}" makepkg -f "$@")
}

debian() {
  cargo build --release --locked
  scripts/debian.sh "${CARGO_TARGET_DIR:-target}/release/quire" "$(cpu_here)" dist
}

on_linux() {
  if [ "$(uname -s)" != Linux ]; then
    echo "That only works on Linux. Here, --fedora, --arch and --debian make packages; see --help." >&2
    exit 1
  fi
}

case "${1:-}" in
"")
  on_linux
  cargo build --release --locked
  rm -rf dist/quire
  scripts/stage.sh "${CARGO_TARGET_DIR:-target}/release/quire" dist/quire
  echo "dist/quire/bin/quire"
  exit
  ;;
--install)
  on_linux
  cargo build --release --locked
  scripts/stage.sh "${CARGO_TARGET_DIR:-target}/release/quire" "$HOME/.local"
  # What Quire was known by until 27.2, which would be in the menu of apps beside this one.
  rm -f "$HOME/.local/share/applications/app.quire.Quire.desktop" \
    "$HOME/.local/share/icons/hicolor/256x256/apps/app.quire.Quire.png"
  # The desktop does not have ~/.local/bin on its PATH everywhere.
  sed -i "s|^Exec=quire|Exec=\"$HOME/.local/bin/quire\"|" "$HOME/.local/share/applications/co.shoze.quire.desktop"
  if command -v update-desktop-database > /dev/null; then
    update-desktop-database -q "$HOME/.local/share/applications" || true
  fi
  if command -v gtk-update-icon-cache > /dev/null; then
    gtk-update-icon-cache -qtf "$HOME/.local/share/icons/hicolor" || true
  fi
  echo "Installed for you, in ~/.local"
  exit
  ;;
esac

systems="" cpus=""
while [ $# -gt 0 ]; do
  case "$1" in
  --fedora | --arch | --debian) systems="$systems ${1#--}" ;;
  --x64 | --arm64) cpus="$cpus ${1#--}" ;;
  --help | -h)
    help
    exit
    ;;
  # From here on it is for makepkg.
  *) break ;;
  esac
  shift
done
if [ -z "$systems" ] || { [ $# -gt 0 ] && [ "$systems" != " arch" ]; }; then
  help >&2
  exit 1
fi

mkdir -p dist
elsewhere=()
for system in $systems; do
  for cpu in ${cpus:-$(cpu_here)}; do
    if can_build "$system" "$cpu"; then
      "$system" "$@"
    elif [ $# -gt 0 ]; then
      echo "What is for makepkg ($*) has no use in a container." >&2
      exit 1
    else
      elsewhere+=("$system:$cpu")
    fi
  done
done
if [ ${#elsewhere[@]} -gt 0 ]; then scripts/container.sh scripts/packages.sh "${elsewhere[@]}"; fi
