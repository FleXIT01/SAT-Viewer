#!/bin/sh
# SAT-Viewer – TBS5580 in einer Wegwerf-VM testen
#
# Der Gast startet aus einem eigenen RAM-Abbild ohne Host-Datenträger.
# Der Host liest Kernel, Module und Firmware. Module lädt nur der Gast.
#
# Aufruf:
#   sudo ./scripts/tbs-test-vm.sh --setup  # Werkzeuge vorbereiten und Module im Gast prüfen
#   ./scripts/tbs-test-vm.sh --host-status  # Hostzustand lesen, ohne die Box anzusprechen
#   ./scripts/tbs-test-vm.sh --check     # Voraussetzungen prüfen
#   ./scripts/tbs-test-vm.sh --check --usb-test  # Einzelgerät prüfen, ohne es zu öffnen
#   ./scripts/tbs-test-vm.sh --check --experimental-vfio=0000:03:00.0
#                                        # einen vorbereiteten USB-Controller prüfen
#   ./scripts/tbs-test-vm.sh --print     # geplanten VM-Aufruf anzeigen
#   ./scripts/tbs-test-vm.sh             # Module im Gast ohne USB laden
#   ./scripts/tbs-test-vm.sh --keep      # RAM-Abbild und Protokoll behalten
#
# Für einen anderen Kernel: --release=... --kernel=/boot/...
# Dessen Modulbaum kann mit --module-root=/pfad angegeben werden
# (enthält lib/modules/<release>). KVM wird mit --kvm oder für VFIO aktiviert.
set -eu

TBS_MODULES="si2183 si2157 av201x dvb_usb dvb_usb_tbs5580"
TBS_DVB_USB_ABI="tbs-2ce787de-paired-v4"
TBS_FIRMWARE="dvb-usb-id5580.fw dvb-demod-si2183-b60-01.fw"
MODE=run
SETUP=0
USB_TEST=0
USB_CONFIRMED=0
RECORDINGS_DIR=""
UPDATER=""
AUTOSTARTED=""
CACHE_ROOT=/var/cache/satviewer
VFIO_CONTROLLER=""
KEEP=0
KERNEL=""
RELEASE=""
MODULE_ROOT=/
FIRMWARE_ROOT=""
CMDLINE=""
RUN_TIMEOUT=180
APT_UPDATED=0
KVM=0
VIEWER=""
STATE_DIR="/var/lib/satviewer-vm"
WEB_PORT=8230

fail() {
    echo "$1" >&2
    exit 1
}

tbs_usb_paths() {
    for device in /sys/bus/usb/devices/*; do
        [ -r "$device/idVendor" ] && [ -r "$device/idProduct" ] || continue
        if [ "$(cat "$device/idVendor")" = 734c ] && [ "$(cat "$device/idProduct")" = 5580 ]; then
            printf '%s\n' "$device"
        fi
    done
}

tbs_usb_interfaces() {
    for device in $(tbs_usb_paths); do
        for interface in "$device":*; do
            [ -L "$interface/driver" ] || continue
            printf '%s %s\n' "${interface##*/}" "$(basename "$(readlink "$interface/driver")")"
        done
    done
}

check_usb_device() {
    [ ! -d /sys/module/dvb_usb_tbs5580 ] || fail "TBS5580-Treiber im Host geladen."
    devices="$(tbs_usb_paths)"
    [ -n "$devices" ] || fail "Keine TBS5580 (734c:5580) erkannt."
    [ -d "$devices" ] || fail "Mehrere TBS5580 erkannt. Nur eine Box anschließen."
    [ -z "$(tbs_usb_interfaces)" ] || fail "Eine USB-Schnittstelle der TBS5580 ist bereits belegt."
    command -v modinfo >/dev/null 2>&1 || fail "modinfo fehlt. Die Host-Sperre kann nicht geprüft werden."
    if modinfo -F filename dvb_usb_tbs5580 >/dev/null 2>&1; then
        modprobe --showconfig | awk '$1 == "blacklist" && $2 == "dvb_usb_tbs5580" { found = 1 } END { exit !found }' ||
            fail "Der Host-Treiber hat keine Autoload-Sperre."
    fi
    bus="$(cat "$devices/busnum")"
    address="$(cat "$devices/devnum")"
    node="$(printf '/dev/bus/usb/%03d/%03d' "$bus" "$address")"
    [ -c "$node" ] || fail "USB-Gerät fehlt: $node"
    printf '%s\n' "$node"
}

host_status() {
    printf 'Host-Kernel: %s\n' "$(uname -r)"
    if [ -d /sys/module/dvb_usb_tbs5580 ]; then
        echo "TBS5580-Modul im Host-Kernel: geladen"
    else
        echo "TBS5580-Modul im Host-Kernel: nicht geladen"
    fi
    devices="$(tbs_usb_paths)"
    if [ -n "$devices" ]; then
        printf 'Erkannte TBS5580: %s\n' "$devices"
        interfaces="$(tbs_usb_interfaces)"
        printf 'Gebundene USB-Schnittstellen: %s\n' "${interfaces:-keine}"
    else
        echo "Keine TBS5580 in der USB-Geräteliste."
    fi
}

for argument in "$@"; do
    case "$argument" in
        --check) MODE=check ;;
        --print) MODE=print ;;
        --setup) SETUP=1 ;;
        --usb-test) USB_TEST=1 ;;
        # The caller already asked the user to hand the box to the guest.
        --usb-confirmed) USB_TEST=1; USB_CONFIRMED=1 ;;
        --usb|--experimental-usb)
            fail "Physische USB-Durchreichung nach einem Host-Stillstand ausgesetzt. Der Test ohne USB bleibt verfügbar." ;;
        --experimental-vfio=*) VFIO_CONTROLLER="${argument#*=}"; [ -n "$VFIO_CONTROLLER" ] || fail "PCI-Adresse fehlt." ;;
        --host-status) MODE=host-status ;;
        --keep) KEEP=1 ;;
        --kvm) KVM=1 ;;
        --viewer=*) VIEWER="${argument#*=}" ;;
        --state-dir=*) STATE_DIR="${argument#*=}" ;;
        # The caller loads a new version when this script exits with status 10.
        --updater) UPDATER=1 ;;
        # Runs as a service, which cannot load a new version.
        --autostarted) AUTOSTARTED=1 ;;
        --recordings-dir=*) RECORDINGS_DIR="${argument#*=}" ;;
        --web-port=*) WEB_PORT="${argument#*=}" ;;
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

if [ "$MODE" = host-status ]; then
    [ "$#" -eq 1 ] || fail "--host-status ist eine eigenständige Prüfung."
    host_status
    exit 0
fi

check_controller() {
    python3 "$(dirname "$0")/tbs-vfio-check.py" "$VFIO_CONTROLLER"
}

if [ -n "$VFIO_CONTROLLER" ]; then
    [ "$USB_TEST" = 0 ] || fail "USB-Einzelgerät und VFIO schließen sich aus."
    check_controller
    KVM=1
fi

case "$RUN_TIMEOUT" in
    ''|*[!0-9]*) fail "--timeout erwartet eine positive Anzahl Sekunden." ;;
esac
[ "$RUN_TIMEOUT" -gt 0 ] || fail "--timeout muss größer als null sein."
if [ -n "$VIEWER" ]; then
    [ -x "$VIEWER" ] || fail "satviewd ist nicht ausführbar: $VIEWER"
    case "$WEB_PORT" in
        ''|*[!0-9]*) fail "--web-port erwartet eine Portnummer." ;;
    esac
    [ "$WEB_PORT" -gt 0 ] && [ "$WEB_PORT" -le 65535 ] || fail "Ungültiger Web-Port: $WEB_PORT"
fi

has_tuner=0
if [ "$USB_TEST" = 1 ]; then
    usb_node="$(check_usb_device)"
    echo "TBS5580: $usb_node, keine gebundene Schnittstelle."
    if [ "$MODE" = check ] && [ "$SETUP" = 0 ]; then
        echo "USB-Vorprüfung abgeschlossen. Kein Zugriff auf die Box."
        exit 0
    fi
    if [ "$MODE" = run ]; then
        [ "$USB_CONFIRMED" = 1 ] || [ -t 0 ] || fail "Der USB-Test benötigt ein interaktives Terminal."
        [ -r "$usb_node" ] && [ -w "$usb_node" ] || fail "Für den USB-Test fehlt Zugriff auf $usb_node."
    fi
fi
if [ -n "$VFIO_CONTROLLER" ] || [ "$USB_TEST" = 1 ]; then
    has_tuner=1
fi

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
    if [ "$has_tuner" = 1 ]; then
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
    trap 'exit 129' HUP

    if [ ! -r "$MODULES_DIR/modules.dep.bin" ]; then
        [ -d "$MODULES_DIR" ] || fail "Kein Modulbaum für $RELEASE: $MODULES_DIR"
        mkdir -p "$setup_dir/modules/lib/modules"
        cp -a --reflink=auto -- "$MODULES_DIR" "$setup_dir/modules/lib/modules/"
        MODULE_ROOT="$setup_dir/modules"
        depmod -b "$MODULE_ROOT" "$RELEASE"
    fi

    driver="$(dirname "$0")/tbs-driver.sh"
    # Any change of the kernel file or the scripts leads to a new build and test.
    fingerprint="$({ sha256sum < "$KERNEL"; cat "$driver" "$0" "$runner"; } | sha256sum | cut -c1-16)"
    cache="$CACHE_ROOT/$RELEASE-$fingerprint"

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
        if [ ! -f "$cache/complete" ]; then
            echo "Baue den TBS5580-Treiber und seinen DVB-USB-Kern gemeinsam für $RELEASE."
            sh "$driver" --build-only="$setup_dir/build" --module-root="$MODULE_ROOT" \
                --release="$RELEASE" --kernel-build="$MODULES_DIR/build"
            rm -rf -- "$cache"
            (umask 022; mkdir -p -- "$cache"; cp -- "$setup_dir/build/modules/"*.ko "$cache/"; touch "$cache/complete")
        fi
        if [ "$MODULE_ROOT" != "$setup_dir/modules" ]; then
            mkdir -p "$setup_dir/modules/lib/modules"
            cp -a --reflink=auto -- "$MODULES_DIR" "$setup_dir/modules/lib/modules/"
            MODULE_ROOT="$setup_dir/modules"
        fi
        module_updates="$MODULE_ROOT/lib/modules/$RELEASE/updates/satviewer-tbs"
        mkdir -p "$module_updates"
        cp -- "$cache/"*.ko "$module_updates/"
        # A host may already have an older TBS module in extra/ or a stock
        # DVB-USB core in kernel/. Prefer the freshly built guest modules.
        printf 'search updates/satviewer-tbs updates built-in\n' > "$setup_dir/depmod.conf"
        depmod -C "$setup_dir/depmod.conf" -b "$MODULE_ROOT" "$RELEASE"
        paired_dvb_modules || fail "Der private Modulindex wählt das zusammengehörige TBS-Modulpaar nicht aus."
    fi

    if [ "$has_tuner" = 1 ]; then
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
    # The same kernel, scripts and drivers passed this test before.
    if [ -f "$cache/tested" ]; then
        echo "Treiber und Kernel sind bereits ohne USB geprüft."
    else
        echo "Starte VM-Test ohne USB."
        sh "$0" "$@"
        if [ -d "$cache" ]; then
            touch "$cache/tested"
        fi
    fi
    if [ -n "$VIEWER" ]; then
        set -- "$@" --viewer="$VIEWER" --state-dir="$STATE_DIR" --web-port="$WEB_PORT"
        if [ -n "$RECORDINGS_DIR" ]; then
            set -- "$@" --recordings-dir="$RECORDINGS_DIR"
        fi
        [ -z "$UPDATER" ] || set -- "$@" --updater
        [ -z "$AUTOSTARTED" ] || set -- "$@" --autostarted
    fi
    if [ -n "$VFIO_CONTROLLER" ]; then
        sh "$0" "$@" --experimental-vfio="$VFIO_CONTROLLER"
    elif [ "$USB_TEST" = 1 ]; then
        usb_option=--usb-test
        [ "$USB_CONFIRMED" = 0 ] || usb_option=--usb-confirmed
        sh "$0" "$@" "$usb_option"
    elif [ -n "$VIEWER" ]; then
        sh "$0" "$@"
    fi
}

# The driver needs Linux 6.8. Kernels for WSL and cloud machines lack an image
# or the DVB modules.
usable_release() {
    printf '6.8\n%s\n' "$1" | sort -V -C || return 1
    [ -e "/boot/vmlinuz-$1" ] || return 1
    ! command -v modinfo >/dev/null 2>&1 || modinfo -k "$1" -F filename dvb_usb >/dev/null 2>&1
}

# Prints the newest installed kernel that the guest can boot.
installed_release() {
    for image in /boot/vmlinuz-*-generic /boot/vmlinuz-*-amd64; do
        usable_release "${image#/boot/vmlinuz-}" || continue
        printf '%s\n' "${image#/boot/vmlinuz-}"
    done | sort -V | tail -n 1
}

# The package linux-image-generic would also install hundreds of megabytes of
# firmware. The packages it refers to are enough for the guest.
install_guest_kernel() {
    command -v apt-get >/dev/null 2>&1 || fail "Kein Kernel für den Gast in /boot gefunden."
    [ "$(id -u)" = 0 ] || fail "Für den Gast fehlt ein Kernel. Starte den Setup-Befehl mit sudo."
    apt-get update
    APT_UPDATED=1
    for package in linux-image-generic linux-image-amd64; do
        version="$(apt-cache depends "$package" 2>/dev/null |
            sed -n 's/^ *Depends: linux-image-\([0-9].*\)$/\1/p' | head -n 1)"
        [ -z "$version" ] || break
    done
    [ -n "$version" ] || fail "Die Paketquellen enthalten keinen passenden Kernel."
    set -- "linux-image-$version" "linux-headers-$version"
    # Ubuntu ships the DVB modules separately.
    if apt-cache show "linux-modules-extra-$version" >/dev/null 2>&1; then
        set -- "$@" "linux-modules-extra-$version"
    fi
    install_packages "$@"
}

if [ -z "$RELEASE" ]; then
    RELEASE="$(uname -r)"
    if [ -z "$KERNEL" ] && ! usable_release "$RELEASE"; then
        found="$(installed_release)"
        if [ -z "$found" ]; then
            # On a normal PC, the next start would use a newly installed kernel.
            [ ! -e "/boot/vmlinuz-$RELEASE" ] ||
                fail "Der Kernel $RELEASE ist für den Treiber zu alt oder enthält keine DVB-Module. SAT-Viewer braucht Linux ab 6.8, zum Beispiel Ubuntu 24.04."
            if [ "$SETUP" = 1 ]; then
                install_guest_kernel
                found="$(installed_release)"
            fi
        fi
        RELEASE="${found:-$RELEASE}"
    fi
fi
case "$RELEASE" in
    *[!0-9A-Za-z._+-]*) fail "Ungültige Kernelversion: $RELEASE" ;;
esac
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
if [ "$has_tuner" = 1 ]; then
    modules="xhci_pci $modules"
fi
viewer_mode=0
if [ -n "$VIEWER" ]; then
    viewer_mode=1
    modules="$modules virtio_pci virtio_net 9pnet_virtio 9p"
    for applet in ip wget sync umount mkdir; do
        printf '%s\n' "$applets" | grep -qx "$applet" ||
            fail "Diese BusyBox enthält $applet nicht. Installiere busybox-static."
    done
fi

# --show-depends only reads the module indexes. No host modprobe load is used.
dependencies="$(
    for module in $modules; do
        modprobe -C /dev/null -d "$MODULE_ROOT" -S "$RELEASE" --ignore-install --show-depends "$module" ||
            { echo "Modul $module oder eine seiner Abhängigkeiten fehlt für $RELEASE." >&2; exit 1; }
    done
)" || exit 1

if [ "$has_tuner" = 1 ]; then
    for firmware in $TBS_FIRMWARE; do
        find_firmware "$firmware" >/dev/null || fail "TBS-Firmware fehlt: $firmware"
    done
fi
[ "$MODE" != check ] || { echo "Voraussetzungen erfüllt."; exit 0; }

# Build the argument list without a shell split of paths or the kernel command line.
set -- qemu-system-x86_64 -no-user-config -nodefaults -accel "$accel" -cpu "$cpu" -smp 2 -m 1024 \
    -kernel "$KERNEL" -display none -serial stdio -monitor none -no-reboot -nic none \
    -append "${CMDLINE:+$CMDLINE }console=ttyS0,115200 rdinit=/init oops=panic panic=1"
if [ -n "$VFIO_CONTROLLER" ]; then
    set -- "$@" -machine q35 -device "vfio-pci,host=$VFIO_CONTROLLER"
elif [ "$USB_TEST" = 1 ]; then
    # Matching by ID works on every port. QEMU attaches the box again after it
    # was moved to another one.
    set -- "$@" -device qemu-xhci,id=sat-usb \
        -device "usb-host,bus=sat-usb.0,vendorid=0x734c,productid=0x5580,guest-reset=off,guest-resets-all=off"
fi
if [ "$viewer_mode" = 1 ]; then
    if [ "$MODE" = run ]; then
        command -v flock >/dev/null 2>&1 || fail "flock fehlt (Paket util-linux)."
        (umask 077; mkdir -p -- "$STATE_DIR")
        STATE_DIR="$(cd "$STATE_DIR" && pwd -P)"
        [ "$STATE_DIR" != / ] || fail "Das Datenverzeichnis darf nicht das Wurzelverzeichnis sein."
        exec 9>"$STATE_DIR/.satviewer.lock"
        flock -n 9 || fail "SAT-Viewer nutzt dieses Datenverzeichnis bereits."
        # Earlier versions kept recordings where only root can read them.
        for file in "$STATE_DIR"/data/satviewer/recordings/*.ts; do
            [ -n "$RECORDINGS_DIR" ] && [ -f "$file" ] || continue
            chmod 0644 "$file"
            mv -n -- "$file" "$RECORDINGS_DIR/"
        done
    fi
    share_path="$(printf '%s\n' "$STATE_DIR" | sed 's/,/,,/g')"
    set -- "$@" \
        -netdev "user,id=sat-net,restrict=on,hostfwd=tcp:127.0.0.1:$WEB_PORT-10.0.2.15:8230" \
        -device virtio-net-pci,netdev=sat-net \
        -virtfs "local,path=$share_path,mount_tag=sat-data,security_model=mapped-xattr"
    if [ -n "$RECORDINGS_DIR" ]; then
        [ -d "$RECORDINGS_DIR" ] || fail "Aufnahmeordner fehlt: $RECORDINGS_DIR"
        # Mapped files never get special modes, and the desktop user can read them.
        # The short form -virtfs ignores fmode and dmode.
        set -- "$@" \
            -fsdev "local,id=recordings,path=$(printf '%s\n' "$RECORDINGS_DIR" | sed 's/,/,,/g'),security_model=mapped-xattr,fmode=0644,dmode=0755" \
            -device virtio-9p-pci,fsdev=recordings,mount_tag=sat-recordings
    fi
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
    if [ "$KEEP" = 0 ]; then
        rm -f -- "$initrd"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP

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
    copy_file "$program" "/bin/${2:-$1}"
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
if [ "$viewer_mode" = 1 ]; then
    copy_program "$VIEWER" satviewd
    if [ "$has_tuner" = 1 ]; then
        mkdir -p "$stage/run"
        touch "$stage/run/satviewer-tuner-guest"
    fi
    mkdir -p "$stage/state"
    for applet in ip wget sync umount mkdir; do
        ln -s busybox "$stage/bin/$applet"
    done
fi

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
        if [ "$has_tuner" = 1 ]; then
            modinfo -F firmware "$module_file" |
                while IFS= read -r firmware; do
                    copy_firmware "$firmware"
                done
        fi
    done
if [ "$has_tuner" = 1 ]; then
    for firmware in $TBS_FIRMWARE; do
        copy_firmware "$firmware"
    done
fi
depmod -b "$stage" "$RELEASE"
[ -r "$stage/lib/modules/$RELEASE/modules.dep.bin" ] || fail "Modulindex für den Gast konnte nicht erzeugt werden."

{
    printf '#!/bin/sh\nexpected_release=%s\nmodules="%s"\nhas_tuner=%s\nviewer=%s\nrecordings=%s\nupdater=%s\nautostarted=%s\n' \
        "$RELEASE" "$modules" "$has_tuner" "$viewer_mode" "${RECORDINGS_DIR:+1}" "$UPDATER" "$AUTOSTARTED"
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
        # Without the path, some BusyBox builds run their own modprobe, which
        # cannot read compressed modules.
        if /bin/modprobe "$module"; then
            report "module $module ok"
        else
            report "module $module fehler"
            return 1
        fi
    done

    if [ "$has_tuner" = 1 ]; then
        report waiting-for-adapter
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

serve_viewer() {
    report viewer-starting
    mount -t 9p -o trans=virtio,version=9p2000.L sat-data /state || return 1
    ip link set lo up && ip addr add 10.0.2.15/24 dev eth0 && ip link set eth0 up || return 1
    export XDG_CONFIG_HOME=/state/config XDG_DATA_HOME=/state/data
    [ -z "$updater" ] || export SATVIEWER_UPDATER=1
    [ -z "$autostarted" ] || export SATVIEWER_AUTOSTARTED=1
    if [ -n "$recordings" ]; then
        mkdir -p /state/data/satviewer/recordings &&
            mount -t 9p -o trans=virtio,version=9p2000.L sat-recordings /state/data/satviewer/recordings || return 1
    fi
    if [ ! -f "$XDG_CONFIG_HOME/satviewer/config.json" ]; then
        satviewd config --frontend=1 >/dev/null || return 1
    fi
    satviewd serve --bind=0.0.0.0 --port=8230 &
    viewer_pid=$!
    attempts=0
    until wget -q -T 1 -O /dev/null http://127.0.0.1:8230/ 2>/dev/null; do
        if ! kill -0 "$viewer_pid" 2>/dev/null || [ "$attempts" -ge 10 ]; then
            kill "$viewer_pid" 2>/dev/null || true
            wait "$viewer_pid" 2>/dev/null || true
            return 1
        fi
        attempts=$((attempts + 1))
        sleep 1
    done
    report viewer-ready
    (
        while IFS= read -r command; do
            if [ "$command" = stop ]; then
                : > /viewer-stopping
                kill "$viewer_pid" 2>/dev/null || true
                break
            fi
        done
    ) </dev/console &
    console_pid=$!
    # The viewer ends with status 0 when the user closes it in the browser.
    viewer_status=0
    wait "$viewer_pid" || viewer_status=$?
    kill "$console_pid" 2>/dev/null || true
    sync
    if [ -n "$recordings" ]; then
        umount /state/data/satviewer/recordings || return 1
    fi
    umount /state || return 1
    if [ "$viewer_status" = 10 ]; then
        report update-requested
        return 0
    fi
    if [ "$viewer_status" = 11 ]; then
        report restart-requested
        return 0
    fi
    [ "$viewer_status" = 0 ] || [ -f /viewer-stopping ]
}

if test_modules && { [ "$viewer" = 0 ] || serve_viewer; }; then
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
if [ "$viewer_mode" = 1 ]; then
    set -- --http-port "$WEB_PORT" "$@"
fi
if [ -n "$VFIO_CONTROLLER" ]; then
    check_controller
elif [ "$USB_TEST" = 1 ]; then
    if [ "$USB_CONFIRMED" = 0 ]; then
        echo "Der frühere Host-Stillstand ist ungeklärt. QEMU kann die Box beim Beenden zurücksetzen." >&2
        printf 'TBS5580 jetzt an die VM übergeben? Zum Start TEST eingeben: ' >&2
        read -r answer
        [ "$answer" = TEST ] || fail "USB-Test abgebrochen."
    fi
    [ "$(check_usb_device)" = "$usb_node" ] || fail "USB-Gerät hat sich geändert."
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
if [ "$has_tuner" = 1 ]; then
    echo "DVB-S/S2-Frontend im Gast: /dev/dvb/adapter0/frontend1"
else
    echo "Alle Module im Gast geladen. USB-Durchreichung war deaktiviert."
fi
if printf '%s\n' "$records" | grep -qx "update-requested"; then
    exit 10
fi
