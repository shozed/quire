#!/usr/bin/env bash
# Puts a build where a system or a person has programs: stage.sh <quire> <folder>, such as /usr or ~/.local.
set -euo pipefail
program=$1 to=$2
here=$(cd "$(dirname "$0")/.." && pwd)
install -Dm755 "$program" "$to/bin/quire"
install -Dm644 "$here/packaging/app.quire.Quire.desktop" "$to/share/applications/app.quire.Quire.desktop"
install -Dm644 "$here/assets/quire.png" "$to/share/icons/hicolor/256x256/apps/app.quire.Quire.png"
