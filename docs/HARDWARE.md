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

### Wenn der Rechner nach der Treiberinstallation nicht mehr startet

Nach `depmod` lädt udev das Modul beim nächsten Start **von selbst**, sobald die Box am USB-Bus erscheint
(die Modul-Kennung passt zur Geräte-ID `734c:5580`). Hängt der Kernel dabei, startet der Rechner immer
wieder in denselben Hänger. Drei Wege heraus:

**a) Noch bootfähig (Textkonsole oder Recovery-Modus):**

```bash
sudo rm -f /lib/modules/$(uname -r)/extra/dvb-usb-tbs5580.ko \
           /lib/modules/$(uname -r)/extra/si2183.ko \
           /lib/modules/$(uname -r)/extra/si2157.ko \
           /lib/modules/$(uname -r)/extra/av201x.ko
sudo depmod -a
sudo reboot
```

**b) Start hängt, aber GRUB ist erreichbar:** im GRUB-Menü `e` drücken, an der `linux`-Zeile
`module_blacklist=dvb_usb_tbs5580,si2183,si2157,av201x` anhängen, `F10`. Danach Variante a) ausführen.

**c) Gar kein Start mehr:** von einem Live-System oder der zweiten Installation booten, die Root-Partition
einbinden und dort aufräumen:

```bash
sudo mount /dev/nvme0n1p2 /mnt          # die eigene Root-Partition
sudo rm -f /mnt/lib/modules/*/extra/dvb-usb-tbs5580.ko /mnt/lib/modules/*/extra/si2183.ko \
            /mnt/lib/modules/*/extra/si2157.ko /mnt/lib/modules/*/extra/av201x.ko
sudo depmod -a -b /mnt
```

Das Skript verhindert diesen Fall inzwischen selbst: es lädt nichts, und es legt
`/etc/modprobe.d/satviewer-tbs.conf` mit einer `blacklist`-Zeile an, damit udev das Modul nicht automatisch
zieht. `--remove` löscht Module und Sperre wieder.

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

Der kürzeste und robusteste Weg ist der Mini-Build: es wird **nur der Gerätetreiber** übersetzt, alles
andere kommt aus dem laufenden Kernel.

```bash
sudo ./scripts/tbs-driver.sh            # übersetzen und installieren, nichts laden
sudo ./scripts/tbs-driver.sh --load     # zusätzlich laden
```

Das Skript lädt **von sich aus nichts**. Grund: ein Gerätetreiber, der zum laufenden Kernel nicht
passt, kann den Rechner aufhängen – dann hilft nur ein Neustart. Laden deshalb bewusst und möglichst von
einer Textkonsole aus (`Ctrl+Alt+F3`), damit die Grafikoberfläche nicht mitgeht. Zusätzlich sperrt das
Skript das automatische Laden per `blacklist` in `/etc/modprobe.d/satviewer-tbs.conf`; ein ausdrückliches
`modprobe` funktioniert trotzdem.

Vor jedem Laden laufen Prüfungen, die ohne Laden auskommen:

- `vermagic` jedes Moduls muss exakt zum laufenden Kernel passen (`modinfo -F vermagic`),
- alle Abhängigkeiten aus `modinfo -F depends` müssen vorhanden sein,
- wenn `bpftool` und BTF verfügbar sind: `struct dvb_usb_device_properties` muss im Kernel und im Modul
  gleich groß sein – genau die Stelle, an der ein Treiber sonst in fremden Speicher schreibt.

Schlägt eine Prüfung fehl, verweigert `--load` den Dienst.

Das Skript legt die Firmware ab (falls nötig), holt `linux_media` nach `/usr/src/tbsdriver`, prüft mit
`modinfo`, welche Bausteine der Kernel schon hat (`dvb_core`, `dvb_usb`, `si2183`, `si2157`, `av201x`) und
übersetzt in `/usr/src/tbsdriver/ko` nur das, was fehlt: `tbs5580.c` und gegebenenfalls `si2183.c`,
`si2157.c`, `av201x.c` sowie den `dvb_usb`-Kern. Danach liegen die Module in
`/lib/modules/$(uname -r)/extra`, `depmod` läuft, die Bausteine werden geladen und zuletzt
`dvb_usb_tbs5580`.

Zwei kleine Anpassungen bringt das Skript mit, weil TBS eigene Kernel-Schnittstellen voraussetzt:

- **`si2183.c`**: TBS erweitert `struct dvb_frontend_ops` um `set_property`, `spi_read`, `spi_write`,
  `eeprom_read` und `eeprom_write`. Im Kernel gibt es diese Felder nicht, der Bau bricht dort ab. Der
  Patch entfernt die fünf Einträge samt der zugehörigen Funktionen – sie bedienen nur EEPROM-/ECP3-Zugriffe
  der USB-Bridge, nicht das Tuning.
- **`av201x.h`**: der Header enthält einen `static inline`-Platzhalter für `av201x_attach`, solange
  `IS_REACHABLE(CONFIG_MEDIA_TUNER_AV201X)` im Kernel falsch ist. Beim Mitbauen kollidiert der Platzhalter
  mit der echten Definition; der Patch lässt nur die Deklaration stehen.

Beide Patches werden im Skript als Diff mitgeführt; `patch` muss installiert sein (`apt install patch`).

Warum nicht `make allyesconfig` wie in der TBS-Anleitung: dabei wird der komplette Media-Teilbaum gebaut,
also auch hunderte V4L2-Kamera- und Sensor-Treiber. Unter neuen Kerneln brechen genau die zuerst
(`from_timer` entfernt, `__set_flex_counter`, unvollständiger `__kernel_timespec`, `bin2hex`), und
`dvb-core` selbst stolpert über entfallene Timer-Helfer. Für die Box braucht es davon nichts.

Weitere Modi:

```bash
sudo ./scripts/tbs-driver.sh --full              # media_build mit minimaler DVB-Konfiguration
sudo ./scripts/tbs-driver.sh --tbs-installer     # nur das TBS-Skript drv-tbs.sh
```

`--full` ist der Rückfall, wenn der Kernel kein `dvb_core` mitbringt; dort baut media_build zusätzlich
`dvb-core`. `--tbs-installer` ist der offizielle Weg von TBS: das Skript sucht auf `tbsiptv.com` nach
einer Datei `tbsdvb_v*.tar.bz2` und endet mit „Unable to find a matching file on the page“, solange die
TBS-Suche diese Datei nicht mehr ausliefert.

Dasselbe Skript gibt der Daemon aus, wenn kein Klon zur Hand ist:

```bash
satviewd drivers --script | sudo sh
```

### In der VM testen – der Host bleibt unberührt

Ein **Container** hilft hier nicht: Container teilen den Kernel des Hosts, ein `modprobe` darin lädt das
Modul in das laufende System. Isolation gibt es nur mit einer VM, die einen eigenen Kernel bootet.

```bash
sudo ./scripts/tbs-test-vm.sh --check          # Voraussetzungen prüfen
sudo ./scripts/tbs-test-vm.sh --print          # nur den QEMU-Aufruf anzeigen
sudo ./scripts/tbs-test-vm.sh                  # Module im Gast ohne USB-Gerät laden
sudo ./scripts/tbs-test-vm.sh --usb            # VM mit der Box starten
sudo ./scripts/tbs-test-vm.sh --usb --keep     # Overlay nach dem Lauf behalten
```

Voraussetzungen: `qemu-system-x86`, `qemu-utils`, `/dev/kvm` (Virtualisierung im BIOS aktiv), rund 2 GB
Platz unter `/var/tmp`.

Was das Skript macht:

- Es legt ein QCOW2-**Overlay** über die eigene Root-Partition (`--disk=/dev/…` überschreibt die
  Erkennung). Schreibzugriffe der VM landen nur im Overlay; die echte Partition wird nicht verändert, das
  Overlay wird am Ende gelöscht.
- Es bootet den **laufenden Kernel aus `/boot`** mit `rd.break=pre-mount` und hängt den Kernel-Log an
  die serielle Konsole. Der Mitschnitt liegt in `/var/tmp/satviewer-vm/vm-*.log`.
- Die VM sucht die Wurzel **nicht** über `root=UUID=…`: sie bleibt kontrolliert im initramfs stehen,
  hängt das Overlay selbst ein (`/dev/vda`, `/dev/nvme0n1` bzw. `/dev/sda`, je nach `--bus=`) und bindet
  das vollständige Modulverzeichnis inklusive Abhängigkeitsindex sowie das Firmwareverzeichnis in das
  Gast-initramfs ein. `modprobe` läuft dort direkt und nutzt diese Dateien.
- Der Datenträger-Bus wird aus der Root-Platte des Hosts abgeleitet (`nvme*` → `nvme`, `sd*` → `sata`,
  sonst `virtio`), weil ein hostonly-initramfs nur die Treiber der eigenen Platte mitbringt.
- In der VM wird die Leiter abgearbeitet: `si2183`, `si2157`, `av201x`, `dvb_usb_tbs5580`, danach
  `/dev/dvb` und `dmesg`. Hängt die VM, betrifft das nur die VM – der Host läuft weiter, und der
  Kernel-Oops steht im Mitschnitt.
- Mit `--usb` wird die Box per USB-Passthrough durchgereicht (`usb-host,vendorid=0x734c,productid=0x5580`).
  Ohne `--usb` lässt sich immerhin prüfen, ob die Module laden, ohne dass ein Gerät angesprochen wird.

Das Skript wertet den Mitschnitt am Ende selbst aus: `Ergebnis der Ladeleiter` zeigt für jedes Modul
`ok` oder `fehler`, und bei einem Abbruch nennt es die nächste Option.

| Meldung im Mitschnitt | Ursache | Abhilfe |
| --- | --- | --- |
| `kein Datentraeger sichtbar` | initramfs hat keinen Treiber für den gewählten Bus | `--bus=nvme`, `--bus=sata` oder `--bus=virtio` |
| `hinweis  initramfs nennt keinen …-Treiber` | Vorabprüfung: das initramfs bringt den Busteiber nicht mit (hostonly) | `--bus=` passend zur Platte wählen |
| `Datentraeger nicht einhaengbar` | falsche Partition oder fremdes Dateisystem | `--disk=/dev/nvme0n1p2` (bzw. `/dev/sda2`) |
| `SATVIEWER-VM: start` fehlt | Das Gastskript hat an der VM-Konsole noch nicht begonnen | `--boot-timeout=90`, Kernel/Initrd mit `--kernel=`/`--initrd=` prüfen |
| Modulindex für den gestarteten Kernel fehlt | Kernel und Modulverzeichnis auf der eingebundenen Partition passen nicht zusammen oder der Index fehlt | Im Protokoll Kernelversion und die mit `--disk=`, `--kernel=` und `--initrd=` gewählten Dateien prüfen |
| Ladeleiter bleibt mitten in einem Schritt stehen | genau der gesuchte Hänger, der Host läuft weiter | Zeilen davor im Mitschnitt lesen (Call Trace) |

Reicht das nicht, den Kernel-Aufruf vollständig selbst setzen:

```bash
sudo ./scripts/tbs-test-vm.sh --usb --cmdline="root=/dev/vda ro console=ttyS0,115200 rd.break=pre-mount rd.shell=1"
```

Grenzen: die VM prüft den Treiber, nicht die Weboberfläche; für DVB-Empfang muss die Box durchgereicht
sein und darf am Host von keinem Treiber belegt sein (bei fehlendem `/dev/dvb` ist sie frei).

### Wenn der Rechner beim Laden hängt

Symptom: nach `--load` oder `sudo modprobe dvb_usb_tbs5580` friert der Rechner ein, nur ein Neustart
hilft. Der Kernel-Log liegt dann nicht mehr im laufenden System, aber oft in einer der beiden Senken:

```bash
sudo ls /sys/fs/pstore/                              # crash-dump des letzten Absturzes
sudo cat /sys/fs/pstore/dmesg-ramoops-0 | tail -60
sudo journalctl -k -b -1 | tail -60                  # vorherige Sitzung, falls persistent
```

Danach in dieser Reihenfolge eingrenzen, damit nicht jedes Mal der ganze Rechner neu startet:

```bash
sudo modprobe si2183        # berührt das Gerät nicht
sudo modprobe si2157
sudo modprobe av201x
sudo modprobe dvb_usb_tbs5580   # dieser Schritt spricht die Box an
```

Hängt es schon bei `si2183`, liegt es am I2C-/Frontend-Teil. Hängt es erst beim Gerätetreiber, liegt es
im USB-Teil (Firmware-Upload, Bulk-Transfers, CI-Anbindung). Zum Aufräumen:

```bash
sudo ./scripts/tbs-driver.sh --remove
```

### Wenn der Mini-Build scheitert

Reihenfolge:

1. **Fehlermeldung ansehen:** der Mini-Build übersetzt wenige Dateien, die Ausgabe ist kurz. Häufig fehlt
   nur ein Include, oder eine Kernel-Schnittstelle hat sich verschoben.
2. **`--full`:** baut `dvb-core` mit, falls der Kernel keins mitbringt.
3. **Kernel bis 6.14 booten:** dort ist der TBS-Quellstand gepflegt; unter Ubuntu zum Beispiel ein 6.8 aus
   einer zweiten Installation oder ein Mainline-Kernel von `kernel.ubuntu.com/mainline`.
4. **Userspace-Treiber:** der einzige Weg ganz ohne Kernelmodul; siehe `docs/ROADMAP.md` (M8).

### Wenn `git pull` scheitert

Meldungen wie „Objektdatei .git/objects/… ist leer", „Index-Datei ist kleiner als erwartet" oder
„fatal: fetch-pack: ungültige index-pack Ausgabe" heißen: der Klon ist beschädigt. Kommt das mehrfach vor,
ist meist die Platte voll oder die SSD in Ordnung zweifelhaft – deshalb zuerst nachsehen:

```bash
df -h /            # freier Platz
df -i /            # freie Inodes
systemd-analyze blame >/dev/null 2>&1 || true
sudo smartctl -H /dev/nvme0n1     # falls smartmontools installiert ist
```

Platz schaffen, falls nötig: `/usr/src/tbsdriver` belegt rund 1,5 GB (`sudo rm -rf /usr/src/tbsdriver`,
das Skript klont nur `linux_media` erneut).

Danach neu holen. Eigene Commits gehen dabei nicht verloren, solange sie auf GitHub liegen:

```bash
cd ~
mv SAT-Viewer SAT-Viewer.alt
git clone https://github.com/FleXIT01/SAT-Viewer.git
cd SAT-Viewer && cargo build --release
```

Ohne Git, wenn der Klon partout nicht will – die beiden Skripte einzeln holen:

```bash
mkdir -p ~/tbs-tools && cd ~/tbs-tools
curl -sSfLO https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/scripts/tbs-driver.sh
curl -sSfLO https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/scripts/tbs-test-vm.sh
chmod +x tbs-driver.sh tbs-test-vm.sh
sh -n tbs-driver.sh && sh -n tbs-test-vm.sh && echo "Skripte in Ordnung"
```

Beide Skripte arbeiten eigenständig und brauchen keinen Klon.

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
