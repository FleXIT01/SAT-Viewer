# Hardware und Treiber

## TBS5580 unter Linux

Die TBS5580 ist eine **USB-Box**, keine PCIe-Karte: Cypress-FX2-Bridge, Silicon-Labs-Si2183-Demodulator,
Airoha-AV2018-Tuner, DVB-S/S2/S2X und ein CI-Schacht. Daraus folgen drei Dinge, die man wissen muss:

1. Der Treiber ist **nicht im Mainline-Kernel** (dort fehlt der Gerätetreiber `dvb-usb-tbs5580`; der
   Si2183-Demodulator ist vorhanden, die Geräteanbindung nicht). Ohne TBS-Treiber erscheint die Box am
   USB-Bus, aber es entsteht kein `/dev/dvb`.
   Die Box meldet sich als **`734c:5580`** (`734c` ist die USB-Hersteller-Kennung von TBS; `544d` ist die
   Kennung der TBS-PCIe-Karten und hier falsch). Im Bootloader-Zustand, also vor geladener Firmware, kann
   sie als Cypress-FX2 `04b4:8613` auftauchen.
2. Sie braucht **zwei Firmware-Dateien**: `dvb-usb-id5580.fw` (FX2-Controller) und
   `dvb-demod-si2183-b60-01.fw` (Si2183). Fehlt eine, lädt das Modul nicht.
3. Der Quellbaum deckt Kernel **4.19 bis 6.14** ab. Für Kernel **6.8 bis 7.0** nennt TBS zusätzlich den
   Installer `drv-tbs.sh`. Meldet der „Unable to find a matching file on the page“, kommt der Fehler aus
   dem TBS-Skript beziehungsweise von der TBS-Downloadseite – nicht aus dem Kernel. Dann hilft die
   Diagnose `sh -x drv-tbs.sh`, das Offline-Paket der Downloadseite oder der Quellbau.

### Erster Schritt: prüfen statt raten

```bash
satviewd doctor
```

Der Befehl prüft in dieser Reihenfolge und sagt zu jedem Punkt, was zu tun ist: Kernelversion, USB-Gerät
(`734c:5580`, dazu Cypress-FX2 `04b4:8613`), geladene DVB-Module, Firmware in `/lib/firmware`, vorhandene
`/dev/dvb`-Geräte, Lesbarkeit für den angemeldeten Benutzer, Secure Boot und die letzten TBS-Meldungen aus
`dmesg`. Mit `satviewd doctor --verbose` kommt die vollständige USB-Geräteliste dazu – nützlich, um
vor und nach dem Einstecken zu vergleichen. Denselben Bericht gibt die Weboberfläche unter
*Einstellungen → Umgebung prüfen*.

### Treiber installieren

Der kürzeste Weg: SAT-Viewer schreibt das Skript selbst, passend zum laufenden Kernel.

```bash
satviewd drivers             # Erklärung und Skript anzeigen
satviewd drivers --script | sudo sh
```

Das Skript versucht zuerst den TBS-Installer `drv-tbs.sh` (laut TBS für Kernel 6.8 bis 7.0 gedacht) und
baut erst danach aus den Quellen: Header prüfen, `media_build` + `linux_media` klonen, **minimale
DVB-Konfiguration** schreiben, bauen, installieren. Zum Schluss legt es die Firmware nur ab, wenn sie fehlt,
lädt `dvb_usb_tbs5580` und prüft `734c:5580` sowie `/dev/dvb` nach. Scheitert der Installer, steht die
Diagnose `sh -x /tmp/drv-tbs.sh` direkt in der Ausgabe.

Warum minimale Konfiguration statt `make allyesconfig`: das TBS-Rezept baut damit das komplette
Media-Teilbaum mit, also hunderte V4L2-Kamera- und Sensor-Treiber (ccs, adv7xxx, cx25840, max2175 …).
Unter neuen Kerneln brechen genau diese zuerst (`__set_flex_counter`, unvollständiger
`__kernel_timespec`, `bin2hex`), obwohl für die Box nur DVB gebraucht wird. Gebaut werden deshalb nur
`dvb-core`, `dvb-usb`, `si2183`, `av201x` und `dvb-usb-tbs5580`.

Von Hand, Kernel 6.8 bis 6.14 (der bequeme Weg, mit Root-Rechten):

```bash
curl -sSf https://www.tbsdtv.com/download/document/linux/drv-tbs.sh | sh
```

Ältere Kernel, oder wenn der Installer nicht passt, aus den Quellen:

```bash
sudo apt install build-essential linux-headers-$(uname -r)   # Debian/Ubuntu
mkdir -p ~/tbsdriver && cd ~/tbsdriver
git clone https://github.com/tbsdtv/media_build.git
git clone --depth=1 https://github.com/tbsdtv/linux_media.git -b latest ./media
cd media_build
make dir DIR=../media
make -j"$(nproc)"
sudo make install
```

### Firmware installieren

```bash
wget http://www.tbsdtv.com/download/document/linux/tbs-tuner-firmwares_v1.0.tar.bz2
sudo tar jxvf tbs-tuner-firmwares_v1.0.tar.bz2 -C /lib/firmware/
```

Danach neu starten (oder `sudo depmod -a && sudo modprobe dvb_usb_tbs5580`).

### Wenn Installer und Quellbau scheitern

Reihenfolge, die sich in der Praxis bewährt hat:

1. **Installer noch einmal, mit Diagnose:** `sh -x /tmp/drv-tbs.sh`. Das Skript sucht auf
   `tbsiptv.com` nach einer Datei `tbsdvb_v*.tar.bz2`; finden sich auf der Suchseite keine Einträge mehr,
   endet es mit „Unable to find a matching file on the page“. Das ist ein Fehler auf TBS-Seite; ein
   manueller Download von [tbsdtv.com/download](https://www.tbsdtv.com/download/index.html?path=0_4)
   (Abschnitt TBS5580, Linux Driver) führt zum Ziel.
2. **Offline-Paket:** TBS bietet ein „Open Source Linux Driver Offline Package“ an; es deckt je nach
   Ausgabe 4.19 bis 6.12 ab.
3. **Kernel bis 6.14 booten:** unter Ubuntu zum Beispiel ein vorhandenes 6.8 aus einer zweiten
   Installation oder ein Mainline-Kernel von `kernel.ubuntu.com/mainline`. Danach `satviewd drivers
   --script | sudo sh`.
4. **Userspace-Treiber:** der einzige Weg, der ohne Kernelmodul und damit unabhängig von der
   Kernelversion funktioniert. Siehe `docs/ARCHITEKTUR.md` und `docs/ROADMAP.md` (M8).

### Nach dem Neustart

```bash
lsusb -d 734c:5580              # Gerät am Bus?
lsmod | grep -i dvb             # Modul geladen?
ls -l /dev/dvb/adapter0/        # frontend0, demux0..n, dvr0..n, ca0
dmesg | grep -i -E "tbs|si2183|firmware"
satviewd probe                  # was SAT-Viewer sieht
```

Erwartet werden `frontend0`, mehrere `demuxN`, `dvrN` und – bei gestecktem Modul – `ca0`. Wie viele
Frontends und Demux-Geräte die Box meldet, zeigt `satviewd probe`.

### Typische Stolperstellen

- **`lsusb` zeigt die Box, aber kein `/dev/dvb`:** Treiber fehlt oder passt nicht zum Kernel. `satviewd
  doctor` zeigt, ob Module geladen sind; bei Kernel neuer als 6.14 den TBS-Installer benutzen.
- **Modul lädt nicht, `dmesg` meldet „firmware ... not found“:** Firmware-Schritt oben nachholen.
- **`/dev/dvb` vorhanden, aber „Permission denied“:** Der Benutzer muss in der Gruppe `video` sein
  (`sudo usermod -aG video $USER`, danach neu anmelden). `satviewd doctor` prüft das mit.
- **Secure Boot aktiv:** Selbst gebaute Module werden ohne Signatur nicht geladen (`mokutil --sb-state`).
  Entweder signieren oder Secure Boot im BIOS abschalten.
- **Kein Lock trotz Lock-fähigem Frontend:** LNB-Versorgung, DiSEqC-Konfiguration und Frequenz prüfen.
  Test mit `satviewd tune 12692 H 22000` und Blick auf `satviewd status`.
- **Wenig Demux-Geräte:** `demux_base` in der Konfiguration so setzen, dass genug Geräte für PAT, PMT, PCR
  und die Elementarströme frei sind.
- **Nur ein Adapter sichtbar, obwohl mehrere Tuner:** TBS legt je Tuner einen eigenen Adapter an; mit
  `adapter` in der Konfiguration wird ausgewählt.

## LNB und DiSEqC

Standardwerte: unteres Band 9,75 GHz, oberes Band 10,6 GHz, Umschaltung bei 11,7 GHz, 13 V für horizontal,
18 V für vertikal. Unicable und Multischalter mit anderen Grenzen lassen sich in der Konfiguration ändern:

```json
{
  "lnb": { "low_band_hz": 9750000000, "high_band_hz": 10600000000, "switch_hz": 11700000000 }
}
```

DiSEqC wird pro Transponder über `diseqc` gesteuert: `"none"`, `"burst_a"`, `"burst_b"` oder
`{"switch": 0}` bis `{"switch": 3}` (bzw. `{"Switch": 0}` – Zahlen werden als Port interpretiert).
Bursts werden vor dem Tuning gesendet, `switch` als DiSEqC-1.0-Befehl.

## ORF und das CI-Modul

ORF sendet verschlüsselt (ORF DIGITAL, heute CI/CI+). Zum Empfang nötig:

1. der CI-Schacht der TBS5580 mit passendem Modul,
2. passendes CI+-Modul für die ORF-Karte,
3. eine gültige, freigeschaltete ORF-Karte.

Der Daemon zeigt den Zustand des Slots mit `satviewd ci`:

```
CI-Slot 0: Modul gesteckt, bereit, Typ 2
```

- `Modul leer`: nichts gesteckt – verschlüsselte Sender bleiben dunkel, werden aber gefunden und als `CAM`
  markiert.
- `gesteckt, nicht bereit`: Modul initialisiert noch, Karte sitzt nicht richtig oder ist nicht freigeschaltet.
- `bereit`: Das Modul übernimmt die Entschlüsselung. SAT-Viewer reicht den Transportstrom durch.

**Was SAT-Viewer nicht macht:** keine Schlüsselverwaltung, kein Softcam, kein Cardsharing, keine
Umgehung von CI+-Vorgaben. Freie Programme auf Astra 19,2° Ost laufen ohne Karte und ohne Modul.

## Astra 19,2° Ost: Starttransponder

Die eingebaute Startliste enthält Richtwerte; ein Suchlauf über die NIT ersetzt sie durch die tatsächlich
gefundenen Transponder, und `satviewd services` zeigt anschließend alle Sender. Die Werte sind bewusst als
Startpunkt gedacht und über `transponders` in der Konfiguration austauschbar:

```json
{
  "transponders": [
    {
      "frequency_hz": 12692000000,
      "symbol_rate": 22000000,
      "polarization": "horizontal",
      "fec": "f5_6",
      "modulation": "auto",
      "system": "dvb_s",
      "roll_off": "auto",
      "pilot": "auto",
      "inversion": "auto",
      "orbital_position_tenths": 192
    }
  ]
}
```

Ein Sendersuchlauf ohne vorherige Kenntnis eines Transponders ist über die Startliste abgedeckt; fehlt ein
Lock auf allen Starttranspondern, ist die Ursache fast immer die Hardware (LNB, Verkabelung, Treiber) und
nicht die Software.

## Windows

Für Windows liefert TBS BDA-Treiber; der Geräte-Manager zeigt danach „BDA Source“-Filter. SAT-Viewer kann
diese Geräte noch nicht ansprechen (siehe `docs/ARCHITEKTUR.md`, Abschnitt Windows-Backend). Der Daemon
läuft unter Windows und kann die Senderdatenbank verwalten und die Weboberfläche ausliefern, aber kein
Tuner wird angesprochen.

## Empfang prüfen, ohne Hardware zu glauben

```bash
satviewd doctor              # Treiber, Firmware, Geräte, Rechte
satviewd probe               # welche Geräte existieren
satviewd tune 12692 H 22000  # Lock auf einem bekannten Transponder
satviewd status              # Lock, Signal, SNR, CAM
satviewd scan --mode=config  # Sendersuchlauf über die Starttransponder
satviewd services            # was gefunden wurde
```
