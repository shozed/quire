#!/usr/bin/env bash
# Makes assets/Assets.car, the icon as macOS reads it, from assets/Quire.icon. Run it after changing the
# icon in Icon Composer; the result is kept in git, so building Quire doesn't need this.
set -euo pipefail
cd "$(dirname "$0")/.."

mkdir -p target
clang -fobjc-arc -Wall scripts/icon.m -o target/icon -framework Foundation
target/icon assets/Quire.icon target/Assets.car
mv target/Assets.car assets/Assets.car
echo "made assets/Assets.car"
