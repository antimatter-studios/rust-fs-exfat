#!/usr/bin/env bash
#
# guest-suite.sh [cargo test args...] — EVERY LINUX TIER, INSIDE THE VM.
#
# The fs-linux-test-harness [test] guest_command: `chore test:vm` (and
# `chore test` on a host that is not Linux) boots the VM and runs this from
# /repo, where the harness mounts this repository.
#
# WHY IT EXISTS. We run the Linux tests on Linux. On a Linux host that is
# the host itself and this is not used. On a Mac there is no exfat kernel
# driver, no exfatprogs and no loop mount, so the suite runs in here, from
# the same sources, with the same pinned toolchain: unit, images, the
# exfatprogs oracle, the kernel oracle and relan/exfat. Inside the guest the
# harness sets FLTH_GUEST=1, and tests/guest_support runs each guest script
# in a local shell rather than over SSH.
#
# THE TARGETS ARE EVERY tests/*.rs, derived rather than listed, so a test
# added later is run here with no edit: the library, every top-level test
# file, and the doctests. tests/oracle/*.rs are the macOS oracle's
# (`chore test:oracle-macos`, on a Mac host) and are not top-level files.
#
# The toolchain and the build directory live on the guest's own disk
# (/var/lib, /var/cache), so the first run pays a full build and later runs
# on the same guest are incremental.
set -euo pipefail

[ "${FLTH_GUEST:-}" = 1 ] ||
    { echo "guest-suite.sh runs INSIDE the harness VM ('chore test:vm')." >&2; exit 1; }

RUST_ROOT=/var/lib/rust-fs-exfat-rust
export RUSTUP_HOME="$RUST_ROOT/rustup"
export CARGO_HOME="$RUST_ROOT/cargo"
export CARGO_TARGET_DIR=/var/cache/rust-fs-exfat-target
export PATH="$CARGO_HOME/bin:$PATH"

# THE CORE SIBLING. Its scripts (the toolchain install) are reached as
# ../rust-fs-core, and the guest is given this repository, not the directory
# that holds it. `chore test:vm` stages the pinned checkout on the share,
# and this links it where ../rust-fs-core resolves from /repo.
staged=/share/siblings/rust-fs-core
[ -d "$staged" ] || {
    echo "guest-suite.sh: rust-fs-core is not staged on the share; 'chore test:vm' does that." >&2
    exit 1
}
[ -L /rust-fs-core ] || ln -sfn "$staged" /rust-fs-core

cd /repo
bash ../rust-fs-core/scripts/guest-rust-toolchain.sh
command -v cargo >/dev/null ||
    { echo "guest-suite.sh: no cargo in the guest after the toolchain install." >&2; exit 1; }

targets=(--lib)
for file in tests/*.rs; do
    targets+=(--test "$(basename "$file" .rs)")
done

echo "== in-guest suite: $(uname -srm), $(cargo --version), ${#targets[@]} targets"
started=$(date +%s)
# The scale test uses a sparse image just over 2 TiB. Some guest root
# filesystems reject that size, even though only a few blocks are allocated.
# Use the guest's own disk, with a private large-file filesystem if needed.
scratch_mount=/repo/tmp
mounted=0
cleanup() {
    status=$?
    trap - EXIT
    if [ "$mounted" = 1 ]; then
        umount "$scratch_mount" || exit 1
    fi
    if [ "$status" -eq 0 ]; then
        rm -rf -- "$scratch"
    else
        echo "guest-suite.sh: kept the failed run in $scratch" >&2
    fi
    exit "$status"
}
if [ "$(realpath -e /repo)" != /repo ] || [ -L "$scratch_mount" ] ||
    mountpoint -q "$scratch_mount"; then
    echo "guest-suite.sh: /repo/tmp must be a private, unmounted directory" >&2
    exit 1
fi
scratch="$(mktemp -d /var/tmp/exfat-suite.XXXXXX)"
trap cleanup EXIT
mkdir -p "$scratch_mount" "$scratch/files"
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
probe="$scratch/files/probe.img"
large_file_size=$(( 3 * 1024 * 1024 * 1024 * 1024 ))
if truncate -s "$large_file_size" "$probe" 2>/dev/null; then
    rm -- "$probe"
    mount --bind "$scratch/files" "$scratch_mount"
else
    rm -f -- "$probe"
    backing="$scratch/scratch.img"
    truncate -s 2G "$backing"
    # This filesystem contains only disposable test files. Leave its empty
    # inode tables sparse, and let umount detach its private loop device.
    mkfs.ext4 -q -F -b 4096 -m 0 -N 16384 -O huge_file,^has_journal \
        -E nodiscard,lazy_itable_init=1 "$backing"
    mount -t ext4 -o loop,nodev,nosuid "$backing" "$scratch_mount"
fi
mounted=1
mkdir "$scratch_mount/.write-seeds"
export EXFAT_GUEST_SCRATCH="$scratch_mount"
export TMPDIR="$scratch_mount"
# ONE STREAM. Cargo writes each target's `Running` line to stderr and the
# tests write to stdout. The harness carries the two back separately and does
# not keep their order, and scripts/test-outcomes.py names each test by the
# header above it (run 46487626794: tests/salvage.rs's header landed inside
# tests/read_only.rs's tests). `2>&1` here puts both in one pipe, in order.
cargo test --locked --profile test-opt --no-fail-fast --features cli,test-support "${targets[@]}" "$@" 2>&1
cargo test --locked --profile test-opt --all-features --doc 2>&1
echo "== in-guest suite: $(( $(date +%s) - started ))s"
