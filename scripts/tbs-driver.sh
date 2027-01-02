#!/bin/sh
# SAT-Viewer – TBS5580 (734c:5580) für den Linux-Gast bauen
#
# Ausschließlich für den RAM-Gast. Keine Installation oder Modulaktivierung am Host.
# Aufruf: ./scripts/tbs-driver.sh --build-only=NEUES_VERZEICHNIS
set -eu

BUILD_ONLY=""
MODULE_ROOT=/
KREL="$(uname -r)"
KBUILD=""

for argument in "$@"; do
    case "$argument" in
        --full|--tbs-installer|--load|--remove)
            echo "Host-Treiberbetrieb nach einem Host-Stillstand ausgesetzt. Nur --build-only ist verfügbar." >&2
            exit 1 ;;
        --build-only=*)
            BUILD_ONLY="${argument#*=}"
            [ -n "$BUILD_ONLY" ] || { echo "--build-only braucht ein neues Zielverzeichnis." >&2; exit 1; }
            ;;
        --module-root=*) MODULE_ROOT="${argument#*=}" ;;
        --release=*) KREL="${argument#*=}" ;;
        --kernel-build=*) KBUILD="${argument#*=}" ;;
        -h|--help)
            sed -n '2,4p' "$0"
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

[ -n "$BUILD_ONLY" ] || {
    echo "Host-Treiberbetrieb nach einem Host-Stillstand ausgesetzt. Für den Gast --build-only=NEUES_VERZEICHNIS verwenden." >&2
    exit 1
}
mkdir -- "$BUILD_ONLY"
BUILD_ONLY="$(cd "$BUILD_ONLY" && pwd -P)"
WORK="$BUILD_ONLY/work"
KBUILD="${KBUILD:-${MODULE_ROOT%/}/lib/modules/$KREL/build}"

have_module() {
    modinfo -b "$MODULE_ROOT" -k "$KREL" -F filename "$1" >/dev/null 2>&1
}

ensure_sources() {
    mkdir -p "$WORK"
    cd "$WORK"
    echo "Quellen: geprüfter Stand von TBS linux_media"
    git init -q media
    git -C media remote add origin https://github.com/tbsdtv/linux_media.git
    git -C media sparse-checkout set drivers/media/usb/dvb-usb \
        drivers/media/dvb-frontends drivers/media/tuners
    GIT_TERMINAL_PROMPT=0 git -C media fetch --depth=1 --filter=blob:none origin 2ce787de9f6e81b4294692a45de15596ae2e1322
    GIT_TERMINAL_PROMPT=0 git -C media -c advice.detachedHead=false checkout --detach FETCH_HEAD
}

require_headers() {
    if [ ! -d "$KBUILD" ]; then
        echo "Kernel-Header fehlen: apt install build-essential linux-headers-$KREL" >&2
        exit 1
    fi
}

require_headers
if ! command -v patch >/dev/null 2>&1; then
    echo "Das Programm patch fehlt: apt install patch" >&2
    exit 1
fi

if ! have_module dvb_core; then
    echo "Dieser Kernel bringt kein dvb_core mit (CONFIG_DVB_CORE fehlt)." >&2
    echo "Ohne DVB-Kern kann kein Geraetetreiber laden - bitte einen Kernel mit DVB-Unterstuetzung nutzen" >&2
    exit 1
fi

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

# Release both locks after interrupted I2C transfers and reject incomplete USB I/O.
cat > tbs5580.patch <<'SATVIEWER_PATCH'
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
@@ -277,2 +275,3 @@
-	ret = tbs5580_op_rw(d->udev, 0xa6, 0, 0,
-						buf, 2, TBS5580_WRITE_MSG);
+	if (ret >= 0)
+		ret = tbs5580_op_rw(d->udev, 0xa6, 0, 0, buf, 2,
+				    TBS5580_WRITE_MSG);
@@ -295,0 +295 @@
+	int ret;
@@ -302,2 +302 @@
-	tbs5580_op_rw(d->udev, 0xa8, 0, 0,
-					buf, 3, TBS5580_READ_MSG);
+	ret = tbs5580_op_rw(d->udev, 0xa8, 0, 0, buf, 3, TBS5580_READ_MSG);
@@ -305,0 +305,2 @@
+	if (ret < 0)
+		return 0;
@@ -374,2 +375,2 @@
-static int tbs5580_i2c_transfer(struct i2c_adapter *adap,
-					struct i2c_msg msg[], int num)
+static int tbs5580_i2c_transfer(struct i2c_adapter *adap,
+				struct i2c_msg msg[], int num)
@@ -378,6 +379,5 @@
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
@@ -385,4 +385,9 @@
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
@@ -391,11 +396,14 @@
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
@@ -404,29 +412,2 @@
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
-			}
-			//msleep(3);
-			break;
-			case (TBS5580_VOLTAGE_CTRL):
-				buf6[0] = 3;
-				buf6[1] = msg[0].buf[0];
-				tbs5580_op_rw(d->udev, 0x8a, 0, 0,
-						buf6, 2, TBS5580_WRITE_MSG);
+		if (!msg[0].len) {
+			ret = -EINVAL;
@@ -435 +416,36 @@
-
+		if (msg[0].addr == TBS5580_VOLTAGE_CTRL) {
+			if (msg[0].len != 1 || (msg[0].flags & I2C_M_RD)) {
+				ret = -EINVAL;
+				break;
+			}
+			command[0] = 3;
+			command[1] = msg[0].buf[0];
+			ret = tbs5580_op_rw(d->udev, 0x8a, 0, 0, command, 2,
+					    TBS5580_WRITE_MSG);
+			break;
+		}
+		if (msg[0].addr != 0x67 && msg[0].addr != 0x62 && msg[0].addr != 0x61)
+			break;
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
@@ -439,0 +456 @@
+unlock_ca:
@@ -441 +458 @@
-	return num;
+	return ret < 0 ? ret : num;
@@ -465,0 +483,2 @@
+	int ret;
+
@@ -469,4 +488,4 @@
-
-	i2c_transfer(&udev_adap->dev->i2c_adap, msg, 1);
-
-	return 0;
+	ret = i2c_transfer(&udev_adap->dev->i2c_adap, msg, 1);
+	if (ret < 0)
+		return ret;
+	return ret == 1 ? 0 : -EIO;
@@ -487,9 +506,7 @@
-		ret = tbs5580_op_rw(d->udev, 0x91, 0, 0,
-					ibuf, 1, TBS5580_READ_MSG);
-			if (ret < 0) {
-				err("read eeprom failed.");
-				return -1;
-			} else {
-				eepromline[i%16] = ibuf[0];
-				eeprom[i] = ibuf[0];
-			}
+		if (ret >= 0)
+			ret = tbs5580_op_rw(d->udev, 0x91, 0, 0, ibuf, 1,
+					    TBS5580_READ_MSG);
+		if (ret < 0)
+			return ret;
+		eepromline[i % 16] = ibuf[0];
+		eeprom[i] = ibuf[0];
@@ -512 +529 @@
-	struct i2c_adapter *adapter;
+	struct i2c_adapter *adapter = NULL;
@@ -536 +553,4 @@
-	if (!i2c_client_has_driver(client_demod))
+	if (!i2c_client_has_driver(client_demod)) {
+		if (!IS_ERR_OR_NULL(client_demod))
+			i2c_unregister_device(client_demod);
+		adap->fe_adap[0].fe = NULL;
@@ -537,0 +558,6 @@
+	}
+	if (!adapter || !adap->fe_adap[0].fe) {
+		i2c_unregister_device(client_demod);
+		adap->fe_adap[0].fe = NULL;
+		return -ENODEV;
+	}
@@ -540,0 +567 @@
+		adap->fe_adap[0].fe = NULL;
@@ -543 +570 @@
-	st->i2c_client_demod = client_demod;
+
@@ -570,3 +597,3 @@
-		module_put(client_demod->dev.driver->owner);
-		i2c_unregister_device(client_demod);
-		return -ENODEV;
+		if (!IS_ERR_OR_NULL(client_tuner))
+			i2c_unregister_device(client_tuner);
+		goto fail_demod;
@@ -576,6 +603,4 @@
-		module_put(client_demod->dev.driver->owner);
-		i2c_unregister_device(client_demod);
-		return -ENODEV;
-	}
-
-	st->i2c_client_tuner = client_tuner;
+		goto fail_demod;
+	}
+
+
@@ -592,2 +617,4 @@
-			return -ENODEV;
-		}
+		module_put(client_tuner->dev.driver->owner);
+		i2c_unregister_device(client_tuner);
+		goto fail_demod;
+	}
@@ -612,0 +640,2 @@
+	st->i2c_client_demod = client_demod;
+	st->i2c_client_tuner = client_tuner;
@@ -620,0 +650,7 @@
+
+fail_demod:
+	adap->fe_adap[0].fe2 = NULL;
+	module_put(client_demod->dev.driver->owner);
+	i2c_unregister_device(client_demod);
+	adap->fe_adap[0].fe = NULL;
+	return -ENODEV;
@@ -633,11 +669,18 @@
-	u8 *b, *p;
-	int ret = 0, i;
-	u8 reset;
-	const struct firmware *fw;
-	switch (dev->descriptor.idProduct) {
-	case 0x5580:
-		ret = request_firmware(&fw, tbs5580_properties.firmware, &dev->dev);
-		if (ret != 0) {
-			err("did not find the firmware file. (%s) "
-			"Please see linux/Documentation/dvb/ for more details "
-			"on firmware-problems.", tbs5580_properties.firmware);
+	int ret, i;
+	u8 reset = 1;
+
+	/* The DVB-USB core owns the firmware and releases it after this callback. */
+	if (!frmwr || !frmwr->size || frmwr->size > 0x10000 || frmwr->size % 0x40)
+		return -EINVAL;
+
+	ret = tbs5580_op_rw(dev, 0xa0, 0x7f92, 0, &reset, 1, TBS5580_WRITE_MSG);
+	if (ret < 0)
+		return ret;
+	ret = tbs5580_op_rw(dev, 0xa0, 0xe600, 0, &reset, 1, TBS5580_WRITE_MSG);
+	if (ret < 0)
+		return ret;
+
+	for (i = 0; i < frmwr->size; i += 0x40) {
+		ret = tbs5580_op_rw(dev, 0xa0, i, 0, (u8 *)frmwr->data + i,
+				    0x40, TBS5580_WRITE_MSG);
+		if (ret < 0)
@@ -645,41 +688,11 @@
-		}
-		break;
-	default:
-		fw = frmwr;
-		break;
-	}
-	info("start downloading TBS5580 firmware");
-	p = kmalloc(fw->size, GFP_KERNEL);
-	reset = 1;
-	/*stop the CPU*/
-	tbs5580_op_rw(dev, 0xa0, 0x7f92, 0, &reset, 1, TBS5580_WRITE_MSG);
-	tbs5580_op_rw(dev, 0xa0, 0xe600, 0, &reset, 1, TBS5580_WRITE_MSG);
-
-	if (p != NULL) {
-		memcpy(p, fw->data, fw->size);
-		for (i = 0; i < fw->size; i += 0x40) {
-			b = (u8 *) p + i;
-			if (tbs5580_op_rw(dev, 0xa0, i, 0, b , 0x40,
-					TBS5580_WRITE_MSG) != 0x40) {
-				err("error while transferring firmware");
-				ret = -EINVAL;
-				break;
-			}
-		}
-		/* restart the CPU */
-		reset = 0;
-		if (ret || tbs5580_op_rw(dev, 0xa0, 0x7f92, 0, &reset, 1,
-					TBS5580_WRITE_MSG) != 1) {
-			err("could not restart the USB controller CPU.");
-			ret = -EINVAL;
-		}
-		if (ret || tbs5580_op_rw(dev, 0xa0, 0xe600, 0, &reset, 1,
-					TBS5580_WRITE_MSG) != 1) {
-			err("could not restart the USB controller CPU.");
-			ret = -EINVAL;
-		}
-
-		msleep(100);
-		kfree(p);
-	}
-	return ret;
+	}
+
+	reset = 0;
+	ret = tbs5580_op_rw(dev, 0xa0, 0x7f92, 0, &reset, 1, TBS5580_WRITE_MSG);
+	if (ret < 0)
+		return ret;
+	ret = tbs5580_op_rw(dev, 0xa0, 0xe600, 0, &reset, 1, TBS5580_WRITE_MSG);
+	if (ret < 0)
+		return ret;
+	msleep(100);
+	return 0;
@@ -733,5 +746,2 @@
-	if (0 == dvb_usb_device_init(intf, &tbs5580_properties,
-			THIS_MODULE, NULL, adapter_nr)) {
-		return 0;
-	}
-	return -ENODEV;
+	return dvb_usb_device_init(intf, &tbs5580_properties,
+				   THIS_MODULE, NULL, adapter_nr);
SATVIEWER_PATCH
patch -l -p0 -i tbs5580.patch

# 8 x 4 KiB hold only about 5 ms of a transponder. Short delays then lose packets.
sed -i -e '/\.type = USB_BULK,/,/buffersize/{s/\.count = 8,/.count = 10,/;s/\.buffersize = 4096,/.buffersize = 188 * 512,/}' tbs5580.c
if ! grep -q 'count = 10,' tbs5580.c || ! grep -q 'buffersize = 188 \* 512,' tbs5580.c; then
    echo "tbs5580.c: USB-Puffer nicht gefunden" >&2
    exit 1
fi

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
# Kernels before 6.10 expect an I2C class as fourth argument.
sed -i '/^#include <linux\/i2c-mux.h>/a\
#if LINUX_VERSION_CODE < KERNEL_VERSION(6, 10, 0)\
#define i2c_mux_add_adapter(muxc, nr, id) (i2c_mux_add_adapter)(muxc, nr, id, 0)\
#endif' si2183.c
echo "obj-m += si2183.o" >> Makefile
MODULES="$MODULES si2183"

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

# Do not leave a registered frontend behind when the second registration fails.
cat > dvb-usb-dvb.patch <<'SATVIEWER_PATCH'
--- dvb-usb-dvb.c
+++ dvb-usb-dvb.c
@@ -299 +299 @@
-			return 0;
+			return ret ? ret : -ENODEV;
@@ -326,0 +327,3 @@
+				dvb_unregister_frontend(adap->fe_adap[i].fe);
+				dvb_frontend_detach(adap->fe_adap[i].fe);
+				adap->fe_adap[i].fe = NULL;
SATVIEWER_PATCH
patch -l -p0 -i dvb-usb-dvb.patch

# Validate that the initramfs contains the two modules built against one private DVB-USB ABI.
for source in tbs5580.c dvb-usb-init.c; do
    printf '\nMODULE_INFO(satviewer_dvb_usb_abi, "tbs-2ce787de-paired-v4");\n' >> "$source"
done

echo "ccflags-y := -I$KO -I$USB -I$FRONT -I$TUNER -include linux/version.h" >> Makefile

echo
echo "== Uebersetzen =="
make -C "$KBUILD" M="$KO" modules

DEST="$BUILD_ONLY/modules"
mkdir -p "$DEST"
for module in $MODULES; do
    cp "$KO/$module.ko" "$DEST/"
done
echo "Module liegen in $DEST"
