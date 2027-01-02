#!/bin/sh
# Starts SAT-Viewer together with the PC. Runs as root, called by sat-viewer.sh.
#
# The service only uses copies that belong to root. Otherwise every program of
# the user could change what runs as root at the next start of the PC.
#
#   autostart.sh enable <satviewd> <Aufnahmeordner>   einrichten und starten
#   autostart.sh update <satviewd>                    neue Version übernehmen
#   autostart.sh start | disable
#   autostart.sh run                                  vom Dienst aufgerufen
set -eu

root="${SATVIEWER_ROOT:-}"
library="$root/usr/local/lib/satviewer"
unit="$root/etc/systemd/system/satviewer.service"
state="$root/var/lib/satviewer-vm-usb-test"
marker="$state/.autostart-running"
source="$(cd "$(dirname "$0")" && pwd -P)"

copy_program() {
    install -d -m 0755 "$library"
    for file in tbs-test-vm.sh tbs-driver.sh tbs-vm-runner.py satviewer_lan.py \
        tbs-vfio-check.py autostart.sh; do
        install -m 0755 "$source/$file" "$library/.$file.new"
        mv -f "$library/.$file.new" "$library/$file"
    done
    install -m 0755 "$1" "$library/.satviewd.new"
    mv -f "$library/.satviewd.new" "$library/satviewd"
}

write_unit() {
    cat > "$unit" <<'UNIT'
[Unit]
Description=SAT-Viewer
After=network-online.target
Wants=network-online.target
StartLimitIntervalSec=0

[Service]
ExecStart=/usr/local/lib/satviewer/autostart.sh run
# The guest finishes files before it ends.
ExecStop=/bin/sh -c 'pkill -TERM -f "^python3 /usr/local/lib/satviewer/tbs-vm-runner.py" || exit 0; for i in $(seq 150); do pgrep -f "^python3 /usr/local/lib/satviewer/tbs-vm-runner.py" >/dev/null || exit 0; sleep 0.2; done'
TimeoutStopSec=45
Restart=on-failure
RestartSec=30
# The box may be connected or switched on later.
RestartPreventExitStatus=77

[Install]
WantedBy=multi-user.target
UNIT
}

boot_id() {
    cat "${SATVIEWER_BOOT_ID:-/proc/sys/kernel/random/boot_id}"
}

run_service() {
    mkdir -p "$state"
    # After a freeze the marker of the last start of the PC is still there.
    if [ -f "$marker" ] && [ "$(cat "$marker")" != "$(boot_id)" ]; then
        echo "Der PC ging aus, während SAT-Viewer lief. Kein automatischer Start, klicke dafür auf das Symbol." >&2
        exit 77
    fi
    boot_id > "$marker"
    # A stop while the driver is being built is no freeze.
    trap 'rm -f "$marker"; exit 0' TERM
    status=0
    "$library/tbs-test-vm.sh" --setup --usb-confirmed --autostarted \
        --state-dir="$state" --recordings-dir="$(cat "$library/recordings-dir")" \
        --viewer="$library/satviewd" || status=$?
    rm -f "$marker"
    # 130 follows a normal stop of the service.
    [ "$status" != 130 ] || status=0
    exit "$status"
}

[ "$(id -u)" = 0 ] || [ -n "$root" ] || { echo "Dafür sind Root-Rechte nötig." >&2; exit 1; }
case "${1:-}" in
    enable)
        [ -x "${2:-}" ] && [ -d "${3:-}" ] || { echo "Programm oder Aufnahmeordner fehlt." >&2; exit 2; }
        copy_program "$2"
        printf '%s\n' "$3" > "$library/recordings-dir"
        write_unit
        rm -f "$marker"
        systemctl daemon-reload
        systemctl enable satviewer.service
        systemctl restart satviewer.service ;;
    update)
        [ -f "$unit" ] || exit 1
        systemctl stop satviewer.service
        copy_program "$2"
        write_unit
        rm -f "$marker"
        systemctl daemon-reload
        systemctl start satviewer.service ;;
    start)
        rm -f "$marker"
        systemctl restart satviewer.service ;;
    disable)
        systemctl disable --now satviewer.service || true
        rm -f -- "$unit" "$marker"
        rm -rf -- "$library"
        systemctl daemon-reload ;;
    run) run_service ;;
    *) echo "Aufruf: $0 enable | update | start | disable | run" >&2; exit 2 ;;
esac
