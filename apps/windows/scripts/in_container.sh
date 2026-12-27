#!/usr/bin/env bash
# What scripts/container.sh runs in the container before the command. /build is kept from one time to the next.
set -euo pipefail
export CARGO_HOME=/build/cargo CARGO_TARGET_DIR=/build/target PATH="/opt/cargo/bin:$PATH:/opt/mingw/bin"

# Some of what is compiled takes up to 2 GB, and more of that at once than there is memory for ends it.
memory=$(awk '/^MemTotal/ { print int($2 / 1024 / 1024 / 2) }' /proc/meminfo)
jobs=$(nproc)
if [ "$memory" -lt "$jobs" ]; then jobs=$memory; fi
if [ "$jobs" -lt 1 ]; then jobs=1; fi
export CARGO_BUILD_JOBS=$jobs

for cpu in x86_64 aarch64; do
  small=${cpu}_pc_windows_gnullvm
  large=$(echo "$small" | tr '[:lower:]' '[:upper:]')
  export "CARGO_TARGET_${large}_LINKER=$cpu-w64-mingw32-clang"
  # Otherwise it would ask for a library of the compiler beside it, which no Windows has.
  export "CARGO_TARGET_${large}_RUSTFLAGS=-C target-feature=+crt-static"
  export "CC_$small=$cpu-w64-mingw32-clang" "CXX_$small=$cpu-w64-mingw32-clang++" "AR_$small=llvm-ar"
done
# The names of all functions, which are of no use without the tools to read them. On Windows they go into a
# file of their own.
export CARGO_PROFILE_RELEASE_STRIP=symbols
exec "$@"
