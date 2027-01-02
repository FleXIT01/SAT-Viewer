#!/bin/sh
# Build SAT-Viewer and run it with the TBS5580 inside the VM.
#
#   ./scripts/sat-viewer.sh              starten und die Oberfläche im Browser öffnen
#   ./scripts/sat-viewer.sh --stop       beenden
#   ./scripts/sat-viewer.sh --window     ohne Terminal starten, mit Fenstern für Fortschritt und Passwort
#   ./scripts/sat-viewer.sh --prepare    Werkzeuge installieren, Programm und Treiber vorab bauen
#   ./scripts/sat-viewer.sh --install    Eintrag im Anwendungsmenü anlegen
#   ./scripts/sat-viewer.sh --uninstall  Eintrag wieder entfernen
#   ./scripts/sat-viewer.sh --autostart  mit dem PC starten, ohne Passwort (--no-autostart beendet das)
#   ./scripts/sat-viewer.sh --update     neue Version laden, wenn SAT-Viewer mit dem PC startet
#   ./scripts/sat-viewer.sh --host-status | --ohne-tuner | --usb-test
set -eu

repo="$(cd "$(dirname "$0")/.." && pwd -P)"
url=http://127.0.0.1:8230
cargo=cargo
risk="SAT-Viewer übergibt die TBS5580 an eine virtuelle Maschine.
Früher ist der Rechner beim Betrieb der Box eingefroren. Die Ursache ist nicht geklärt.
Speichere vor dem ersten Start offene Arbeit."
usage="Aufruf: $0 [--stop | --window | --prepare | --install | --uninstall | --autostart | --no-autostart | --update | --host-status | --ohne-tuner | --usb-test]"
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
    # A new tab is easy to miss behind other windows, so open a window of its own.
    case "$(xdg-settings get default-web-browser 2>/dev/null || true)" in
        *firefox*) set -- firefox --new-window "$url/" ;;
        google-chrome*) set -- google-chrome "--app=$url/" ;;
        chromium*) set -- chromium "--app=$url/" ;;
        brave*) set -- brave-browser "--app=$url/" ;;
        microsoft-edge*) set -- microsoft-edge "--app=$url/" ;;
        *) set -- xdg-open "$url/" ;;
    esac
    command -v "$1" >/dev/null 2>&1 || set -- xdg-open "$url/"
    if command -v "$1" >/dev/null 2>&1; then
        setsid -f "$@" >/dev/null 2>&1 </dev/null
    else
        echo "Öffne $url/ im Browser."
    fi
}

# Without a terminal, the desktop asks for the password in its own window.
as_root() {
    if [ -n "${SATVIEWER_GUI:-}" ]; then
        pkexec "$@"
    else
        sudo "$@"
    fi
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
    if [ "$mode" = --prepare ] && ! in_wsl; then
        command -v zenity >/dev/null 2>&1 || set -- "$@" zenity
        command -v pkexec >/dev/null 2>&1 || set -- "$@" pkexec
    fi
    if ! find_rust; then
        command -v apt-get >/dev/null 2>&1 || {
            echo "SAT-Viewer braucht Rust ab Version 1.77." >&2
            return 1
        }
        as_root apt-get update
        rust=""
        for suffix in "" -1.97 -1.91 -1.89 -1.85 -1.84 -1.83 -1.82 -1.81 -1.80; do
            version="$(apt-cache policy "rustc$suffix" | sed -n 's/^  Candidate: 1\.\([0-9]*\)\..*/\1/p')"
            if [ "${version:-0}" -ge 77 ]; then
                rust="cargo$suffix rustc$suffix"
                break
            fi
        done
        [ -n "$rust" ] || {
            echo "Diese Linux-Version bietet kein Rust ab 1.77 an. Nutze Ubuntu ab 24.04, Debian ab 13 oder https://rustup.rs" >&2
            return 1
        }
        # shellcheck disable=SC2086 # two package names
        set -- "$@" $rust
    fi
    [ "$#" -gt 0 ] || return 0
    echo "Installiere fehlende Werkzeuge: $*"
    as_root apt-get install -y --no-remove "$@"
    find_rust
}

ask_once() {
    [ ! -f "$consent" ] || return 0
    if [ ! -t 0 ]; then
        echo "Der erste Start braucht ein Terminal für eine Rückfrage." >&2
        exit 1
    fi
    echo "$risk"
    printf 'Einverstanden? Diese Frage kommt nur einmal. JA eingeben: '
    read -r answer
    if [ "$answer" != JA ]; then
        echo "Nicht gestartet." >&2
        exit 1
    fi
    mkdir -p "$(dirname "$consent")"
    : > "$consent"
}

can_use_windows() {
    command -v zenity >/dev/null 2>&1 && command -v pkexec >/dev/null 2>&1
}

write_desktop_entry() {
    mkdir -p "$(dirname "$desktop_file")"
    # Inside quotes, desktop files escape these characters twice.
    program="$(printf '%s' "$repo/scripts/sat-viewer.sh" | sed 's/[\\"`$]/\\\\&/g; s/%/%%/g')"
    terminal=true
    ! can_use_windows || terminal=false
    cat > "$desktop_file" <<DESKTOP
[Desktop Entry]
Type=Application
Name=SAT-Viewer
Comment=Satellitenfernsehen mit der TBS5580
Exec="$program" --window
Icon=video-television
Terminal=$terminal
StartupNotify=true
Categories=AudioVideo;Video;TV;
Actions=stop;update;autostart;no-autostart;

[Desktop Action stop]
Name=Beenden
Exec="$program" --stop

[Desktop Action update]
Name=Aktualisieren
Exec="$program" --update

[Desktop Action autostart]
Name=Mit dem PC starten
Exec="$program" --autostart

[Desktop Action no-autostart]
Name=Nicht mehr mit dem PC starten
Exec="$program" --no-autostart
DESKTOP
    # Show the entry without a new login.
    update-desktop-database "$(dirname "$desktop_file")" 2>/dev/null || true
}

# Entries of earlier versions lack actions or opened a terminal. GNOME ignores a change of
# Terminal= alone until the next login, so the new entry has another command.
renew_desktop_entry() {
    if can_use_windows && grep -qF "$repo/scripts/sat-viewer.sh" "$desktop_file" 2>/dev/null &&
        ! grep -q '^Exec=.* --no-autostart$' "$desktop_file"; then
        write_desktop_entry
    fi
}

service=/etc/systemd/system/satviewer.service

tell() {
    if [ -t 1 ] || ! can_use_windows; then
        echo "$1"
    else
        zenity --info "--title=SAT-Viewer" --width=420 --text="$1" || true
    fi
}

# Without a terminal, the desktop asks for the password.
use_windows_without_terminal() {
    if [ ! -t 0 ] && can_use_windows; then
        SATVIEWER_GUI=1
        export SATVIEWER_GUI
    fi
}

# Waits for the service, which may be building the driver for a new kernel.
wait_for_service() {
    window=""
    if [ -n "${SATVIEWER_GUI:-}" ] && ! request /; then
        sleep 900 | zenity --progress "--title=SAT-Viewer" --width=420 --pulsate --no-cancel \
            --text="SAT-Viewer startet …" >/dev/null 2>&1 &
        window=$!
    fi
    result=0
    until_service_answers || result=$?
    [ -z "$window" ] || kill "$window" 2>/dev/null || true
    return "$result"
}

until_service_answers() {
    attempts=0
    until request /; do
        attempts=$((attempts + 1))
        if [ "$attempts" -ge 600 ] || ! systemctl is-active --quiet satviewer.service; then
            if [ "$attempts" -ge 600 ] || [ "$(systemctl show -P SubState satviewer.service)" != auto-restart ]; then
                tell "SAT-Viewer startet nicht. Ist die TBS-Box angesteckt und eingeschaltet? Mehr steht in: journalctl -u satviewer"
                return 1
            fi
        fi
        sleep 1
    done
}

start_service() {
    use_windows_without_terminal
    case "$(systemctl show -P SubState satviewer.service)" in
        running | start*) ;;
        *) as_root "$repo/scripts/autostart.sh" start ;;
    esac
    wait_for_service && open_browser
}

find_recordings_dir() {
    videos="$(xdg-user-dir VIDEOS 2>/dev/null || true)"
    # Without a configured folder, xdg-user-dir prints the home directory.
    if [ -z "$videos" ] || [ "${videos%/}" = "${HOME%/}" ]; then
        videos="$HOME/Videos"
    fi
    recordings="$videos/SAT-Viewer"
    mkdir -p "$recordings"
}

title="--title=SAT-Viewer"
cache="${XDG_CACHE_HOME:-$HOME/.cache}/satviewer"
log="$cache/start.log"

# Translates the log of a start into one line for the progress window.
current_step() {
    awk '
        /^Lade die neue Version/ { step = "Die neue Version wird geladen …" }
        /nicht angesteckt/ { step = "Bitte die TBS-Box anstecken und einschalten." }
        /^Installiere fehlende/ { step = "Fehlende Programme werden installiert …" }
        /^TBS5580 gefunden/ { step = "TBS-Box gefunden." }
        /^Baue SAT-Viewer/ { step = "Das Programm wird gebaut …" }
        /braucht SAT-Viewer dein Passwort/ { step = "Bitte gib dein Passwort ein." }
        /Voraussetzungen einrichten/ { step = "Der Start wird vorbereitet …" }
        /^Baue den TBS5580-Treiber/ { step = "Der Treiber wird gebaut. Das dauert einige Minuten …" }
        /^Starte VM-Test/ { step = "Der Treiber wird geprüft …" }
        /^TBS5580: .*keine gebundene/ { if (step ~ /vorbereitet|geprüft|gebaut …/) step = "Die TBS-Box startet …" }
        END { print step ? step : "SAT-Viewer startet …" }
    ' "$log"
}

started() {
    # After an update, only the new start counts.
    awk '
        /^Lade die neue Version/ { started = 0 }
        /^SAT-Viewer läuft auf/ { started = 1 }
        END { exit !started }
    ' "$log"
}

# Shows the progress of a start until it is done. Fails if the user closes the window.
show_progress() {
    while kill -0 "$1" 2>/dev/null && ! started; do
        printf '# %s\n' "$(current_step)" 2>/dev/null || break
        sleep 1
    done | zenity --progress "$title" --width=420 --pulsate --auto-close --text="$2"
}

start_from_desktop() {
    renew_desktop_entry
    if request /; then
        open_browser
        exit 0
    fi
    if [ -f "$service" ]; then
        start_service
        exit 0
    fi
    if ! can_use_windows; then
        if [ -t 0 ]; then
            exec "$0"
        fi
        echo "Für den Start ohne Terminal fehlt zenity oder pkexec." >&2
        exit 1
    fi
    mkdir -p "$cache"
    exec 8>"$cache/start.lock"
    if ! flock -n 8; then
        zenity --info "$title" --timeout=5 --text="SAT-Viewer startet gerade. Der Browser öffnet sich von selbst." || true
        exit 0
    fi
    if [ ! -f "$consent" ]; then
        zenity --question "$title" --width=420 --ok-label=Starten --cancel-label=Abbrechen \
            --text="$risk

Diese Frage kommt nur einmal." || exit 0
        mkdir -p "$(dirname "$consent")"
        : > "$consent"
    fi
    : > "$log"
    SATVIEWER_GUI=1 "$0" > "$log" 2>&1 </dev/null 8>&- &
    child=$!
    if ! show_progress "$child" "SAT-Viewer startet …"; then
        # Once the virtual machine is starting, closing the window only hides it.
        if ! started && ! grep -q 'Voraussetzungen einrichten' "$log"; then
            kill "$child" 2>/dev/null || true
            exit 0
        fi
    fi
    status=0
    wait "$child" || status=$?
    # pkexec returns 126 if the user closes the password window.
    if [ "$status" = 126 ] && grep -q '^Lade die neue Version' "$log"; then
        zenity --info "$title" --width=420 \
            --text="Das Update ist geladen, aber ohne Passwort startet SAT-Viewer nicht. Klicke im Anwendungsmenü auf SAT-Viewer." || true
    elif [ "$status" != 0 ] && [ "$status" != 126 ]; then
        zenity --error "$title" --width=520 --no-markup \
            --text="SAT-Viewer wurde mit einem Fehler beendet.

$(tail -n 6 "$log" | cut -c 1-300)

Protokoll: $log" || true
    fi
    exit "$status"
}

mode="${1:-start}"
# Set while restarting after an update.
updated_from="${SATVIEWER_UPDATED_FROM:-}"
unset SATVIEWER_UPDATED_FROM
case "$mode" in
    start|--ohne-tuner|--usb-test|--experimental-vfio=*) ;;
    # Earlier menu entries use --desktop.
    --window | --desktop) start_from_desktop ;;
    --prepare | --autostart | --update) ;;
    --no-autostart)
        use_windows_without_terminal
        if [ -f "$service" ]; then
            as_root "$repo/scripts/autostart.sh" disable
        fi
        tell "SAT-Viewer startet nicht mehr mit dem PC."
        exit 0 ;;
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
        write_desktop_entry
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
    if [ -n "${SATVIEWER_GUI:-}" ]; then
        show_progress "$$" "SAT-Viewer wird aktualisiert …" >/dev/null 2>&1 &
    fi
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

set_up_autostart() {
    use_windows_without_terminal
    if [ ! -d /run/systemd/system ]; then
        tell "Der automatische Start braucht systemd."
        return 1
    fi
    if [ ! -f "$consent" ]; then
        tell "Starte SAT-Viewer zuerst einmal normal und prüfe, ob alles läuft."
        return 1
    fi
    if request / && ! [ -f "$service" ]; then
        tell "Beende SAT-Viewer zuerst und wähle dann noch einmal „Mit dem PC starten“."
        return 1
    fi
    find_rust
    (cd "$repo" && build)
    find_recordings_dir
    as_root "$repo/scripts/autostart.sh" enable "$repo/target/release/satviewd" "$recordings"
    wait_for_service && tell "SAT-Viewer startet jetzt mit dem PC. Ein Passwort ist dafür nicht mehr nötig."
}

update_service() {
    if [ ! -f "$service" ]; then
        tell "Klicke in SAT-Viewer auf „Nach Updates suchen“."
        return 0
    fi
    use_windows_without_terminal
    before="$(git -C "$repo" rev-parse HEAD)"
    if ! git -C "$repo" pull --ff-only origin main; then
        tell "Aktualisieren nicht möglich. Besteht eine Internetverbindung?"
        return 1
    fi
    find_rust
    if ! (cd "$repo" && build); then
        git -C "$repo" reset --keep "$before"
        tell "Die neue Version lässt sich nicht bauen. Die bisherige läuft weiter."
        return 1
    fi
    as_root "$repo/scripts/autostart.sh" update "$repo/target/release/satviewd"
    renew_desktop_entry
    wait_for_service && tell "SAT-Viewer ist auf dem neuesten Stand."
}

run() {
    if [ "$(id -u)" = 0 ]; then
        echo "Starte $0 als normaler Benutzer. Das Skript fragt bei Bedarf nach sudo." >&2
        return 1
    fi
    renew_desktop_entry
    if [ "$mode" != --prepare ] && request /; then
        echo "SAT-Viewer läuft bereits."
        open_browser
        return 0
    fi
    if [ "$mode" = start ] && [ -f "$service" ]; then
        start_service
        return
    fi
    install_build_tools
    case "$mode" in
        start)
            wait_for_box
            "$repo/scripts/tbs-test-vm.sh" --check --usb-test
            ask_once
            find_recordings_dir
            echo "Aufnahmen: $recordings"
            set -- --usb-confirmed --state-dir=/var/lib/satviewer-vm-usb-test --recordings-dir="$recordings" ;;
        --prepare) ;;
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
    [ -n "${SATVIEWER_GUI:-}" ] || sudo -v
    if [ "$mode" = --prepare ]; then
        # Builds the driver and tests it in a virtual machine without the box.
        as_root "$repo/scripts/tbs-test-vm.sh" --setup
        return 0
    fi
    # After an update, the open page reloads by itself.
    if [ "$mode" = start ] && [ -z "$updated_from" ]; then
        open_browser_when_ready "$$" &
    fi
    status=0
    as_root "$repo/scripts/tbs-test-vm.sh" --setup "$@" --updater --viewer="$repo/target/release/satviewd" ||
        status=$?
    if [ "$status" = 10 ]; then
        update
    fi
    return "$status"
}

case "$mode" in
    --autostart) set_up_autostart ;;
    --update) update_service ;;
    *) run ;;
esac
