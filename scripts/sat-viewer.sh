#!/bin/sh
# Build the desktop user's SAT-Viewer binary and run it inside the TBS5580 VM.
set -eu

if [ "$#" -ne 0 ]; then
    echo "Aufruf: $0" >&2
    exit 2
fi
if [ "$(id -u)" = 0 ]; then
    echo "Starte $0 als normaler Benutzer. Das Skript fragt bei Bedarf nach sudo." >&2
    exit 1
fi

repo="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$repo"
if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
    echo "Installiere die Rust-Werkzeuge."
    sudo apt-get update
    sudo apt-get install -y --no-remove cargo rustc
fi
if ! command -v cc >/dev/null 2>&1; then
    sudo apt-get install -y --no-remove build-essential
fi

echo "Baue SAT-Viewer."
cargo build --locked --release -p satviewd --target-dir "$repo/target"
exec sudo "$repo/scripts/tbs-test-vm.sh" --setup --usb --viewer="$repo/target/release/satviewd"
