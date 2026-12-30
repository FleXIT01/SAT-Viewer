#!/bin/sh
# SAT-Viewer – TBS5580 in einer Wegwerf-VM testen
#
# Der Gast startet aus einem eigenen RAM-Abbild ohne Host-Datenträger.
# Der Host liest Kernel, Module und Firmware. Module lädt nur der Gast.
#
# Aufruf:
#   ./scripts/tbs-test-vm.sh --check     # Voraussetzungen prüfen
#   ./scripts/tbs-test-vm.sh --print     # geplanten VM-Aufruf anzeigen
#   ./scripts/tbs-test-vm.sh             # Module im Gast ohne USB laden
#   sudo ./scripts/tbs-test-vm.sh --usb  # Box an den Gast durchreichen
#   ./scripts/tbs-test-vm.sh --keep      # RAM-Abbild und Protokoll behalten
#
# Für einen anderen Kernel: --release=... --kernel=/boot/...
# Dessen Modulbaum kann mit --module-root=/pfad angegeben werden
# (enthält lib/modules/<release>). KVM wird genutzt, wenn verfügbar.
set -eu

TBS_MODULES="si2183 si2157 av201x dvb_usb_tbs5580"
TBS_FIRMWARE="dvb-usb-id5580.fw dvb-demod-si2183-b60-01.fw"
MODE=run
USB=0
KEEP=0
KERNEL=""
RELEASE="$(uname -r)"
MODULE_ROOT=/
CMDLINE=""
RUN_TIMEOUT=180

fail() {
    echo "$1" >&2
    exit 1
}

for argument in "$@"; do
    case "$argument" in
        --check) MODE=check ;;
        --print) MODE=print ;;
        --usb) USB=1 ;;
        --keep) KEEP=1 ;;
        --timeout=*) RUN_TIMEOUT="${argument#*=}" ;;
        --release=*) RELEASE="${argument#*=}" ;;
        --kernel=*) KERNEL="${argument#*=}" ;;
        --module-root=*) MODULE_ROOT="${argument#*=}" ;;
        --cmdline=*) CMDLINE="${argument#*=}" ;;
        --disk=*|--bus=*|--initrd=*|--boot-timeout=*)
            fail "$argument entfällt. Der Gast startet ohne Datenträger und erhält ein eigenes RAM-Abbild."
            ;;
        -h|--help)
            awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
            exit 0
            ;;
        *) fail "Unbekannte Option: $argument" ;;
    esac
done

case "$RELEASE" in
    ''|*[!0-9A-Za-z._+-]*) fail "Ungültige Kernelversion: $RELEASE" ;;
esac
case "$RUN_TIMEOUT" in
    ''|*[!0-9]*) fail "--timeout erwartet eine positive Anzahl Sekunden." ;;
esac
[ "$RUN_TIMEOUT" -gt 0 ] || fail "--timeout muss größer als null sein."

for tool in qemu-system-x86_64 busybox kmod modprobe modinfo depmod ldd cpio timeout; do
    command -v "$tool" >/dev/null 2>&1 ||
        fail "$tool fehlt. Unter Ubuntu/Debian: apt install qemu-system-x86 busybox-static kmod cpio"
done
KERNEL="${KERNEL:-/boot/vmlinuz-$RELEASE}"
[ -r "$KERNEL" ] || fail "Kernel nicht lesbar: $KERNEL. Bei Bedarf sudo verwenden."
MODULE_ROOT="$(cd "$MODULE_ROOT" && pwd -P)" || fail "Modulwurzel nicht zugänglich."
MODULES_DIR="${MODULE_ROOT%/}/lib/modules/$RELEASE"
[ -r "$MODULES_DIR/modules.dep.bin" ] ||
    fail "Modulindex fehlt: $MODULES_DIR/modules.dep.bin. Kernel und Modulbaum prüfen."

accel=tcg
cpu=max
if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then
    accel=kvm
    cpu=host
fi
printf 'SAT-Viewer: Kernel %s, QEMU (%s), RAM-Gast ohne Host-Datenträger\n' "$RELEASE" "$accel"

modules="$TBS_MODULES"
if [ "$USB" = 1 ]; then
    command -v lsusb >/dev/null 2>&1 || fail "lsusb fehlt (Paket usbutils)."
    lsusb -d 734c:5580 >/dev/null 2>&1 || fail "TBS5580 (734c:5580) ist am USB-Bus nicht sichtbar."
    modules="xhci_pci $modules"
fi

# --show-depends only reads the module indexes. No host modprobe load is used.
dependencies="$(
    for module in $modules; do
        modprobe -C /dev/null -d "$MODULE_ROOT" -S "$RELEASE" --ignore-install --show-depends "$module" ||
            { echo "Modul $module oder eine seiner Abhängigkeiten fehlt für $RELEASE." >&2; exit 1; }
    done
)" || exit 1

find_firmware() {
    for directory in "updates/$RELEASE" updates "$RELEASE" ""; do
        relative="${directory:+$directory/}$1"
        for suffix in "" .xz .zst; do
            file="/lib/firmware/$relative$suffix"
            if [ -r "$file" ]; then
                printf '%s\n' "$file"
                return 0
            fi
        done
    done
    return 1
}

if [ "$USB" = 1 ]; then
    for firmware in $TBS_FIRMWARE; do
        find_firmware "$firmware" >/dev/null || fail "TBS-Firmware fehlt: $firmware"
    done
fi
[ "$MODE" != check ] || { echo "Voraussetzungen erfüllt."; exit 0; }

# Build the argument list without a shell split of paths or the kernel command line.
set -- qemu-system-x86_64 -no-user-config -nodefaults -accel "$accel" -cpu "$cpu" -smp 2 -m 1024 \
    -kernel "$KERNEL" -display none -serial stdio -monitor none -no-reboot -nic none \
    -append "${CMDLINE:+$CMDLINE }console=ttyS0,115200 rdinit=/init panic=1"
if [ "$USB" = 1 ]; then
    set -- "$@" -device qemu-xhci -device usb-host,vendorid=0x734c,productid=0x5580
fi
if [ "$MODE" = print ]; then
    printf 'QEMU-Argumente (eines pro Zeile):\n'
    printf '  %s\n' "$@" -initrd '<erzeugtes RAM-Abbild>'
    exit 0
fi

run_dir="$(mktemp -d "${TMPDIR:-/var/tmp}/satviewer-vm.XXXXXXXX")"
stage="$run_dir/root"
initrd="$run_dir/initramfs.cpio"
log="$run_dir/vm.log"
cleanup() {
    rm -rf -- "$stage"
    rm -f -- "$run_dir/serial"
    if [ "$KEEP" = 0 ]; then
        rm -f -- "$initrd"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -p "$stage/bin" "$stage/dev" "$stage/proc" "$stage/sys" "$stage/lib/modules/$RELEASE" "$stage/lib/firmware"
copy_file() {
    mkdir -p "$(dirname "$stage$2")"
    cp -L -- "$1" "$stage$2"
}

copy_program() {
    program="$(command -v "$1")"
    copy_file "$program" "/bin/$1"
    if ! libraries="$(LC_ALL=C ldd "$program" 2>&1)"; then
        case "$libraries" in
            *"not a dynamic executable"*|*"statically linked"*) return 0 ;;
            *) fail "Bibliotheken für $1 konnten nicht gelesen werden: $libraries" ;;
        esac
    fi
    if printf '%s\n' "$libraries" | grep -q 'not found'; then
        fail "Die Bibliotheken für $1 sind unvollständig: $libraries"
    fi
    printf '%s\n' "$libraries" |
        awk '$2 == "=>" && $3 ~ /^\// { print $3 } $1 ~ /^\// { print $1 }' |
        while IFS= read -r library; do
            copy_file "$library" "$library"
        done
}
copy_program busybox
copy_program kmod
ln -s kmod "$stage/bin/modprobe"
for applet in sh mount dmesg ls sleep uname poweroff; do
    ln -s busybox "$stage/bin/$applet"
done

for index in modules.builtin modules.builtin.modinfo modules.order; do
    if [ -r "$MODULES_DIR/$index" ]; then
        copy_file "$MODULES_DIR/$index" "/lib/modules/$RELEASE/$index"
    fi
done

printf '%s\n' "$dependencies" | sed -n '/^insmod /{s/^insmod //;s/[[:blank:]]*$//;p;}' | sort -u |
    while IFS= read -r module_file; do
        relative="${module_file#*/lib/modules/$RELEASE/}"
        [ "$relative" != "$module_file" ] || fail "Unerwarteter Modulpfad: $module_file"
        copy_file "$module_file" "/lib/modules/$RELEASE/$relative"
        if [ "$USB" = 1 ]; then
            modinfo -F firmware "$module_file" |
                while IFS= read -r firmware; do
                    if source_file="$(find_firmware "$firmware")"; then
                        copy_file "$source_file" "$source_file"
                    fi
                done
        fi
    done
if [ "$USB" = 1 ]; then
    for firmware in $TBS_FIRMWARE; do
        source_file="$(find_firmware "$firmware")"
        copy_file "$source_file" "$source_file"
    done
fi
depmod -b "$stage" "$RELEASE"
[ -r "$stage/lib/modules/$RELEASE/modules.dep.bin" ] || fail "Modulindex für den Gast konnte nicht erzeugt werden."

{
    printf '#!/bin/sh\nexpected_release=%s\nmodules="%s"\nusb=%s\n' "$RELEASE" "$modules" "$USB"
    cat <<'GUEST'
export PATH=/bin
report() {
    printf '\nSATVIEWER-VM: %s\n' "$*"
}

test_modules() {
    mount -t devtmpfs devtmpfs /dev || return 1
    exec </dev/console >/dev/console 2>&1
    report start
    mount -t proc proc /proc && mount -t sysfs sysfs /sys || return 1
    dmesg -n 1
    if [ "$(uname -r)" != "$expected_release" ]; then
        report "kernel-mismatch $(uname -r)"
        return 1
    fi

    for module in $modules; do
        report "loading $module"
        if modprobe "$module"; then
            report "module $module ok"
        else
            report "module $module fehler"
            return 1
        fi
    done

    if [ "$usb" = 1 ]; then
        attempts=0
        while [ "$attempts" -lt 15 ] && [ ! -c /dev/dvb/adapter0/frontend0 ]; do
            sleep 1
            attempts=$((attempts + 1))
        done
        if [ ! -c /dev/dvb/adapter0/frontend0 ]; then
            report adapter-missing
            return 1
        fi
        ls -l /dev/dvb/adapter0/
        report adapter-present
    fi
}

if test_modules; then
    report passed
else
    report failed
fi
dmesg
poweroff -f
GUEST
} > "$stage/init"
chmod +x "$stage/init"
(cd "$stage" && find . -print0 | cpio --null -o -H newc --quiet) > "$initrd"
rm -rf -- "$stage"

echo "VM startet (max. ${RUN_TIMEOUT}s). Protokoll: $log"
mkfifo "$run_dir/serial"
tee "$log" < "$run_dir/serial" &
logger_pid=$!
vm_status=0
timeout -k 5 "$RUN_TIMEOUT" "$@" -initrd "$initrd" > "$run_dir/serial" 2>&1 || vm_status=$?
wait "$logger_pid"

records="$(tr -d '\r' < "$log" | sed -n 's/^SATVIEWER-VM: //p')"
echo
echo "Ergebnis der Ladeleiter:"
results="$(printf '%s\n' "$records" | sed -n 's/^module //p')"
printf '%s\n' "${results:-  keine Ladeergebnisse im Mitschnitt}"
echo "Protokoll: $log"
if [ "$KEEP" = 1 ]; then
    echo "RAM-Abbild: $initrd"
fi

if grep -qiE '(^|[^[:alnum:]_])(Call Trace:|kernel panic|BUG:|Oops:)' "$log"; then
    fail "Kernel-Fehler im Gast. Der Mitschnitt enthält den Zeitpunkt und den letzten Ladeschritt."
fi
case "$vm_status" in
    0) : ;;
    124|137) fail "Zeitlimit der VM erreicht. Der Mitschnitt zeigt den letzten Ladeschritt." ;;
    *) fail "QEMU endete mit Status $vm_status. Details stehen im Mitschnitt." ;;
esac
if printf '%s\n' "$records" | grep -qx "adapter-missing"; then
    fail "Module geladen, aber im Gast ist kein DVB-Frontend erschienen."
fi
if ! printf '%s\n' "$records" | grep -qx "passed"; then
    fail "Der Gast hat die Prüfung nicht erfolgreich beendet. Details stehen im Mitschnitt."
fi
if [ "$USB" = 1 ]; then
    echo "DVB-Gerät im Gast: /dev/dvb/adapter0/frontend0"
else
    echo "Alle Module im Gast geladen. USB-Durchreichung war deaktiviert."
fi
