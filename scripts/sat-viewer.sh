#!/bin/sh
# Build the desktop user's SAT-Viewer binary and run it inside the TBS5580 VM.
set -eu

if [ "$#" -eq 0 ]; then
    echo "Der Start mit physischer TBS5580 ist nach einem Host-Stillstand ausgesetzt." >&2
    echo "Für eine reine Host-Prüfung: $0 --host-status" >&2
    exit 1
fi

repo="$(cd "$(dirname "$0")/.." && pwd -P)"
if [ "$#" -eq 1 ] && [ "$1" = --host-status ]; then
    exec "$repo/scripts/tbs-test-vm.sh" --host-status
fi
if [ "$#" -ne 1 ] || [ "$1" != --experimental-usb ]; then
    echo "Aufruf: $0 --host-status" >&2
    exit 2
fi
if [ "$(id -u)" = 0 ]; then
    echo "Starte $0 als normaler Benutzer. Das Skript fragt bei Bedarf nach sudo." >&2
    exit 1
fi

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
nice -n 10 cargo build --locked --release --jobs 2 -p satviewd --target-dir "$repo/target"
exec sudo "$repo/scripts/tbs-test-vm.sh" --setup --usb --experimental-usb --viewer="$repo/target/release/satviewd"
