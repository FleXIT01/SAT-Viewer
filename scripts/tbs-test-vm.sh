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
# Die VM bleibt absichtlich im initramfs stehen (rd.break=pre-mount) und haengt
# das Overlay selbst als /dev/vda ein. Damit ist der Test unabhaengig davon, ob
# das initramfs die Wurzel per UUID findet - genau daran blieb er vorher stehen.
#
# Aufruf:
#   sudo ./scripts/tbs-test-vm.sh --check     # Voraussetzungen pruefen
#   sudo ./scripts/tbs-test-vm.sh --print     # nur den QEMU-Aufruf zeigen
#   sudo ./scripts/tbs-test-vm.sh --usb       # VM starten, Box durchreichen
#   sudo ./scripts/tbs-test-vm.sh --usb --keep   # Overlay behalten
#   sudo ./scripts/tbs-test-vm.sh --usb --cmdline="root=/dev/vda rd.timeout=10"
#   sudo ./scripts/tbs-test-vm.sh --usb --bus=nvme     # anderer Datentraeger-Bus
set -eu

WORK="/var/tmp/satviewer-vm"
MODE="run"
USB=0
KEEP=0
BUS=""
DISK=""
KERNEL=""
INITRD=""
BOOT_TIMEOUT=30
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
        --bus=*)
            BUS="${argument#*=}"
            case "$BUS" in
                virtio|nvme|sata) : ;;
                *) fail "Unbekannter Bus '$BUS' (virtio, nvme oder sata)" ;;
            esac
            ;;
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
    if [ -n "$DISK" ] && [ -z "$BUS" ]; then
        case "$DISK" in
            /dev/nvme*) BUS="nvme" ;;
            /dev/sd*) BUS="sata" ;;
            *) BUS="virtio" ;;
        esac
    fi
    if [ -n "$BUS" ]; then
        ok "Datenträger-Bus $BUS (wie die Platte des Hosts)"
    fi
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

check_initrd_driver() {
    case "$BUS" in
        nvme) pattern="nvme" ; name="nvme" ;;
        sata) pattern="ahci" ; name="ahci" ;;
        *) pattern="virtio_blk" ; name="virtio_blk" ;;
    esac
    listing=""
    if command -v lsinitrd >/dev/null 2>&1; then
        listing="$(lsinitrd "$INITRD" 2>/dev/null || true)"
    elif command -v lsinitramfs >/dev/null 2>&1; then
        listing="$(lsinitramfs "$INITRD" 2>/dev/null || true)"
    fi
    if [ -z "$listing" ]; then
        echo "  hinweis  initramfs nicht lesbar (lsinitrd fehlt) – Treiber für $name unbekannt"
        return
    fi
    if printf '%s\n' "$listing" | grep -q "$pattern"; then
        ok "initramfs bringt den Treiber für $BUS mit ($name)"
    else
        echo "  hinweis  initramfs nennt keinen $name-Treiber – falls die VM den Datenträger nicht sieht, --bus=… wechseln"
    fi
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
check_initrd_driver
check_modules
check_usb
echo
if [ "$problems" -gt 0 ]; then
    if [ "$MODE" = "print" ]; then
        echo "$problems Voraussetzung(en) fehlen – der Aufruf wird trotzdem gezeigt."
    else
        echo "$problems Voraussetzung(en) fehlen."
        exit 1
    fi
else
    echo "Alle Voraussetzungen erfüllt."
fi

if [ "$MODE" = "check" ]; then
    exit 0
fi

subvol_option() {
    printf '%s\n' "$1" | tr ',' '\n' | grep -m1 -E '^subvol(ume)?=' || true
}

root_fstype="$(findmnt -no FSTYPE / 2>/dev/null || true)"
root_options="$(findmnt -no OPTIONS / 2>/dev/null || true)"
subvol="$(subvol_option "$root_options")"
subvol_opt=""
if [ -n "$subvol" ]; then
    subvol_opt=",$subvol"
fi

case "$BUS" in
    nvme) guest_disk="/dev/nvme0n1" ;;
    sata) guest_disk="/dev/sda" ;;
    *) guest_disk="/dev/vda" ;;
esac

break_args="rd.break=pre-mount rd.shell=1"
if [ -n "$CMDLINE" ]; then
    append="$CMDLINE"
else
    append="root=$guest_disk ro console=ttyS0,115200 $break_args init=/bin/sh panic=10"
    if [ "$BUS" = "virtio" ]; then
        append="$append rd.driver.pre=virtio_pci,virtio_blk,virtio_ring"
    fi
    case "$root_fstype" in
        ext4|ext3|ext2|xfs|btrfs|f2fs) append="$append rootfstype=$root_fstype" ;;
    esac
    if [ -n "$subvol" ]; then
        append="$append rootflags=$subvol"
    fi
    append="$append rd.timeout=10 rd.retry=10 rd.lvm=0 rd.luks=0 rd.md=0 rootwait"
fi

usb_args=""
if [ "$USB" = 1 ]; then
    usb_args="-device qemu-xhci -device usb-host,vendorid=0x734c,productid=0x5580"
fi

mkdir -p "$WORK"
OVERLAY="$WORK/overlay-$(date +%s).qcow2"
LOG="$WORK/vm-$(date +%s).log"

drive_args() {
    case "$BUS" in
        nvme) printf '%s' "-drive file=$OVERLAY,if=none,id=satdisk,format=qcow2 -device nvme,drive=satdisk,serial=satviewer" ;;
        sata) printf '%s' "-drive file=$OVERLAY,if=none,id=satdisk,format=qcow2 -device ahci,id=ahci -device ide-hd,drive=satdisk,bus=ahci.0" ;;
        *) printf '%s' "-drive file=$OVERLAY,if=virtio,format=qcow2" ;;
    esac
}

if [ "$MODE" = "print" ]; then
    cat <<PRINT
Overlay:      qemu-img create -f qcow2 -b $DISK -F raw $OVERLAY
Protokoll:    $LOG
Kernel:       $KERNEL
Initrd:       $INITRD
Datentraeger: $BUS (wie die Platte des Hosts)
Wurzel:       $guest_disk im Gast, einghaengt als Dateisystem von $DISK
Konsole:      serial stdio mit rd.break=pre-mount; dort wird $guest_disk einghaengt
              und die Leiter si2183, si2157, av201x, dvb_usb_tbs5580 geladen

qemu-system-x86_64 -enable-kvm -cpu host -smp 2 -m 2048 \\
  -kernel $KERNEL -initrd $INITRD \\
  -append "$append" \\
  $(drive_args) \\
  -display none -serial stdio -monitor none -no-reboot $usb_args
PRINT
    exit 0
fi

echo
echo "Overlay über $DISK wird angelegt (Host bleibt unverändert)"
qemu-img create -f qcow2 -b "$DISK" -F raw "$OVERLAY" >/dev/null
run_drive="$(drive_args)"

guest_script() {
    cat <<'GUEST'
vm_report() {
    printf '\nSATVIEWER-VM: %s\n' "$*"
}

satviewer_test() {
    vm_report start
    echo "=== VM-Kernel ==="
    cat /proc/version
    echo "=== Kernel-Aufruf ==="
    cat /proc/cmdline

    release="$(uname -r)"
    target=""

    [ -r /proc/self/status ] || mount -t proc proc /proc 2>/dev/null
    [ -d /sys/class ] || mount -t sysfs sys /sys 2>/dev/null
    [ -c /dev/null ] || mount -t devtmpfs dev /dev 2>/dev/null

    if [ ! -x /usr/bin/dpkg ]; then
        echo "=== initramfs: Datentraeger einhaengen ==="
        SUBOPT='@SUBOPT@'
        mkdir -p /sysroot
        trymount() {
            umount /sysroot 2>/dev/null
            mount -o "ro$1" "$2" /sysroot 2>/dev/null || return 1
            [ -d /sysroot/bin ] && return 0
            umount /sysroot 2>/dev/null
            if [ -d /sysroot/@ ] || [ -z "$1" ]; then
                mount -o "ro,subvol=@" "$2" /sysroot 2>/dev/null && [ -d /sysroot/bin ]
            else
                return 1
            fi
        }
        rootdev=""
        for dev in /dev/vda /dev/nvme0n1 /dev/sda; do
            if trymount "$SUBOPT" "$dev"; then
                echo "Datentraeger: $dev"
                rootdev="$dev"
                break
            fi
        done
        if [ -z "$rootdev" ]; then
            vm_report disk-mount-failed
            cat /proc/cmdline
            ls -l /dev/vd* 2>/dev/null
            ls -l /dev/nvme* 2>/dev/null
            ls -l /dev/sd* 2>/dev/null
            if [ ! -e /dev/vda ] && [ ! -e /dev/nvme0n1 ] && [ ! -e /dev/sda ]; then
                vm_report disk-missing
            fi
            ls -l /dev/disk/by-uuid/ 2>/dev/null || echo "kein /dev/disk/by-uuid"
            blkid 2>/dev/null | head -20 || echo "blkid nicht verfuegbar"
            return
        fi
        target="/sysroot"
    fi

    moddir="/lib/modules/$release"
    if [ -n "$target" ]; then
        # Keep kmod in the initramfs, but expose the guest's complete module tree
        # with its prebuilt dependency indexes and the firmware to the guest kernel.
        if [ ! -r "$target$moddir/modules.dep.bin" ] && [ ! -r "$target$moddir/modules.dep" ]; then
            vm_report module-index-missing
            return
        fi
        if ! mkdir -p "$moddir" || ! mount -o bind "$target$moddir" "$moddir"; then
            vm_report module-mount-failed
            return
        fi
        if [ -d "$target/lib/firmware" ]; then
            if ! mkdir -p /lib/firmware || ! mount -o bind "$target/lib/firmware" /lib/firmware; then
                vm_report firmware-mount-failed
                return
            fi
        fi
    fi

    echo "=== Module in $moddir/extra ==="
    ls -l "$moddir/extra" 2>/dev/null || echo "keine Zusatzmodule gefunden"

    for module in si2183 si2157 av201x dvb_usb_tbs5580; do
        vm_report loading "$module"
        if modprobe "$module"; then
            vm_report module "$module" ok
        else
            vm_report module "$module" fehler
        fi
    done
    sleep 3
    echo "=== /dev/dvb ==="
    if ls -l /dev/dvb/adapter0/ 2>/dev/null; then
        vm_report adapter present
    else
        vm_report adapter missing
    fi
    echo "=== Kernel-Log ==="
    if command -v tail >/dev/null 2>&1; then
        dmesg | tail -60
    else
        dmesg
    fi
}

satviewer_test
echo "=== Ende, VM wird beendet ==="
poweroff -f 2>/dev/null || echo o > /proc/sysrq-trigger
GUEST
}

echo "VM startet (max ${RUN_TIMEOUT}s), Protokoll: $LOG"
echo
{
    sleep "$BOOT_TIMEOUT"
    printf '\n'
    guest_script | sed "s|@SUBOPT@|$subvol_opt|g"
} | timeout "$RUN_TIMEOUT" qemu-system-x86_64 \
        -enable-kvm -cpu host -smp 2 -m 2048 \
        -kernel "$KERNEL" -initrd "$INITRD" \
        -append "$append" \
        $run_drive \
        -display none -serial stdio -monitor none -no-reboot $usb_args \
        2>&1 | tee "$LOG" || true

echo
echo "Protokoll: $LOG"

vm_records() {
    tr -d '\r' < "$LOG" | sed -n 's/^SATVIEWER-VM: //p'
}

records="$(vm_records)"
if ! printf '%s\n' "$records" | grep -qx "start"; then
    echo "Das Testskript wurde an der VM-Konsole nicht ausgeführt."
    echo "Nochmal mit mehr Geduld: sudo $0 --usb --boot-timeout=90"
elif printf '%s\n' "$records" | grep -qx "disk-missing"; then
    echo "Im initramfs fehlt der Treiber für den Datenträger."
    echo "Anderen Bus testen: sudo $0 --usb --bus=nvme   (oder --bus=sata, --bus=virtio)"
elif printf '%s\n' "$records" | grep -qx "disk-mount-failed"; then
    echo "Der Datenträger war sichtbar, ließ sich aber nicht einhängen."
    echo "Andere Partition angeben: sudo $0 --usb --disk=/dev/nvme0n1p2   (bzw. /dev/sda2)"
elif printf '%s\n' "$records" | grep -qx "module-index-missing"; then
    echo "Auf der eingebundenen Gastplatte fehlt der Modulindex für den gestarteten Kernel."
elif printf '%s\n' "$records" | grep -qxE "module-mount-failed|firmware-mount-failed"; then
    echo "Das Gast-initramfs konnte das Modul- oder Firmwareverzeichnis nicht einbinden."
fi

echo "Ergebnis der Ladeleiter:"
results="$(printf '%s\n' "$records" | sed -n 's/^module //p')"
printf '%s\n' "${results:-  keine Ladeergebnisse im Mitschnitt}"
if printf '%s\n' "$records" | grep -qx "adapter present"; then
    echo "DVB-Gerät im Gast: /dev/dvb/adapter0"
elif printf '%s\n' "$records" | grep -qx "adapter missing"; then
    echo "Kein /dev/dvb/adapter0 im Gast."
fi

kernel_error='(^|[^[:alnum:]_])(Call Trace:|kernel panic|BUG:|Oops:)'
if grep -qiE "$kernel_error" "$LOG"; then
    echo
    echo "Im Mitschnitt steht ein Kernel-Fehler – genau das wollten wir sehen:"
    grep -niE "$kernel_error" "$LOG" | head -5
    echo "Die Zeilen davor zeigen, welches Modul es erwischt hat:"
    grep -niB4 -E "$kernel_error" "$LOG" | head -20
else
    echo "Kein Kernel-Fehler im Mitschnitt."
fi

if [ "$KEEP" = 1 ]; then
    echo "Overlay behalten: $OVERLAY"
else
    rm -f "$OVERLAY"
    echo "Overlay gelöscht; der Host wurde nicht verändert."
fi
