#!/bin/sh
# SAT-Viewer – TBS5580 unter Linux einrichten
#
# Standard: Es wird nur uebersetzt, nichts geladen. Das Laden eines
# Geraetetreibers kann den Kernel aufhaengen; deshalb nur ausdruecklich mit
# --load. Uebersetzt wird der Geraetetreiber (tbs5580.c) plus die Bausteine,
# die der laufende Kernel nicht mitbringt; dvb-core und V4L2 bleiben unberuehrt.
#
# Aufruf:
#   sudo ./scripts/tbs-driver.sh            # nur uebersetzen und installieren
#   sudo ./scripts/tbs-driver.sh --load     # zusaetzlich Module laden (Risiko: Kernel haengt)
#   sudo ./scripts/tbs-driver.sh --remove   # eigene Module wieder entfernen
#   sudo ./scripts/tbs-driver.sh --full     # media_build mit minimaler DVB-Konfiguration
#   sudo ./scripts/tbs-driver.sh --tbs-installer   # nur TBS-Installer drv-tbs.sh
set -eu

FIRMWARE_URL="http://www.tbsdtv.com/download/document/linux/tbs-tuner-firmwares_v1.0.tar.bz2"
TBS_INSTALLER_URL="https://www.tbsdtv.com/download/document/linux/drv-tbs.sh"
USB_ID="734c:5580"
WORK="/usr/src/tbsdriver"
MODE="tiny"
LOAD=0
MODULES=""
KO=""
BUILD_ONLY=""
MODULE_ROOT=/
KREL="$(uname -r)"
KBUILD=""

for argument in "$@"; do
    case "$argument" in
        --full) MODE="full" ;;
        --tbs-installer) MODE="installer" ;;
        --load) LOAD=1 ;;
        --remove) MODE="remove" ;;
        --build-only=*)
            BUILD_ONLY="${argument#*=}"
            [ -n "$BUILD_ONLY" ] || { echo "--build-only braucht ein neues Zielverzeichnis." >&2; exit 1; }
            ;;
        --module-root=*) MODULE_ROOT="${argument#*=}" ;;
        --release=*) KREL="${argument#*=}" ;;
        --kernel-build=*) KBUILD="${argument#*=}" ;;
        -h|--help)
            sed -n '2,16p' "$0"
            exit 0
            ;;
        *)
            echo "Unbekannte Option: $argument" >&2
            exit 2
            ;;
    esac
done

case "$KREL" in
    ''|*[!0-9A-Za-z._+-]*) echo "Ungültige Kernelversion: $KREL" >&2; exit 1 ;;
esac

if [ -n "$BUILD_ONLY" ]; then
    [ "$MODE" = tiny ] && [ "$LOAD" = 0 ] || {
        echo "--build-only lässt sich nur mit dem Mini-Build verwenden." >&2
        exit 1
    }
    mkdir -- "$BUILD_ONLY"
    BUILD_ONLY="$(cd "$BUILD_ONLY" && pwd -P)"
    WORK="$BUILD_ONLY/work"
elif [ "$MODULE_ROOT" != / ] || [ "$KREL" != "$(uname -r)" ] || [ -n "$KBUILD" ]; then
    echo "--module-root, --release und --kernel-build setzen --build-only voraus." >&2
    exit 1
elif [ "$(id -u)" != 0 ]; then
    echo "Bitte mit Root-Rechten starten: sudo $0" >&2
    exit 1
fi

KBUILD="${KBUILD:-${MODULE_ROOT%/}/lib/modules/$KREL/build}"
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
    modinfo -b "$MODULE_ROOT" -k "$KREL" -F filename "$1" >/dev/null 2>&1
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
    if [ -n "$BUILD_ONLY" ]; then
        echo "Quellen: geprüfter Stand von TBS linux_media"
        git init -q media
        git -C media remote add origin https://github.com/tbsdtv/linux_media.git
        git -C media sparse-checkout set drivers/media/usb/dvb-usb \
            drivers/media/dvb-frontends drivers/media/tuners
        GIT_TERMINAL_PROMPT=0 git -C media fetch --depth=1 --filter=blob:none origin 2ce787de9f6e81b4294692a45de15596ae2e1322
        GIT_TERMINAL_PROMPT=0 git -C media -c advice.detachedHead=false checkout --detach FETCH_HEAD
    elif [ ! -d media ]; then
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

blacklist_write() {
    mkdir -p /etc/modprobe.d
    cat > /etc/modprobe.d/satviewer-tbs.conf <<'SATVIEWER_BLACKLIST'
# SAT-Viewer: TBS5580-Treiber nicht automatisch laden.
# Ein automatisch geladenes Modul kann den Kernel aufhaengen; laden nur von Hand.
blacklist dvb_usb_tbs5580
SATVIEWER_BLACKLIST
}

blacklist_remove() {
    rm -f /etc/modprobe.d/satviewer-tbs.conf
}

verify_module() {
    module_file="$1"
    name="$(basename "$module_file" .ko)"
    if [ ! -f "$module_file" ]; then
        echo "  $name: nicht vorhanden"
        return 1
    fi
    magic="$(modinfo -F vermagic "$module_file" 2>/dev/null | awk '{print $1}')"
    if [ "$magic" != "$KREL" ]; then
        echo "  $name: vermagic '$magic' passt nicht zu Kernel '$KREL'"
        return 1
    fi
    depends="$(modinfo -F depends "$module_file" 2>/dev/null || true)"
    missing=""
    old_ifs="$IFS"
    IFS=','
    for dependency in $depends; do
        if [ -n "$dependency" ] && ! modinfo -F filename "$dependency" >/dev/null 2>&1; then
            missing="$missing $dependency"
        fi
    done
    IFS="$old_ifs"
    if [ -n "$missing" ]; then
        echo "  $name: Abhaengigkeit fehlt:$missing"
        return 1
    fi
    echo "  $name: vermagic ok, Abhaengigkeiten ok"
    return 0
}

verify_abi() {
    if [ -z "$KO" ] || [ ! -r /sys/kernel/btf/dvb_usb ] || ! command -v bpftool >/dev/null 2>&1; then
        echo "  ABI-Vergleich: uebersprungen (bpftool oder BTF fehlt)"
        return 0
    fi
    wanted="dvb_usb_device_properties"
    size_of() {
        bpftool btf dump file "$1" format raw 2>/dev/null |
            awk -v n="$wanted" '$0 ~ ("STRUCT \x27" n "\x27") {
                for (i = 1; i <= NF; i++) if ($i ~ /^size=/) { sub(/size=/, "", $i); print $i; exit }
            }'
    }
    kernel_size="$(size_of /sys/kernel/btf/dvb_usb)"
    module_size="$(size_of "$KO/dvb-usb-tbs5580.ko")"
    if [ -z "$kernel_size" ] || [ -z "$module_size" ]; then
        echo "  ABI-Vergleich: uebersprungen (keine BTF-Daten, pahole fehlt?)"
        return 0
    fi
    if [ "$kernel_size" != "$module_size" ]; then
        echo "  ABI-Vergleich: struct $wanted ist im Kernel $kernel_size Byte, im Modul $module_size Byte" >&2
        return 1
    fi
    echo "  ABI-Vergleich: struct $wanted beidseitig $kernel_size Byte"
    return 0
}

verify_all() {
    problems=0
    echo
    echo "== Pruefung vor dem Laden =="
    for module in $MODULES; do
        verify_module "/lib/modules/$KREL/extra/$module.ko" || problems=$((problems + 1))
    done
    verify_abi || problems=$((problems + 1))
    return $problems
}

finish() {
    depmod -a
    blacklist_write
    echo "Module installiert: /lib/modules/$KREL/extra"
    echo "Automatisches Laden ist gesperrt (/etc/modprobe.d/satviewer-tbs.conf)"
    verify_all || {
        echo >&2
        echo "Pruefung fehlgeschlagen - es wird nichts geladen." >&2
        echo "Module wieder entfernen: sudo $0 --remove" >&2
        return 1
    }
    if [ "$LOAD" != 1 ]; then
        echo
        echo "Es wurde nichts geladen. Laden erst mit --load, und besser in einer Textkonsole,"
        echo "weil ein fehlerhaftes Modul den Rechner aufhaengen kann:"
        echo "  sudo $0 --load"
        echo "Nach einem haengenden Laden: neu starten und"
        echo "  sudo ls /sys/fs/pstore/ ; sudo cat /sys/fs/pstore/dmesg-ramoops-0 | tail -60"
        echo "  sudo journalctl -k -b -1 | tail -60"
        echo "Module wieder entfernen: sudo $0 --remove"
        return
    fi
    echo
    echo "== Laden (kann den Kernel aufhaengen) =="
    for component in si2183 si2157 av201x; do
        if [ -f "/lib/modules/$KREL/extra/$component.ko" ]; then
            echo "lade $component"
            modprobe "$component" || { echo "$component liess sich nicht laden" >&2; return 1; }
        fi
    done
    echo "lade dvb_usb_tbs5580"
    modprobe dvb_usb_tbs5580 || { echo "dvb_usb_tbs5580 liess sich nicht laden, siehe dmesg" >&2; return 1; }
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

remove_modules() {
    for module in dvb_usb_tbs5580 si2183 si2157 av201x; do
        modprobe -r "$module" 2>/dev/null || true
    done
    for module in dvb-usb-tbs5580 si2183 si2157 av201x; do
        rm -f "/lib/modules/$KREL/extra/$module.ko"
    done
    blacklist_remove
    depmod -a
    echo "Eigene Module entfernt, Autoload-Sperre aufgehoben."
}

if [ "$MODE" = "remove" ]; then
    remove_modules
    exit 0
fi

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
    echo
    echo "Der TBS-Installer laedt Module selbst. Kontrolle:"
    echo "  lsmod | grep -E 'tbs|dvb_usb' ; ls /dev/dvb/adapter0/ ; dmesg | tail -20"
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

if ! command -v patch >/dev/null 2>&1; then
    echo "Das Programm patch fehlt: apt install patch" >&2
    exit 1
fi

if ! have_module dvb_core; then
    echo "Dieser Kernel bringt kein dvb_core mit (CONFIG_DVB_CORE fehlt)." >&2
    echo "Ohne DVB-Kern kann kein Geraetetreiber laden - bitte einen Kernel mit DVB-Unterstuetzung nutzen" >&2
    echo "oder --full verwenden, das dvb-core mitbaut." >&2
    exit 1
fi

if [ -z "$BUILD_ONLY" ] && have_module dvb_usb; then
    echo "Der TBS5580-Treiber und der vorhandene DVB-USB-Kern können inkompatibel sein." >&2
    echo "Prüfe den gemeinsamen Build im RAM-Gast ohne USB: sudo ./scripts/tbs-test-vm.sh --setup" >&2
    exit 1
fi

[ -n "$BUILD_ONLY" ] || ensure_firmware
ensure_sources

USB="$WORK/media/drivers/media/usb/dvb-usb"
FRONT="$WORK/media/drivers/media/dvb-frontends"
TUNER="$WORK/media/drivers/media/tuners"

for path in "$USB/tbs5580.c" "$FRONT/si2183.h" "$TUNER/av201x.h" \
            "$TUNER/av201x.c" "$TUNER/si2157.h" "$TUNER/si2157.c"; do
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

if [ -n "$BUILD_ONLY" ]; then
    # Release both locks after interrupted I2C transfers and reject incomplete USB I/O.
    cat > tbs5580-i2c.patch <<'SATVIEWER_PATCH'
--- tbs5580.c
+++ tbs5580.c
@@ -65 +65,3 @@
-	if (flags == TBS5580_READ_MSG)
+	if (ret >= 0 && ret != len)
+		ret = -EREMOTEIO;
+	if (ret >= 0 && flags == TBS5580_READ_MSG)
@@ -93,5 +95,3 @@
-
-	//msleep(1);
-
-	ret = tbs5580_op_rw(d->udev, 0xa5, 0, 0,
-						rbuf, 1, TBS5580_READ_MSG);
+	if (ret >= 0)
+		ret = tbs5580_op_rw(d->udev, 0xa5, 0, 0, rbuf, 1,
+				    TBS5580_READ_MSG);
@@ -162,5 +162,3 @@
-
-	//msleep(10);
-
-	ret = tbs5580_op_rw(d->udev, 0xa5, 0, 0,
-						rbuf, 1, TBS5580_READ_MSG);
+	if (ret >= 0)
+		ret = tbs5580_op_rw(d->udev, 0xa5, 0, 0, rbuf, 1,
+				    TBS5580_READ_MSG);
@@ -295,0 +294 @@
+	int ret;
@@ -302,2 +301 @@
-	tbs5580_op_rw(d->udev, 0xa8, 0, 0,
-					buf, 3, TBS5580_READ_MSG);
+	ret = tbs5580_op_rw(d->udev, 0xa8, 0, 0, buf, 3, TBS5580_READ_MSG);
@@ -305,0 +304,2 @@
+	if (ret < 0)
+		return 0;
@@ -374,2 +374,2 @@
-static int tbs5580_i2c_transfer(struct i2c_adapter *adap,
-					struct i2c_msg msg[], int num)
+static int tbs5580_i2c_transfer(struct i2c_adapter *adap,
+				struct i2c_msg msg[], int num)
@@ -378,6 +378,5 @@
-	struct tbs5580_state *state = (struct tbs5580_state *)d->priv;
-	int i = 0;
-	u8 buf6[20];
-	u8 inbuf[20];
-
-	if (!d)
+	struct tbs5580_state *state;
+	u8 command[20];
+	int ret;
+
+	if (!d || !d->priv)
@@ -385,4 +384,9 @@
-	mutex_lock(&state->ca_mutex);
-	if (mutex_lock_interruptible(&d->i2c_mutex) < 0)
-		return -EAGAIN;
-
+	state = d->priv;
+	ret = mutex_lock_interruptible(&state->ca_mutex);
+	if (ret)
+		return ret;
+	ret = mutex_lock_interruptible(&d->i2c_mutex);
+	if (ret)
+		goto unlock_ca;
+
+	ret = -EOPNOTSUPP;
@@ -391,11 +395,14 @@
-		buf6[0]=msg[1].len;//lenth
-		buf6[1]=msg[0].addr<<1;//demod addr
-		//register
-		buf6[2] = msg[0].buf[0];
-
-		tbs5580_op_rw(d->udev, 0x90, 0, 0,
-					buf6, 3, TBS5580_WRITE_MSG);
-		//msleep(5);
-		tbs5580_op_rw(d->udev, 0x91, 0, 0,
-					inbuf, buf6[0], TBS5580_READ_MSG);
-		memcpy(msg[1].buf, inbuf, msg[1].len);
+		if (msg[0].len != 1 || (msg[0].flags & I2C_M_RD) ||
+		    !(msg[1].flags & I2C_M_RD) || msg[0].addr != msg[1].addr ||
+		    !msg[1].len || msg[1].len > sizeof(command)) {
+			ret = -EINVAL;
+			break;
+		}
+		command[0] = msg[1].len;
+		command[1] = msg[0].addr << 1;
+		command[2] = msg[0].buf[0];
+		ret = tbs5580_op_rw(d->udev, 0x90, 0, 0, command, 3,
+				    TBS5580_WRITE_MSG);
+		if (ret >= 0)
+			ret = tbs5580_op_rw(d->udev, 0x91, 0, 0, msg[1].buf,
+					    msg[1].len, TBS5580_READ_MSG);
@@ -404,21 +411,8 @@
-		switch (msg[0].addr) {
-			case 0x67:
-			case 0x62:
-			case 0x61:
-			if (msg[0].flags == 0) {
-				buf6[0] = msg[0].len+1;//lenth
-				buf6[1] = msg[0].addr<<1;//addr
-				for(i=0;i<msg[0].len;i++) {
-					buf6[2+i] = msg[0].buf[i];//register
-				}
-				tbs5580_op_rw(d->udev, 0x80, 0, 0,
-					buf6, msg[0].len+2, TBS5580_WRITE_MSG);
-			} else {
-				buf6[0] = msg[0].len;//length
-				buf6[1] = (msg[0].addr<<1) | 0x01;//addr
-				tbs5580_op_rw(d->udev, 0x93, 0, 0,
-						buf6, 2, TBS5580_WRITE_MSG);
-				//msleep(5);
-				tbs5580_op_rw(d->udev, 0x91, 0, 0,
-					inbuf, buf6[0], TBS5580_READ_MSG);
-				memcpy(msg[0].buf, inbuf, msg[0].len);
+		if (!msg[0].len) {
+			ret = -EINVAL;
+			break;
+		}
+		if (msg[0].addr == TBS5580_VOLTAGE_CTRL) {
+			if (msg[0].len != 1 || (msg[0].flags & I2C_M_RD)) {
+				ret = -EINVAL;
+				break;
@@ -426 +420,4 @@
-			//msleep(3);
+			command[0] = 3;
+			command[1] = msg[0].buf[0];
+			ret = tbs5580_op_rw(d->udev, 0x8a, 0, 0, command, 2,
+					    TBS5580_WRITE_MSG);
@@ -428,5 +425,2 @@
-			case (TBS5580_VOLTAGE_CTRL):
-				buf6[0] = 3;
-				buf6[1] = msg[0].buf[0];
-				tbs5580_op_rw(d->udev, 0x8a, 0, 0,
-						buf6, 2, TBS5580_WRITE_MSG);
+		}
+		if (msg[0].addr != 0x67 && msg[0].addr != 0x62 && msg[0].addr != 0x61)
@@ -434,2 +428,23 @@
-		}
-
+		if (msg[0].flags & I2C_M_RD) {
+			if (msg[0].len > sizeof(command)) {
+				ret = -EINVAL;
+				break;
+			}
+			command[0] = msg[0].len;
+			command[1] = (msg[0].addr << 1) | 1;
+			ret = tbs5580_op_rw(d->udev, 0x93, 0, 0, command, 2,
+					    TBS5580_WRITE_MSG);
+			if (ret >= 0)
+				ret = tbs5580_op_rw(d->udev, 0x91, 0, 0, msg[0].buf,
+						    msg[0].len, TBS5580_READ_MSG);
+		} else {
+			if (msg[0].len > sizeof(command) - 2) {
+				ret = -EINVAL;
+				break;
+			}
+			command[0] = msg[0].len + 1;
+			command[1] = msg[0].addr << 1;
+			memcpy(command + 2, msg[0].buf, msg[0].len);
+			ret = tbs5580_op_rw(d->udev, 0x80, 0, 0, command,
+					    msg[0].len + 2, TBS5580_WRITE_MSG);
+		}
@@ -439,0 +455 @@
+unlock_ca:
@@ -441 +457 @@
-	return num;
+	return ret < 0 ? ret : num;
@@ -465,0 +482,2 @@
+	int ret;
+
@@ -469,4 +487,4 @@
-
-	i2c_transfer(&udev_adap->dev->i2c_adap, msg, 1);
-
-	return 0;
+	ret = i2c_transfer(&udev_adap->dev->i2c_adap, msg, 1);
+	if (ret < 0)
+		return ret;
+	return ret == 1 ? 0 : -EIO;
@@ -487,2 +505,3 @@
-		ret = tbs5580_op_rw(d->udev, 0x91, 0, 0,
-					ibuf, 1, TBS5580_READ_MSG);
+		if (ret >= 0)
+			ret = tbs5580_op_rw(d->udev, 0x91, 0, 0, ibuf, 1,
+					    TBS5580_READ_MSG);
SATVIEWER_PATCH
    patch -l -p0 -i tbs5580-i2c.patch
fi

if [ -z "$BUILD_ONLY" ] && have_module si2183; then
    echo "si2183: kommt aus dem Kernel"
else
    echo "si2183: wird mitgebaut (mit Anpassung fuer den Kernel-Baum)"
    cp "$FRONT/si2183.c" "$FRONT/si2183.h" .
    cat > si2183-kernel7.patch <<'SATVIEWER_PATCH'
--- si2183.c
+++ si2183.c
@@ -1439,47 +1439,6 @@
 	return DVBFE_ALGO_HW;
 }
 
-static int si2183_set_property(struct dvb_frontend *fe,
-		u32 cmd, u32 data)
-{
-	int ret = 0;
-
-	switch (cmd) {
-	case DTV_DELIVERY_SYSTEM:
-		switch (data) {
-		case SYS_DVBS:
-		case SYS_DVBS2:
-		case SYS_DSS:
-			fe->ops.info.frequency_min_hz = 950 * MHz;
-			fe->ops.info.frequency_max_hz = 2150 * MHz;
-			fe->ops.info.frequency_stepsize_hz = 0;
-			break;
-		case SYS_ISDBT:
-			fe->ops.info.frequency_min_hz = 42 * MHz;
-			fe->ops.info.frequency_max_hz = 1002 * MHz;
-			fe->ops.info.frequency_stepsize_hz = 0;
-			break;
-		case SYS_DVBC_ANNEX_A:
-		case SYS_DVBC_ANNEX_B:
-			fe->ops.info.frequency_min_hz = 47 * MHz;
-			fe->ops.info.frequency_max_hz = 862 * MHz;
-			fe->ops.info.frequency_stepsize_hz = 62500;
-			break;
-		case SYS_DVBT:
-		case SYS_DVBT2:
-		default:
-			fe->ops.info.frequency_min_hz = 174 * MHz;
-			fe->ops.info.frequency_max_hz = 862 * MHz;
-			fe->ops.info.frequency_stepsize_hz = 250000;
-			break;
-		}
-		break;
-	default:
-		break;
-	}
-
-	return ret;
-}
 
 
 static int send_diseqc_cmd(struct dvb_frontend *fe,
@@ -1584,47 +1543,6 @@
 	return ret;
 }
 
-static void spi_read(struct dvb_frontend *fe, struct ecp3_info *ecp3inf)
-{
-	struct i2c_client *client = fe->demodulator_priv;
-	struct si2183_dev *dev = i2c_get_clientdata(client);
-
-
-	if (dev->read_properties)
-		dev->read_properties(client->adapter,ecp3inf->reg, &(ecp3inf->data));
-
-	return ;
-}
-
-static void spi_write(struct dvb_frontend *fe,struct ecp3_info *ecp3inf)
-{
-	struct i2c_client *client = fe->demodulator_priv;
-	struct si2183_dev *dev = i2c_get_clientdata(client);
-
-	if (dev->write_properties)
-		dev->write_properties(client->adapter,ecp3inf->reg, ecp3inf->data);
-	return ;
-}
-
-static void eeprom_read(struct dvb_frontend *fe, struct eeprom_info *eepinf)
-{
-	struct i2c_client *client = fe->demodulator_priv;
-	struct si2183_dev *dev = i2c_get_clientdata(client);
-
-	if (dev->read_eeprom)
-		dev->read_eeprom(client->adapter,eepinf->reg, &(eepinf->data));
-	return ;
-}
-
-static void eeprom_write(struct dvb_frontend *fe,struct eeprom_info *eepinf)
-{
-	struct i2c_client *client = fe->demodulator_priv;
-	struct si2183_dev *dev = i2c_get_clientdata(client);
-
-	if (dev->write_eeprom)
-		dev->write_eeprom(client->adapter,eepinf->reg, eepinf->data);
-	return ;
-}
 
 static const struct dvb_frontend_ops si2183_ops = {
 	.delsys = {SYS_DVBT, SYS_DVBT2,
@@ -1672,7 +1590,6 @@
 	.get_frontend_algo = si2183_get_algo,
 	.tune = si2183_tune,
 
-	.set_property		= si2183_set_property,
 
 	.set_tone			= si2183_set_tone,
 	.diseqc_send_burst	= si2183_diseqc_send_burst,
@@ -1681,10 +1598,6 @@
 	.i2c_gate_ctrl		= i2c_gate_ctrl,
 #endif
 
-	.spi_read			= spi_read,
-	.spi_write			= spi_write,
-	.eeprom_read		= eeprom_read,
-	.eeprom_write		= eeprom_write,
 };
 
 
SATVIEWER_PATCH
    if patch -p0 -i si2183-kernel7.patch >/dev/null; then
        echo "si2183: dvb_frontend_ops auf den Kernel-Stand gebracht"
    else
        echo "si2183: Anpassung liess sich nicht anwenden (TBS-Quellen geaendert?)" >&2
        exit 1
    fi
    echo "obj-m += si2183.o" >> Makefile
    MODULES="$MODULES si2183"
fi

if [ -z "$BUILD_ONLY" ] && have_module av201x; then
    echo "av201x: kommt aus dem Kernel"
else
    echo "av201x: wird mitgebaut (mit Anpassung fuer den Kernel-Baum)"
    cp "$TUNER/av201x.c" "$TUNER/av201x.h" .
    cat > av201x-kernel7.patch <<'SATVIEWER_PATCH'
--- av201x.h
+++ av201x.h
@@ -40,16 +40,7 @@
 	u32 xtal_freq;
 };
 
-#if IS_REACHABLE(CONFIG_MEDIA_TUNER_AV201X)
 extern struct dvb_frontend *av201x_attach(struct dvb_frontend *fe,
 		struct av201x_config *cfg, struct i2c_adapter *i2c);
-#else
-static inline struct dvb_frontend *av201x_attach(struct dvb_frontend *fe,
-		struct av201x_config *cfg, struct i2c_adapter *i2c)
-{
-	printk(KERN_WARNING "%s: driver disabled by Kconfig\n", __func__);
-	return NULL;
-}
-#endif
 
 #endif /* AV201X_H */
SATVIEWER_PATCH
    if patch -p0 -i av201x-kernel7.patch >/dev/null; then
        echo "av201x: Platzhalter aus dem Header entfernt"
    else
        echo "av201x: Anpassung liess sich nicht anwenden (TBS-Quellen geaendert?)" >&2
        exit 1
    fi
    echo "obj-m += av201x.o" >> Makefile
    MODULES="$MODULES av201x"
fi

if have_module si2157; then
    echo "si2157: kommt aus dem Kernel"
else
    echo "si2157: wird mitgebaut"
    cp "$TUNER/si2157.c" "$TUNER/si2157.h" .
    echo "obj-m += si2157.o" >> Makefile
    MODULES="$MODULES si2157"
fi

echo "dvb_usb: wird aus denselben TBS-Quellen wie der Gerätetreiber gebaut"
for source in dvb-usb-init.c dvb-usb-urb.c dvb-usb-i2c.c dvb-usb-dvb.c \
              dvb-usb-firmware.c dvb-usb-remote.c usb-urb.c dvb-usb-common.h dvb-usb.h; do
    cp "$USB/$source" .
done
{
    echo "obj-m += dvb-usb.o"
    echo "dvb-usb-y := dvb-usb-init.o dvb-usb-urb.o dvb-usb-i2c.o dvb-usb-dvb.o dvb-usb-firmware.o dvb-usb-remote.o usb-urb.o"
} >> Makefile
MODULES="$MODULES dvb-usb"

if [ -n "$BUILD_ONLY" ]; then
    # Validate that the initramfs contains the two modules built against one private DVB-USB ABI.
    for source in tbs5580.c dvb-usb-init.c; do
        printf '\nMODULE_INFO(satviewer_dvb_usb_abi, "tbs-2ce787de-paired-v2");\n' >> "$source"
    done
fi

echo "ccflags-y := -I$KO -I$USB -I$FRONT -I$TUNER -include linux/version.h" >> Makefile

echo
echo "== Uebersetzen =="
make -C "$KBUILD" M="$KO" modules

if [ -n "$BUILD_ONLY" ]; then
    DEST="$BUILD_ONLY/modules"
else
    DEST="/lib/modules/$KREL/extra"
fi
mkdir -p "$DEST"
for module in $MODULES; do
    cp "$KO/$module.ko" "$DEST/"
done
echo "Module liegen in $DEST"

[ -n "$BUILD_ONLY" ] || finish
