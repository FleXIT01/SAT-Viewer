#!/bin/sh
# Build SAT-Viewer and run it with the TBS5580 inside the VM.
#
#   ./scripts/sat-viewer.sh              starten und die Oberfläche im Browser öffnen
#   ./scripts/sat-viewer.sh --stop       beenden
#   ./scripts/sat-viewer.sh --install    Eintrag im Anwendungsmenü anlegen
#   ./scripts/sat-viewer.sh --uninstall  Eintrag wieder entfernen
#   ./scripts/sat-viewer.sh --host-status | --ohne-tuner | --usb-test
set -eu

repo="$(cd "$(dirname "$0")/.." && pwd -P)"
url=http://127.0.0.1:8230
cargo=cargo
usage="Aufruf: $0 [--stop | --install | --uninstall | --host-status | --ohne-tuner | --usb-test]"
desktop_file="${XDG_DATA_HOME:-$HOME/.local/share}/applications/sat-viewer.desktop"
consent="${XDG_CONFIG_HOME:-$HOME/.config}/satviewer/box-an-vm-uebergeben"

if [ "$#" -gt 1 ]; then
    echo "$usage" >&2
    exit 2
fi

# Prints nothing and fails if SAT-Viewer does not answer.
request() {
    python3 - "$url$1" "${2:-GET}" <<'PYTHON' 2>/dev/null
import sys, urllib.request
request = urllib.request.Request(sys.argv[1], method=sys.argv[2])
with urllib.request.urlopen(request, timeout=5) as response:
    body = response.read()
sys.exit(sys.argv[2] == "GET" and b"<title>SAT-Viewer</title>" not in body)
PYTHON
}

in_wsl() {
    grep -qi microsoft /proc/sys/kernel/osrelease
}

open_browser() {
    if in_wsl; then
        # explorer.exe reports an error even if it opens the page.
        (cd /mnt/c 2>/dev/null && explorer.exe "$url/") >/dev/null 2>&1 || true
        return
    fi
    xdg-open "$url/" >/dev/null 2>&1 || echo "Öffne $url/ im Browser."
}

open_browser_when_ready() {
    attempts=0
    while [ "$attempts" -lt 300 ] && kill -0 "$1" 2>/dev/null; do
        if request /; then
            open_browser
            return
        fi
        attempts=$((attempts + 1))
        sleep 1
    done
}

box_connected() {
    grep -lx 734c /sys/bus/usb/devices/*/idVendor 2>/dev/null |
        sed 's/idVendor$/idProduct/' | xargs -r grep -qx 5580
}

wait_for_box() {
    ! box_connected || return 0
    echo "Die TBS5580 ist nicht angesteckt oder nicht eingeschaltet."
    echo "Verbinde sie mit einem beliebigen USB-Anschluss. Strg+C bricht ab."
    until box_connected; do
        sleep 1
    done
    # The kernel needs a moment to read the new device.
    sleep 2
    echo "TBS5580 gefunden."
}

# Older distributions offer newer compilers as separate packages.
find_rust() {
    for suffix in "" -1.97 -1.91 -1.89 -1.85 -1.84 -1.83 -1.82 -1.81 -1.80; do
        command -v "cargo$suffix" >/dev/null 2>&1 && command -v "rustc$suffix" >/dev/null 2>&1 || continue
        minor="$("rustc$suffix" --version | sed -n 's/^rustc 1\.\([0-9]*\)\..*/\1/p')"
        if [ "${minor:-0}" -ge 77 ]; then
            cargo="cargo$suffix"
            RUSTC="$(command -v "rustc$suffix")"
            export RUSTC
            return 0
        fi
    done
    return 1
}

install_build_tools() {
    set --
    command -v cc >/dev/null 2>&1 && command -v c++ >/dev/null 2>&1 || set -- "$@" build-essential
    command -v python3 >/dev/null 2>&1 || set -- "$@" python3
    command -v curl >/dev/null 2>&1 || set -- "$@" curl
    command -v modinfo >/dev/null 2>&1 || set -- "$@" kmod
    if ! find_rust; then
        command -v apt-get >/dev/null 2>&1 || {
            echo "SAT-Viewer braucht Rust ab Version 1.77." >&2
            return 1
        }
        sudo apt-get update
        rust=""
        for suffix in "" -1.97 -1.91 -1.89 -1.85 -1.84 -1.83 -1.82 -1.81 -1.80; do
            version="$(apt-cache policy "rustc$suffix" | sed -n 's/^  Candidate: 1\.\([0-9]*\)\..*/\1/p')"
            if [ "${version:-0}" -ge 77 ]; then
                rust="cargo$suffix rustc$suffix"
                break
            fi
        done
        [ -n "$rust" ] || {
            echo "Diese Linux-Version bietet kein Rust ab 1.77 an. Nutze Ubuntu ab 22.04, Debian ab 13 oder https://rustup.rs" >&2
            return 1
        }
        # shellcheck disable=SC2086 # two package names
        set -- "$@" $rust
    fi
    [ "$#" -gt 0 ] || return 0
    echo "Installiere fehlende Werkzeuge: $*"
    sudo apt-get install -y --no-remove "$@"
    find_rust
}

ask_once() {
    [ ! -f "$consent" ] || return 0
    if [ ! -t 0 ]; then
        echo "Der erste Start braucht ein Terminal für eine Rückfrage." >&2
        exit 1
    fi
    echo "SAT-Viewer übergibt die TBS5580 an eine virtuelle Maschine."
    echo "Früher ist der Rechner beim Betrieb der Box eingefroren. Die Ursache ist nicht geklärt."
    echo "Speichere vor dem ersten Start offene Arbeit."
    printf 'Einverstanden? Diese Frage kommt nur einmal. JA eingeben: '
    read -r answer
    if [ "$answer" != JA ]; then
        echo "Nicht gestartet." >&2
        exit 1
    fi
    mkdir -p "$(dirname "$consent")"
    : > "$consent"
}

mode="${1:-start}"
# Set while restarting after an update.
updated_from="${SATVIEWER_UPDATED_FROM:-}"
unset SATVIEWER_UPDATED_FROM
case "$mode" in
    start|--ohne-tuner|--usb-test|--experimental-vfio=*) ;;
    --desktop)
        # Keep the window open after an error. Ctrl+C only ends the viewer.
        trap : INT
        status=0
        "$0" || status=$?
        if [ "$status" != 0 ]; then
            printf '\nSAT-Viewer wurde mit einem Fehler beendet. Enter schließt das Fenster. '
            read -r _ || true
        fi
        exit "$status" ;;
    --stop)
        if ! request /; then
            echo "SAT-Viewer läuft nicht."
        elif request /api/shutdown POST; then
            echo "SAT-Viewer wird beendet."
        else
            echo "SAT-Viewer ließ sich nicht beenden. Drücke Strg+C im Terminal, in dem es läuft." >&2
            exit 1
        fi
        exit 0 ;;
    --install)
        mkdir -p "$(dirname "$desktop_file")"
        # Inside quotes, desktop files escape these characters twice.
        program="$(printf '%s' "$repo/scripts/sat-viewer.sh" | sed 's/[\\"`$]/\\\\&/g; s/%/%%/g')"
        cat > "$desktop_file" <<DESKTOP
[Desktop Entry]
Type=Application
Name=SAT-Viewer
Comment=Satellitenfernsehen mit der TBS5580
Exec="$program" --desktop
Icon=video-television
Terminal=true
Categories=AudioVideo;Video;TV;
Actions=stop;

[Desktop Action stop]
Name=Beenden
Exec="$program" --stop
DESKTOP
        # Show the entry without a new login.
        update-desktop-database "$(dirname "$desktop_file")" 2>/dev/null || true
        echo "SAT-Viewer steht jetzt im Anwendungsmenü: $desktop_file"
        exit 0 ;;
    --uninstall)
        rm -f -- "$desktop_file"
        echo "Eintrag im Anwendungsmenü entfernt."
        exit 0 ;;
    --host-status) exec "$repo/scripts/tbs-test-vm.sh" --host-status ;;
    --usb|--experimental-usb)
        echo "Physische USB-Durchreichung nach einem Host-Stillstand ausgesetzt." >&2
        exit 1 ;;
    *) echo "$usage" >&2; exit 2 ;;
esac

build() {
    nice -n 10 "$cargo" build --locked --release --jobs 2 -p satviewd --target-dir "$repo/target"
}

# Loads the published version and starts again, with the old one if that fails.
update() {
    echo "Lade die neue Version."
    SATVIEWER_UPDATED_FROM="$(git -C "$repo" rev-parse HEAD 2>/dev/null || true)"
    export SATVIEWER_UPDATED_FROM
    if [ "$(git -C "$repo" symbolic-ref --short HEAD 2>/dev/null)" != main ] ||
        ! git -C "$repo" fetch origin main || ! git -C "$repo" merge --ff-only FETCH_HEAD; then
        echo "Aktualisieren nicht möglich. SAT-Viewer startet mit der bisherigen Version." >&2
    fi
    if [ "$mode" = start ]; then
        exec "$repo/scripts/sat-viewer.sh"
    fi
    exec "$repo/scripts/sat-viewer.sh" "$mode"
}

run() {
    if [ "$(id -u)" = 0 ]; then
        echo "Starte $0 als normaler Benutzer. Das Skript fragt bei Bedarf nach sudo." >&2
        return 1
    fi
    if request /; then
        echo "SAT-Viewer läuft bereits."
        open_browser
        return 0
    fi
    install_build_tools
    case "$mode" in
        start)
            wait_for_box
            "$repo/scripts/tbs-test-vm.sh" --check --usb-test
            ask_once
            videos="$(xdg-user-dir VIDEOS 2>/dev/null || true)"
            # Without a configured folder, xdg-user-dir prints the home directory.
            if [ -z "$videos" ] || [ "${videos%/}" = "${HOME%/}" ]; then
                videos="$HOME/Videos"
            fi
            recordings="$videos/SAT-Viewer"
            mkdir -p "$recordings"
            echo "Aufnahmen: $recordings"
            set -- --usb-confirmed --state-dir=/var/lib/satviewer-vm-usb-test --recordings-dir="$recordings" ;;
        --ohne-tuner) set -- --state-dir=/var/lib/satviewer-vm-demo ;;
        --usb-test)
            "$repo/scripts/tbs-test-vm.sh" --check --usb-test
            set -- --usb-test --state-dir=/var/lib/satviewer-vm-usb-test ;;
        *)
            python3 "$repo/scripts/tbs-vfio-check.py" "${mode#*=}"
            set -- "$mode" ;;
    esac

    cd "$repo"
    echo "Baue SAT-Viewer."
    if ! build; then
        [ -n "$updated_from" ] || return 1
        echo "Die neue Version lässt sich nicht bauen. Zurück zur bisherigen." >&2
        git -C "$repo" reset --keep "$updated_from"
        build
    fi
    echo "Für die virtuelle Maschine braucht SAT-Viewer dein Passwort."
    sudo -v
    # After an update, the open page reloads by itself.
    if [ "$mode" = start ] && [ -z "$updated_from" ]; then
        open_browser_when_ready "$$" &
    fi
    status=0
    sudo "$repo/scripts/tbs-test-vm.sh" --setup "$@" --updater --viewer="$repo/target/release/satviewd" ||
        status=$?
    if [ "$status" = 10 ]; then
        update
    fi
    return "$status"
}

run
