#!/usr/bin/env bash
# Install missing packages on Debian-based Linux runners.
set -euo pipefail

missing=()
for package in "$@"; do
    if ! status="$(dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null)" ||
        [[ "$status" != installed ]]; then
        missing+=("$package")
    fi
done

if (( ${#missing[@]} )); then
    sudo apt-get update
    sudo apt-get install -y --no-install-recommends "${missing[@]}"
fi
