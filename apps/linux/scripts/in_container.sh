#!/usr/bin/env bash
# What scripts/container.sh runs in the container before the command. /build is kept from one time to the next.
set -euo pipefail
export CARGO_HOME=/build/cargo CARGO_TARGET_DIR=/build/target PATH="/opt/cargo/bin:$PATH"
# Without all there is to debug by, tests are linked in a fraction of the time.
export CARGO_PROFILE_DEV_DEBUG=line-tables-only

# Some of what is compiled takes up to 2 GB, and more of that at once than there is memory for ends it.
memory=$(awk '/^MemTotal/ { print int($2 / 1024 / 1024 / 2) }' /proc/meminfo)
jobs=$(nproc)
if [ "$memory" -lt "$jobs" ]; then jobs=$memory; fi
if [ "$jobs" -lt 1 ]; then jobs=1; fi
export CARGO_BUILD_JOBS=$jobs

# Each kind of processor has a compiler and libraries of its own, and all of them run on this one.
for cpu in x86_64 aarch64; do
  small=${cpu}_unknown_linux_gnu
  large=$(echo "$small" | tr '[:lower:]' '[:upper:]')
  export "CARGO_TARGET_${large}_LINKER=$cpu-linux-gnu-gcc"
  export "CARGO_TARGET_${large}_RUSTFLAGS=-C link-arg=-fuse-ld=lld"
  export "CC_$small=$cpu-linux-gnu-gcc" "CXX_$small=$cpu-linux-gnu-g++" "AR_$small=$cpu-linux-gnu-ar"
  export "PKG_CONFIG_LIBDIR_$small=/usr/lib/$cpu-linux-gnu/pkgconfig:/usr/share/pkgconfig"
done
export PKG_CONFIG_ALLOW_CROSS=1
# Some tests are about files that must not be written, which root may all the same.
if [ "${1:-} ${2:-}" = "cargo test" ] && [ "$(stat -c %u .)" = 0 ]; then
  exec setpriv --bounding-set -dac_override,-dac_read_search "$@"
fi
exec "$@"
