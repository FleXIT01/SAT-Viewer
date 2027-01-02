#!/bin/sh
# Build the desktop user's SAT-Viewer binary and run it inside the TBS5580 VM.
set -eu

if [ "$#" -eq 0 ]; then
    echo "Der Start mit physischer TBS5580 ist nach einem Host-Stillstand ausgesetzt." >&2
    echo "Host-Prüfung mit $0 --host-status, Testoberfläche mit $0 --ohne-tuner." >&2
    exit 1
fi

repo="$(cd "$(dirname "$0")/.." && pwd -P)"
if [ "$#" -eq 1 ] && [ "$1" = --host-status ]; then
    exec "$repo/scripts/tbs-test-vm.sh" --host-status
fi
if [ "$#" -ne 1 ]; then
    echo "Aufruf: $0 --host-status | --ohne-tuner | --usb-test" >&2
    exit 2
fi
case "$1" in
    --ohne-tuner) set -- --state-dir=/var/lib/satviewer-vm-demo ;;
    --usb-test)
        "$repo/scripts/tbs-test-vm.sh" --check --usb-test
        set -- --usb-test --state-dir=/var/lib/satviewer-vm-usb-test ;;
    --usb|--experimental-usb)
        echo "Physische USB-Durchreichung nach einem Host-Stillstand ausgesetzt." >&2
        exit 1 ;;
    --experimental-vfio=*)
        python3 "$repo/scripts/tbs-vfio-check.py" "${1#*=}"
        ;;
    *) echo "Aufruf: $0 --host-status | --ohne-tuner | --usb-test" >&2; exit 2 ;;
esac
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
if ! command -v cc >/dev/null 2>&1 || ! command -v c++ >/dev/null 2>&1; then
    sudo apt-get install -y --no-remove build-essential
fi

echo "Baue SAT-Viewer."
nice -n 10 cargo build --locked --release --jobs 2 -p satviewd --target-dir "$repo/target"
exec sudo "$repo/scripts/tbs-test-vm.sh" --setup "$@" --viewer="$repo/target/release/satviewd"
