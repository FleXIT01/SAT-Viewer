#!/bin/sh
# SAT-Viewer – TBS5580 unter Linux einrichten
#
# Standard: Es wird nur das Geraetetreiber-Modul uebersetzt (tbs5580.c), plus
# die Bausteine, die der laufende Kernel nicht schon mitbringt. dvb-core und
# die V4L2-Treiber werden gar nicht angefasst; damit entfallen die Bruchstellen
# von media_build (from_timer, __set_flex_counter, Kamera-Sensoren).
#
# Aufruf:
#   sudo ./scripts/tbs-driver.sh            # Mini-Build, schnellster Weg
#   sudo ./scripts/tbs-driver.sh --full     # media_build mit minimaler DVB-Konfiguration
#   sudo ./scripts/tbs-driver.sh --tbs-installer   # nur TBS-Installer drv-tbs.sh
set -eu

FIRMWARE_URL="http://www.tbsdtv.com/download/document/linux/tbs-tuner-firmwares_v1.0.tar.bz2"
TBS_INSTALLER_URL="https://www.tbsdtv.com/download/document/linux/drv-tbs.sh"
USB_ID="734c:5580"
WORK="/usr/src/tbsdriver"
MODE="tiny"

for argument in "$@"; do
    case "$argument" in
        --full) MODE="full" ;;
        --tbs-installer) MODE="installer" ;;
        -h|--help)
            sed -n '2,15p' "$0"
            exit 0
            ;;
        *)
            echo "Unbekannte Option: $argument" >&2
            exit 2
            ;;
    esac
done

if [ "$(id -u)" != 0 ]; then
    echo "Bitte mit Root-Rechten starten: sudo $0" >&2
    exit 1
fi

KREL="$(uname -r)"
KBUILD="/lib/modules/$KREL/build"
KMAJ="${KREL%%.*}"
KREST="${KREL#*.}"
KMIN="${KREST%%.*}"

echo "Kernel: $KREL"
echo "Modus:  $MODE"
echo

case "$KMAJ" in
    ''|*[!0-9]*) echo "Kernelversion nicht lesbar, weiter auf eigenes Risiko" >&2 ;;
    *)
        if [ "$KMAJ" -gt 6 ] || { [ "$KMAJ" -eq 6 ] && [ "$KMIN" -gt 14 ]; }; then
            echo "Hinweis: TBS pflegt die Quellen bis 6.14. Der Mini-Build uebersetzt nur den"
            echo "Geraetetreiber und umgeht damit die meisten Bruchstellen; ein Restrisiko bleibt."
            echo
        fi
        ;;
esac

have_module() {
    modinfo -F filename "$1" >/dev/null 2>&1
}

ensure_firmware() {
    if [ -f /lib/firmware/dvb-usb-id5580.fw ] && [ -f /lib/firmware/dvb-demod-si2183-b60-01.fw ]; then
        echo "Firmware: vorhanden"
        return
    fi
    echo "Firmware: wird nach /lib/firmware entpackt"
    (
        cd /tmp
        if command -v curl >/dev/null 2>&1; then
            curl -sSfL -o tbs-firmwares.tar.bz2 "$FIRMWARE_URL"
        else
            wget -O tbs-firmwares.tar.bz2 "$FIRMWARE_URL"
        fi
        tar jxvf tbs-firmwares.tar.bz2 -C /lib/firmware/
    )
}

ensure_sources() {
    mkdir -p "$WORK"
    cd "$WORK"
    if [ ! -d media ]; then
        echo "Quellen: linux_media wird geklont"
        git clone --depth=1 https://github.com/tbsdtv/linux_media.git -b latest ./media
    else
        echo "Quellen: $WORK/media wird verwendet"
    fi
}

require_headers() {
    if [ ! -d "$KBUILD" ]; then
        echo "Kernel-Header fehlen: apt install build-essential linux-headers-$KREL" >&2
        exit 1
    fi
}

finish() {
    depmod -a
    modprobe -r dvb_usb_tbs5580 2>/dev/null || true
    modprobe dvb_usb_tbs5580 2>/dev/null || echo "modprobe meldet ein Problem, siehe dmesg" >&2
    sleep 2
    echo
    echo "== Kontrolle =="
    lsusb -d "$USB_ID" 2>/dev/null || echo "Box nicht am USB-Bus sichtbar"
    if [ -d /dev/dvb/adapter0 ]; then
        ls -l /dev/dvb/adapter0/
        echo "Fertig. Weiter mit: satviewd doctor && satviewd scan"
    else
        echo "Noch kein /dev/dvb. Naechster Blick: dmesg | tail -30"
        echo "Danach: satviewd doctor"
    fi
}

if [ "$MODE" = "installer" ]; then
    echo "== TBS-Installer drv-tbs.sh =="
    if curl -sSf "$TBS_INSTALLER_URL" -o /tmp/drv-tbs.sh; then
        sh /tmp/drv-tbs.sh || {
            echo "Der TBS-Installer ist gescheitert; Diagnose: sh -x /tmp/drv-tbs.sh" >&2
            echo "Danach ohne Option starten: sudo $0" >&2
            exit 1
        }
    else
        echo "drv-tbs.sh nicht ladbar" >&2
        exit 1
    fi
    ensure_firmware
    finish
    exit 0
fi

if [ "$MODE" = "full" ]; then
    require_headers
    ensure_sources
    ensure_firmware
    cd "$WORK"
    [ -d media_build ] || git clone https://github.com/tbsdtv/media_build.git
    cd media_build
    make dir DIR=../media
    cd v4l
    cat > .config <<'SATVIEWER_CONFIG'
CONFIG_MODULES=y
CONFIG_MEDIA_SUPPORT=m
CONFIG_MEDIA_DIGITAL_TV_SUPPORT=y
CONFIG_MEDIA_USB_SUPPORT=y
CONFIG_MEDIA_SUBDRV_AUTOSELECT=n
CONFIG_DVB_CORE=m
CONFIG_DVB_USB=m
CONFIG_DVB_SI2183=m
CONFIG_MEDIA_TUNER_AV201X=m
CONFIG_DVB_USB_TBS5580=m
SATVIEWER_CONFIG
    make -j"$(nproc)"
    make install
    finish
    exit 0
fi

require_headers

if ! have_module dvb_core; then
    echo "Dieser Kernel bringt kein dvb_core mit (CONFIG_DVB_CORE fehlt)." >&2
    echo "Ohne DVB-Kern kann kein Geraetetreiber laden - bitte einen Kernel mit DVB-Unterstuetzung nutzen" >&2
    echo "oder --full verwenden, das dvb-core mitbaut." >&2
    exit 1
fi

ensure_firmware
ensure_sources

USB="$WORK/media/drivers/media/usb/dvb-usb"
FRONT="$WORK/media/drivers/media/dvb-frontends"
TUNER="$WORK/media/drivers/media/tuners"

for path in "$USB/tbs5580.c" "$FRONT/si2183.h" "$TUNER/av201x.h" "$TUNER/si2157.h"; do
    if [ ! -f "$path" ]; then
        echo "Quelldatei fehlt: $path" >&2
        echo "Der Klon in $WORK/media ist unvollstaendig; Verzeichnis loeschen und erneut versuchen." >&2
        exit 1
    fi
done

KO="$WORK/ko"
rm -rf "$KO"
mkdir -p "$KO"
cd "$KO"

MODULES="dvb-usb-tbs5580"
{
    echo "obj-m := dvb-usb-tbs5580.o"
    echo "dvb-usb-tbs5580-y := tbs5580.o"
} > Makefile
cp "$USB/tbs5580.c" "$USB/tbs5580.h" .

if have_module si2183; then
    echo "si2183: kommt aus dem Kernel"
else
    echo "si2183: wird mitgebaut"
    cp "$FRONT/si2183.c" "$FRONT/si2183.h" .
    echo "obj-m += si2183.o" >> Makefile
    MODULES="$MODULES si2183"
fi

if have_module av201x; then
    echo "av201x: kommt aus dem Kernel"
else
    echo "av201x: wird mitgebaut"
    cp "$TUNER/av201x.c" "$TUNER/av201x.h" .
    echo "obj-m += av201x.o" >> Makefile
    MODULES="$MODULES av201x"
fi

if have_module dvb_usb; then
    echo "dvb_usb: kommt aus dem Kernel"
else
    echo "dvb_usb: wird mitgebaut"
    for source in dvb-usb-init.c dvb-usb-urb.c dvb-usb-i2c.c dvb-usb-dvb.c \
                  dvb-usb-firmware.c dvb-usb-remote.c dvb-usb.h dvb-usb-ids.h; do
        cp "$USB/$source" .
    done
    {
        echo "obj-m += dvb_usb.o"
        echo "dvb_usb-y := dvb-usb-init.o dvb-usb-urb.o dvb-usb-i2c.o dvb-usb-dvb.o dvb-usb-firmware.o dvb-usb-remote.o"
    } >> Makefile
    MODULES="$MODULES dvb_usb"
fi

echo "ccflags-y := -I$KO -I$USB -I$FRONT -I$TUNER -include linux/version.h" >> Makefile

echo
echo "== Uebersetzen =="
make -C "$KBUILD" M="$KO" modules

DEST="/lib/modules/$KREL/extra"
mkdir -p "$DEST"
for module in $MODULES; do
    cp "$KO/$module.ko" "$DEST/"
done
echo "Module liegen in $DEST"

finish
