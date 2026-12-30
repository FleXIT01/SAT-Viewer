#!/bin/sh
# SAT-Viewer – TBS5580 in einer Wegwerf-VM testen
#
# Ein Container kann das nicht leisten: Container teilen den Kernel des Hosts,
# ein modprobe darin laedt das Modul in den laufenden Kernel – ein Haenger
# trifft den echten Rechner. Eine VM hat einen eigenen Kernel; Module laden
# dort nur die VM um, und der Kernel-Log landet im Mitschnitt.
#
# Der Host wird nicht veraendert: die VM bootet den laufenden Kernel aus /boot
# mit einem QCOW2-Overlay ueber die Root-Partition. Schreibzugriffe bleiben im
# Overlay, das nach dem Lauf geloescht wird.
#
# Aufruf:
#   sudo ./scripts/tbs-test-vm.sh --check     # Voraussetzungen pruefen
#   sudo ./scripts/tbs-test-vm.sh --print     # nur den QEMU-Aufruf zeigen
#   sudo ./scripts/tbs-test-vm.sh --usb       # VM starten, Box durchreichen
#   sudo ./scripts/tbs-test-vm.sh --usb --keep   # Overlay behalten
#   sudo ./scripts/tbs-test-vm.sh --usb --cmdline="root=UUID=… rd.timeout=10"
set -eu

WORK="/var/tmp/satviewer-vm"
MODE="run"
USB=0
KEEP=0
DISK=""
KERNEL=""
INITRD=""
BOOT_TIMEOUT=60
CMDLINE=""
RUN_TIMEOUT=180
LOG=""

fail() {
    echo "$1" >&2
    exit 1
}

ok() {
    echo "  ok    $1"
}

missing() {
    echo "  fehlt $1"
}

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

for argument in "$@"; do
    case "$argument" in
        --check) MODE="check" ;;
        --print) MODE="print" ;;
        --usb) USB=1 ;;
        --keep) KEEP=1 ;;
        --timeout=*) RUN_TIMEOUT="${argument#*=}" ;;
        --boot-timeout=*) BOOT_TIMEOUT="${argument#*=}" ;;
        --disk=*) DISK="${argument#*=}" ;;
        --kernel=*) KERNEL="${argument#*=}" ;;
        --initrd=*) INITRD="${argument#*=}" ;;
        --cmdline=*) CMDLINE="${argument#*=}" ;;
        -h|--help) usage; exit 0 ;;
        *)
            echo "Unbekannte Option: $argument" >&2
            exit 2
            ;;
    esac
done

if [ "$(id -u)" != 0 ]; then
    fail "Bitte mit Root-Rechten starten: sudo $0"
fi

problems=0

check_tool() {
    if command -v "$1" >/dev/null 2>&1; then
        ok "$1"
    else
        missing "$1  ($2)"
        problems=$((problems + 1))
    fi
}

check_tools() {
    check_tool qemu-system-x86_64 "apt install qemu-system-x86"
    check_tool qemu-img "apt install qemu-utils"
    if [ -w /dev/kvm ]; then
        ok "/dev/kvm"
    else
        missing "/dev/kvm  (Virtualisierung im BIOS einschalten, dann modprobe kvm_intel bzw. kvm_amd)"
        problems=$((problems + 1))
    fi
}

check_disk() {
    if [ -z "$DISK" ]; then
        DISK="$(findmnt -no SOURCE / || true)"
    fi
    case "$DISK" in
        /dev/*)
            if [ -b "$DISK" ]; then
                ok "Root-Partition $DISK"
            else
                missing "$DISK ist kein Blockgerät – mit --disk=/dev/… angeben"
                problems=$((problems + 1))
            fi
            ;;
        "")
            missing "Root-Partition nicht erkannt – mit --disk=/dev/… angeben"
            problems=$((problems + 1))
            ;;
        *)
            missing "Root liegt auf '$DISK' (kein Blockgerät) – die VM braucht eine echte Partition, --disk=/dev/…"
            problems=$((problems + 1))
            ;;
    esac
    fstype="$(findmnt -no FSTYPE / || true)"
    case "$fstype" in
        ext4|ext3|xfs|btrfs) ok "Dateisystem $fstype" ;;
        "") : ;;
        *)
            missing "Dateisystem '$fstype' wird von diesem Harness nicht unterstützt"
            problems=$((problems + 1))
            ;;
    esac
}

check_kernel_files() {
    release="$(uname -r)"
    if [ -z "$KERNEL" ]; then
        KERNEL="/boot/vmlinuz-$release"
    fi
    if [ -z "$INITRD" ]; then
        INITRD="/boot/initrd.img-$release"
    fi
    for file in "$KERNEL" "$INITRD"; do
        if [ -r "$file" ]; then
            ok "$file"
        else
            missing "$file  (mit --kernel=/boot/… bzw. --initrd=/boot/… angeben)"
            problems=$((problems + 1))
        fi
    done
}

check_modules() {
    release="$(uname -r)"
    built=0
    for module in dvb-usb-tbs5580 si2183 si2157 av201x; do
        if [ -f "/lib/modules/$release/extra/$module.ko" ]; then
            built=$((built + 1))
        fi
    done
    if [ "$built" -gt 0 ]; then
        ok "$built Modul(e) in /lib/modules/$release/extra"
    else
        missing "keine TBS-Module gebaut – vorher: sudo ./scripts/tbs-driver.sh"
        problems=$((problems + 1))
    fi
}

check_usb() {
    if [ "$USB" != 1 ]; then
        echo "  hinweis  ohne --usb startet die VM ohne die Box; Laden lässt sich trotzdem testen"
        return
    fi
    if lsusb -d 734c:5580 >/dev/null 2>&1; then
        ok "TBS 5580 am Host gefunden und wird durchgereicht"
    else
        missing "734c:5580 nicht am Host sichtbar – Durchreichung nicht möglich"
        problems=$((problems + 1))
    fi
}

echo "SAT-Viewer: TBS5580 in der Wegwerf-VM"
echo
check_tools
check_disk
check_kernel_files
check_modules
check_usb
echo
if [ "$problems" -gt 0 ]; then
    echo "$problems Voraussetzung(en) fehlen."
    exit 1
fi
echo "Alle Voraussetzungen erfüllt."

if [ "$MODE" = "check" ]; then
    exit 0
fi

root_uuid="$(findmnt -no UUID / 2>/dev/null || true)"
if [ -n "$CMDLINE" ]; then
    append="$CMDLINE"
elif [ -n "$root_uuid" ]; then
    append="root=UUID=$root_uuid ro console=ttyS0,115200 init=/bin/sh panic=10 rd.timeout=20 rd.retry=20 rd.lvm=0 rd.luks=0 rd.md=0 rootwait"
else
    append="root=/dev/vda ro console=ttyS0,115200 init=/bin/sh panic=10 rd.timeout=20 rd.retry=20 rd.lvm=0 rd.luks=0 rd.md=0 rootwait"
fi

usb_args=""
if [ "$USB" = 1 ]; then
    usb_args="-device qemu-xhci -device usb-host,vendorid=0x734c,productid=0x5580"
fi

mkdir -p "$WORK"
OVERLAY="$WORK/overlay-$(date +%s).qcow2"
LOG="$WORK/vm-$(date +%s).log"

if [ "$MODE" = "print" ]; then
    cat <<PRINT
Overlay:  qemu-img create -f qcow2 -b $DISK -F raw $OVERLAY
Protokoll: $LOG
Kernel:   $KERNEL
Initrd:   $INITRD
Konsole:  serial stdio, init=/bin/sh, danach modprobe in der VM

qemu-system-x86_64 -enable-kvm -cpu host -smp 2 -m 2048 \\
  -kernel $KERNEL -initrd $INITRD \\
  -append "$append" \\
  -drive file=$OVERLAY,if=virtio,format=qcow2 \\
  -display none -serial stdio -monitor none -no-reboot $usb_args
PRINT
    exit 0
fi

echo
echo "Overlay über $DISK wird angelegt (Host bleibt unverändert)"
qemu-img create -f qcow2 -b "$DISK" -F raw "$OVERLAY" >/dev/null

guest_script() {
    cat <<'GUEST'
mount -t proc proc /proc 2>/dev/null
mount -t sysfs sys /sys 2>/dev/null
mount -t devtmpfs dev /dev 2>/dev/null
echo "=== VM-Kernel ==="
cat /proc/version
echo "=== Module in extra ==="
ls -l /lib/modules/$(uname -r)/extra/ 2>/dev/null || echo "keine"
echo "=== Schritt 1: si2183 ==="
modprobe si2183 && echo "si2183 ok" || echo "si2183 fehler"
echo "=== Schritt 2: si2157 ==="
modprobe si2157 && echo "si2157 ok" || echo "si2157 fehler"
echo "=== Schritt 3: av201x ==="
modprobe av201x && echo "av201x ok" || echo "av201x fehler"
echo "=== Schritt 4: dvb_usb_tbs5580 ==="
modprobe dvb_usb_tbs5580 && echo "tbs5580 ok" || echo "tbs5580 fehler"
sleep 3
echo "=== /dev/dvb ==="
ls -l /dev/dvb/adapter0/ 2>/dev/null || echo "kein /dev/dvb/adapter0"
echo "=== Kernel-Log ==="
dmesg | tail -60
echo "=== Ende, VM wird beendet ==="
poweroff -f
GUEST
}

echo "VM startet (max ${RUN_TIMEOUT}s), Protokoll: $LOG"
echo
{
    sleep "$BOOT_TIMEOUT"
    guest_script
} | timeout "$RUN_TIMEOUT" qemu-system-x86_64 \
        -enable-kvm -cpu host -smp 2 -m 2048 \
        -kernel "$KERNEL" -initrd "$INITRD" \
        -append "$append" \
        -drive "file=$OVERLAY,if=virtio,format=qcow2" \
        -display none -serial stdio -monitor none -no-reboot $usb_args \
        2>&1 | tee "$LOG" || true

echo
echo "Protokoll: $LOG"
if grep -q "Job dev-disk-by" "$LOG" && ! grep -q "=== VM-Kernel ===" "$LOG"; then
    echo "Das initramfs hat auf das Wurzelgeraet gewartet und die VM kam nicht bis zur Konsole."
    echo "Der Kernel laeuft, es fehlt nur der richtige root=-Parameter. Nochmal mit:"
    echo "  sudo $0 --usb --cmdline=\"root=UUID=$(findmnt -no UUID / 2>/dev/null || echo …) ro console=ttyS0,115200 init=/bin/sh rd.timeout=10\""
    echo "oder ohne initramfs-Geduld: --boot-timeout=120"
fi

if grep -qiE "Call Trace|kernel panic|BUG:|Oops" "$LOG"; then
    echo "Im Mitschnitt steht ein Kernel-Fehler – genau das wollten wir sehen:"
    grep -nE "Call Trace|kernel panic|BUG:|Oops" "$LOG" | head -5
else
    echo "Kein Kernel-Fehler im Mitschnitt."
fi

if [ "$KEEP" = 1 ]; then
    echo "Overlay behalten: $OVERLAY"
else
    rm -f "$OVERLAY"
    echo "Overlay gelöscht; der Host wurde nicht verändert."
fi
