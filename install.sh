#!/bin/sh
# Install SAT-Viewer or update it:
#   curl -fsSL https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/install.sh | sh
set -eu

# The shell reads this script from a pipe. The function makes sure that it runs
# only after the whole script has arrived.
main() {
    source="${SATVIEWER_SOURCE:-https://github.com/FleXIT01/SAT-Viewer.git}"
    target="$HOME/.local/share/SAT-Viewer"

    if [ "$(id -u)" = 0 ]; then
        echo "Starte die Installation als normaler Benutzer, ohne sudo." >&2
        exit 1
    fi
    if [ "$(uname -m)" != x86_64 ]; then
        echo "SAT-Viewer läuft nur auf PCs mit 64-Bit-Prozessor von Intel oder AMD." >&2
        exit 1
    fi
    if ! command -v apt-get >/dev/null 2>&1; then
        echo "Die Installation unterstützt Ubuntu, Linux Mint und Debian." >&2
        exit 1
    fi
    if ! command -v git >/dev/null 2>&1; then
        echo "Installiere git. Dafür braucht Linux dein Passwort."
        sudo apt-get update
        sudo apt-get install -y git
    fi

    if [ -d "$target/.git" ]; then
        echo "Aktualisiere SAT-Viewer in $target"
        git -C "$target" pull --ff-only origin main
    else
        echo "Lade SAT-Viewer nach $target"
        mkdir -p "$(dirname "$target")"
        git clone --branch main "$source" "$target"
    fi
    # On Windows, install.ps1 creates the shortcuts.
    if ! grep -qi microsoft /proc/sys/kernel/osrelease; then
        "$target/scripts/sat-viewer.sh" --install
        echo
        echo "Fertig. Du findest SAT-Viewer im Anwendungsmenü."
    fi
    echo "Der erste Start dauert einige Minuten, weil er Programm und Treiber baut."
}

main
