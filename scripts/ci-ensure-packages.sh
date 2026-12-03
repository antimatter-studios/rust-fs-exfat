#!/usr/bin/env bash
# Install missing packages on Debian-based Linux runners.
set -euo pipefail

package_installed() {
    local status
    status="$(dpkg-query -W -f='${db:Status-Status}' "$1" 2>/dev/null)" &&
        [[ "$status" == installed ]]
}

missing=()
for package in "$@"; do
    if package_installed "$package"; then
        continue
    fi
    if [[ "$package" == build-essential ]] &&
        package_installed gcc && package_installed g++ && package_installed make &&
        package_installed libc6-dev; then
        continue
    fi
    missing+=("$package")
done

if (( ${#missing[@]} )); then
    sudo apt-get update
    sudo apt-get install -y --no-install-recommends "${missing[@]}"
fi
