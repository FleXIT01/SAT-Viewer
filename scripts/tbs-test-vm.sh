#!/bin/sh
# SAT-Viewer – TBS5580 in einer Wegwerf-VM testen
#
# Der Gast startet aus einem eigenen RAM-Abbild ohne Host-Datenträger.
# Der Host liest Kernel, Module und Firmware. Module lädt nur der Gast.
#
# Aufruf:
#   sudo ./scripts/tbs-test-vm.sh --setup --usb  # Werkzeuge vorbereiten, beide VM-Tests starten
#   ./scripts/tbs-test-vm.sh --check     # Voraussetzungen prüfen
#   ./scripts/tbs-test-vm.sh --print     # geplanten VM-Aufruf anzeigen
#   ./scripts/tbs-test-vm.sh             # Module im Gast ohne USB laden
#   sudo ./scripts/tbs-test-vm.sh --usb  # Box an den Gast durchreichen
#   ./scripts/tbs-test-vm.sh --keep      # RAM-Abbild und Protokoll behalten
#
# Für einen anderen Kernel: --release=... --kernel=/boot/...
# Dessen Modulbaum kann mit --module-root=/pfad angegeben werden
# (enthält lib/modules/<release>). Nur --kvm aktiviert KVM.
set -eu

TBS_MODULES="si2183 si2157 av201x dvb_usb dvb_usb_tbs5580"
TBS_DVB_USB_ABI="tbs-2ce787de-paired-v1"
TBS_FIRMWARE="dvb-usb-id5580.fw dvb-demod-si2183-b60-01.fw"
MODE=run
SETUP=0
USB=0
KEEP=0
KERNEL=""
RELEASE="$(uname -r)"
MODULE_ROOT=/
FIRMWARE_ROOT=""
CMDLINE=""
RUN_TIMEOUT=180
APT_UPDATED=0
KVM=0

fail() {
    echo "$1" >&2
    exit 1
}

for argument in "$@"; do
    case "$argument" in
        --check) MODE=check ;;
        --print) MODE=print ;;
        --setup) SETUP=1 ;;
        --usb) USB=1 ;;
        --keep) KEEP=1 ;;
        --kvm) KVM=1 ;;
        --timeout=*) RUN_TIMEOUT="${argument#*=}" ;;
        --release=*) RELEASE="${argument#*=}" ;;
        --kernel=*) KERNEL="${argument#*=}" ;;
        --module-root=*) MODULE_ROOT="${argument#*=}" ;;
        --firmware-root=*) FIRMWARE_ROOT="${argument#*=}" ;;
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

find_firmware() {
    if [ -n "$FIRMWARE_ROOT" ]; then
        for suffix in "" .xz .zst; do
            file="$FIRMWARE_ROOT/$1$suffix"
            if [ -r "$file" ]; then
                printf '%s\n' "$file"
                return 0
            fi
        done
    fi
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

install_packages() {
    [ "$#" -gt 0 ] || return 0
    command -v apt-get >/dev/null 2>&1 || fail "Für die automatische Paketinstallation ist APT erforderlich."
    [ "$(id -u)" = 0 ] || fail "Fehlende Pakete: $*. Starte den Setup-Befehl mit sudo."
    echo "Installiere fehlende Pakete: $*"
    if [ "$APT_UPDATED" = 0 ]; then
        apt-get update
        APT_UPDATED=1
    fi
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-remove "$@"
}

paired_dvb_modules() {
    for module in dvb_usb dvb_usb_tbs5580; do
        abi="$(modinfo -b "$MODULE_ROOT" -k "$RELEASE" -F satviewer_dvb_usb_abi "$module" 2>/dev/null)" ||
            return 1
        [ "$abi" = "$TBS_DVB_USB_ABI" ] || return 1
    done
}

setup_and_test() {
    [ "$MODE" = run ] || fail "--setup startet VM-Tests und lässt sich nicht mit --check oder --print kombinieren."
    echo "SAT-Viewer: Voraussetzungen einrichten und TBS5580 im RAM-Gast testen."
    [ -r "$KERNEL" ] || fail "Kernel nicht lesbar: $KERNEL. Bei Bedarf sudo verwenden."

    set --
    command -v qemu-system-x86_64 >/dev/null 2>&1 || set -- "$@" qemu-system-x86
    command -v busybox >/dev/null 2>&1 || set -- "$@" busybox-static
    for tool in kmod modprobe modinfo depmod; do
        if ! command -v "$tool" >/dev/null 2>&1; then
            set -- "$@" kmod
            break
        fi
    done
    command -v cpio >/dev/null 2>&1 || set -- "$@" cpio
    command -v ldd >/dev/null 2>&1 || set -- "$@" libc-bin
    command -v python3 >/dev/null 2>&1 || set -- "$@" python3
    if [ "$USB" = 1 ]; then
        command -v lsusb >/dev/null 2>&1 || set -- "$@" usbutils
        for firmware in $TBS_FIRMWARE; do
            if ! find_firmware "$firmware" >/dev/null; then
                command -v curl >/dev/null 2>&1 || set -- "$@" curl
                break
            fi
        done
    fi
    install_packages "$@"

    setup_dir="$(mktemp -d "${TMPDIR:-/var/tmp}/satviewer-setup.XXXXXXXX")"
    trap 'rm -rf -- "$setup_dir"' EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM

    if [ ! -r "$MODULES_DIR/modules.dep.bin" ]; then
        [ -d "$MODULES_DIR" ] || fail "Kein Modulbaum für $RELEASE: $MODULES_DIR"
        mkdir -p "$setup_dir/modules/lib/modules"
        cp -a --reflink=auto -- "$MODULES_DIR" "$setup_dir/modules/lib/modules/"
        MODULE_ROOT="$setup_dir/modules"
        depmod -b "$MODULE_ROOT" "$RELEASE"
    fi

    build_needed=0
    if ! paired_dvb_modules; then
        build_needed=1
    fi
    for module in $TBS_MODULES; do
        if ! modinfo -b "$MODULE_ROOT" -k "$RELEASE" "$module" >/dev/null 2>&1; then
            build_needed=1
            break
        fi
    done
    if [ "$build_needed" = 1 ]; then
        if [ "$(modinfo -b "$MODULE_ROOT" -k "$RELEASE" -F filename dvb_usb 2>/dev/null || true)" = "(builtin)" ]; then
            fail "Der Gastkernel enthält DVB-USB fest eingebaut. Der VM-Test braucht einen modularen DVB-USB-Kern."
        fi
        set --
        if ! command -v cc >/dev/null 2>&1 || ! command -v make >/dev/null 2>&1; then
            set -- "$@" build-essential
        fi
        for tool in patch git pahole; do
            command -v "$tool" >/dev/null 2>&1 || set -- "$@" "$tool"
        done
        if [ ! -r "$MODULES_DIR/build/Makefile" ]; then
            set -- "$@" "linux-headers-$RELEASE"
        fi
        install_packages "$@"
        echo "Baue den TBS5580-Treiber und seinen DVB-USB-Kern gemeinsam für $RELEASE."
        driver="$(dirname "$0")/tbs-driver.sh"
        sh "$driver" --build-only="$setup_dir/build" --module-root="$MODULE_ROOT" \
            --release="$RELEASE" --kernel-build="$MODULES_DIR/build"
        if [ "$MODULE_ROOT" != "$setup_dir/modules" ]; then
            mkdir -p "$setup_dir/modules/lib/modules"
            cp -a --reflink=auto -- "$MODULES_DIR" "$setup_dir/modules/lib/modules/"
            MODULE_ROOT="$setup_dir/modules"
        fi
        module_updates="$MODULE_ROOT/lib/modules/$RELEASE/updates/satviewer-tbs"
        mkdir -p "$module_updates"
        cp -- "$setup_dir/build/modules/"*.ko "$module_updates/"
        depmod -C /dev/null -b "$MODULE_ROOT" "$RELEASE"
        paired_dvb_modules || fail "Der private Modulindex wählt das zusammengehörige TBS-Modulpaar nicht aus."
    fi

    if [ "$USB" = 1 ]; then
        # LibreELEC's published DVB firmware, pinned by revision and SHA-256.
        mkdir -p "$setup_dir/firmware"
        for firmware in $TBS_FIRMWARE; do
            if existing="$(find_firmware "$firmware")"; then
                suffix="${existing##*/$firmware}"
                cp -L -- "$existing" "$setup_dir/firmware/$firmware$suffix"
                continue
            fi
            case "$firmware" in
                dvb-usb-id5580.fw) checksum=259006ba32c7562e58d0fd947232f52d64774939f56423f03e784d2d3209ef2a ;;
                dvb-demod-si2183-b60-01.fw) checksum=8a0b46cb367e91ae78b10bdb171acbb02c9f8704eb5e5619cd5314715e67b0a8 ;;
            esac
            echo "Lade Firmware für das RAM-Abbild: $firmware"
            curl --fail --silent --show-error --location --proto '=https' --retry 2 \
                "https://raw.githubusercontent.com/LibreELEC/dvb-firmware/90261ae2934329f6ca84dd6c72d10d0777bf4b0e/firmware/$firmware" \
                -o "$setup_dir/firmware/$firmware"
            (cd "$setup_dir/firmware" && printf '%s  %s\n' "$checksum" "$firmware" | sha256sum -c -)
        done
        FIRMWARE_ROOT="$setup_dir/firmware"
    fi

    set -- --kernel="$KERNEL" --release="$RELEASE" --module-root="$MODULE_ROOT" --timeout="$RUN_TIMEOUT"
    if [ "$KEEP" = 1 ]; then
        set -- "$@" --keep
    fi
    if [ "$KVM" = 1 ]; then
        set -- "$@" --kvm
    fi
    if [ -n "$CMDLINE" ]; then
        set -- "$@" --cmdline="$CMDLINE"
    fi
    if [ -n "$FIRMWARE_ROOT" ]; then
        set -- "$@" --firmware-root="$FIRMWARE_ROOT"
    fi
    echo "Starte VM-Test ohne USB."
    sh "$0" "$@"
    if [ "$USB" = 1 ]; then
        echo "Starte VM-Test mit TBS5580 per USB."
        sh "$0" "$@" --usb
    fi
}

KERNEL="${KERNEL:-/boot/vmlinuz-$RELEASE}"
MODULE_ROOT="$(cd "$MODULE_ROOT" && pwd -P)" || fail "Modulwurzel nicht zugänglich."
MODULES_DIR="${MODULE_ROOT%/}/lib/modules/$RELEASE"
runner="$(dirname "$0")/tbs-vm-runner.py"
[ -r "$runner" ] || fail "VM-Starthilfe fehlt: $runner"
if [ "$SETUP" = 1 ]; then
    setup_and_test
    exit 0
fi

for tool in qemu-system-x86_64 busybox kmod modprobe modinfo depmod ldd cpio python3; do
    command -v "$tool" >/dev/null 2>&1 ||
        fail "$tool fehlt. Unter Ubuntu/Debian richtet sudo $0 --setup die Werkzeuge ein."
done
applets="$(busybox --list)"
for applet in sh mount dmesg ls sleep uname poweroff; do
    printf '%s\n' "$applets" | grep -qx "$applet" ||
        fail "Diese BusyBox enthält $applet nicht. Für den RAM-Gast wird busybox-static benötigt."
done
[ -r "$KERNEL" ] || fail "Kernel nicht lesbar: $KERNEL. Bei Bedarf sudo verwenden."
[ -r "$MODULES_DIR/modules.dep.bin" ] ||
    fail "Modulindex fehlt: $MODULES_DIR/modules.dep.bin. Kernel und Modulbaum prüfen."
paired_dvb_modules ||
    fail "Der TBS-Treiber und der DVB-USB-Kern stammen nicht aus demselben geprüften Build. Starte den VM-Test mit --setup."

accel=tcg
cpu=max
if [ "$KVM" = 1 ]; then
    [ -r /dev/kvm ] && [ -w /dev/kvm ] || fail "--kvm erfordert Zugriff auf /dev/kvm."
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

if [ "$USB" = 1 ]; then
    for firmware in $TBS_FIRMWARE; do
        find_firmware "$firmware" >/dev/null || fail "TBS-Firmware fehlt: $firmware"
    done
fi
[ "$MODE" != check ] || { echo "Voraussetzungen erfüllt."; exit 0; }

# Build the argument list without a shell split of paths or the kernel command line.
set -- qemu-system-x86_64 -no-user-config -nodefaults -accel "$accel" -cpu "$cpu" -smp 2 -m 1024 \
    -kernel "$KERNEL" -display none -serial stdio -monitor none -no-reboot -nic none \
    -append "${CMDLINE:+$CMDLINE }console=ttyS0,115200 rdinit=/init oops=panic panic=1"
if [ "$USB" = 1 ]; then
    set -- "$@" -device qemu-xhci,id=sat-usb
fi
if [ "$MODE" = print ]; then
    printf 'QEMU-Argumente (eines pro Zeile):\n'
    printf '  %s\n' "$@" -initrd '<erzeugtes RAM-Abbild>'
    if [ "$USB" = 1 ]; then
        echo 'Die TBS5580 wird nach dem Gaststart über QMP angehängt.'
    fi
    exit 0
fi

run_dir="$(mktemp -d "${TMPDIR:-/var/tmp}/satviewer-vm.XXXXXXXX")"
stage="$run_dir/root"
initrd="$run_dir/initramfs.cpio"
log="$run_dir/vm.log"
cleanup() {
    rm -rf -- "$stage"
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

copy_firmware() {
    firmware_name="$1"
    if source_file="$(find_firmware "$firmware_name")"; then
        suffix="${source_file##*/$firmware_name}"
        copy_file "$source_file" "/lib/firmware/$firmware_name$suffix"
    fi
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
                    copy_firmware "$firmware"
                done
        fi
    done
if [ "$USB" = 1 ]; then
    for firmware in $TBS_FIRMWARE; do
        copy_firmware "$firmware"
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
        report usb-ready
        attempts=0
        # The TBS driver registers terrestrial reception first and satellite second.
        while [ "$attempts" -lt 15 ] && [ ! -c /dev/dvb/adapter0/frontend1 ]; do
            sleep 1
            attempts=$((attempts + 1))
        done
        if [ ! -c /dev/dvb/adapter0/frontend1 ]; then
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

echo "VM startet (max. ${RUN_TIMEOUT}s insgesamt, höchstens 30s ohne Fortschritt). Protokoll: $log"
set -- "$log" "$RUN_TIMEOUT" "$@" -initrd "$initrd"
if [ "$USB" = 1 ]; then
    set -- --usb "$@"
fi
vm_status=0
python3 "$runner" "$@" || vm_status=$?
[ -f "$log" ] || exit "$vm_status"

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
    124|125|130) exit "$vm_status" ;;
    *) fail "QEMU endete mit Status $vm_status. Details stehen im Mitschnitt." ;;
esac
if printf '%s\n' "$records" | grep -qx "adapter-missing"; then
    fail "Module geladen, aber im Gast ist kein DVB-S/S2-Frontend erschienen."
fi
if ! printf '%s\n' "$records" | grep -qx "passed"; then
    fail "Der Gast hat die Prüfung nicht erfolgreich beendet. Details stehen im Mitschnitt."
fi
if [ "$USB" = 1 ]; then
    echo "DVB-S/S2-Frontend im Gast: /dev/dvb/adapter0/frontend1"
else
    echo "Alle Module im Gast geladen. USB-Durchreichung war deaktiviert."
fi
