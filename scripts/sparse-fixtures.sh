#!/usr/bin/env bash
# The fixture producer uses GNU tar to record zero ranges as holes. The Linux
# and macOS consumers extract that sparse archive and verify every file against
# the producer's manifest before a tier can see it.
set -euo pipefail

case "${1:-}" in
    pack)
        test-disks/build-fixtures.sh --check
        mkdir -p tmp
        cd test-disks
        shasum -a 256 exfat-* > ../tmp/fixtures.sha256
        for image in exfat-*.img; do
            fallocate --dig-holes "$image"
        done
        tar --format=pax --sparse -czf ../tmp/fixtures.tar.gz \
            exfat-* -C ../tmp fixtures.sha256
        ;;
    unpack)
        tar -xzf tmp/fixtures.tar.gz -C test-disks
        (cd test-disks && shasum -a 256 --strict --check fixtures.sha256)
        test-disks/build-fixtures.sh --check
        rm test-disks/fixtures.sha256
        ;;
    *)
        echo "usage: sparse-fixtures.sh pack|unpack" >&2
        exit 2
        ;;
esac
