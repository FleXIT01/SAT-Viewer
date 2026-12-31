# Hardware und Treiber

**Physischer Betrieb ausgesetzt.** Nach einem Stillstand des Linux-Hosts ist die USB-Durchreichung
der TBS5580 in den normalen Startbefehlen gesperrt. Auf dem betroffenen Rechner die Box getrennt
lassen und keine TBS-Module am Host laden. Der Gasttest ohne USB bleibt verfügbar.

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

Für die TBS5580 auf aktuellen Ubuntu-Kerneln verwende den isolierten [VM-Test](#in-der-vm-testen).
Der Mini-Build für den Host verweigert die Installation, wenn bereits ein DVB-USB-Kern vorhanden ist.
TBS erweitert interne Strukturen, die der Gerätetreiber und der DVB-USB-Kern gemeinsam verwenden.

Ein früherer Host-Mini-Build hat das automatische Laden per `blacklist` in
`/etc/modprobe.d/satviewer-tbs.conf` gesperrt. Manuelles Laden kann diese Sperre umgehen.

Vor jedem Laden laufen Prüfungen, die ohne Laden auskommen:

- `vermagic` jedes Moduls muss exakt zum laufenden Kernel passen (`modinfo -F vermagic`),
- alle Abhängigkeiten aus `modinfo -F depends` müssen vorhanden sein,
- wenn `bpftool` und BTF verfügbar sind, vergleicht das Skript die Größe von
  `struct dvb_usb_device_properties`. Gleiche Größen garantieren keine kompatiblen verschachtelten
  Strukturen. Der VM-Test prüft deshalb zusätzlich die gemeinsame Herkunft der Module.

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

### In der VM testen

Der Viewer-Start mit der TBS5580 ist ausgesetzt. `./scripts/sat-viewer.sh --host-status` liest
den Host-Kernel und die USB-Geräteliste. Einstellungen und Aufnahmen früherer Läufe liegen im
Datenverzeichnis `/var/lib/satviewer-vm`.

Die Oberfläche kann für einen Funktionstest ohne angeschlossenen Tuner im Gast laufen.
`./scripts/sat-viewer.sh --ohne-tuner` speichert Testdaten unter `/var/lib/satviewer-vm-demo`.

Der experimentelle VFIO-Pfad reicht einen **dedizierten PCIe-xHCI-USB-Controller** an den
Gast durch. So bedient der Gast den USB-Controller selbst. Dieser Pfad setzt KVM, eine
eigene IOMMU-Gruppe und einen bereits an `vfio-pci` gebundenen Controller voraus.
SAT-Viewer prüft diese Voraussetzungen und verändert die Host-Konfiguration nicht.
Ein Controller für Tastatur, Maus oder andere Host-Geräte ist dafür ungeeignet.
Der Aufruf für ein entsprechend eingerichtetes Testsystem lautet
`./scripts/sat-viewer.sh --experimental-vfio=0000:03:00.0` mit dessen PCI-Adresse.
Die Abnahme an physischer Hardware steht aus.

Der Gast lädt die Module in seinem eigenen Kernel. Das Skript liest Kernel, Module und Firmware vom
Host und baut daraus ein temporäres RAM-Abbild. QEMU bekommt keine Host-Partition. Damit entfallen
die Datenträgeroptionen und die Abhängigkeit vom initramfs oder Dateisystem des Hosts.

Unter Ubuntu und Debian bereitet ein Befehl die VM-Tests vor und startet sie:

```bash
sudo ./scripts/tbs-test-vm.sh --setup
```

Das Setup installiert fehlende Werkzeuge aus den konfigurierten APT-Paketquellen. Für den Gast
baut es `dvb_usb` und `dvb_usb_tbs5580` aus demselben TBS-Quellstand. Beide bekommen dieselbe
Build-Kennung. Ein alter TBS-Treiber zusammen mit dem Ubuntu-Modul `dvb_usb` wird abgewiesen.
Der gemeinsame Build verwendet die passenden Kernel-Header in einem temporären Verzeichnis.
Fehlende TBS-Firmware lädt das Setup ebenfalls dorthin und prüft ihre SHA-256-Prüfsummen.
Die Modul- und Firmwareverzeichnisse des Hosts werden dabei nur gelesen.

Mit `--setup` ohne `--usb` läuft nur der erste VM-Test. Für bereits eingerichtete Umgebungen ist
`--check` eine reine Vorprüfung. Der Gast startet standardmäßig mit Softwareemulation.
`--kvm` aktiviert KVM mit Zugriff auf `/dev/kvm`. Im USB-Test wird die Box erst angehängt,
nachdem der Gast die Module für USB und DVB geladen hat.

Der erste Lauf meldet Erfolg, sobald alle Module im Gast geladen sind. Der USB-Lauf verlangt
das Satelliten-Frontend `/dev/dvb/adapter0/frontend1`. Bei einem fehlgeschlagenen Ladeschritt, einem Kernel-Fehler
oder einem Zeitlimit endet das Skript mit einem Fehlerstatus. Nach 30 Sekunden ohne Fortschritt
meldet es den letzten erreichten Schritt direkt im Terminal. Der serielle Mitschnitt bleibt unter
dem ausgegebenen Pfad `/var/tmp/satviewer-vm.*/vm.log` erhalten.
Mit `--keep` bleibt auch das RAM-Abbild erhalten.

Standardmäßig verwendet der Test die Version des laufenden Kernels. Mit
`--release=<version> --kernel=<datei>` kann eine andere passende Kombination gewählt werden.
`--module-root=<ordner>` wählt bei Bedarf einen separaten Modulbaum, der
`lib/modules/<version>/modules.dep.bin` enthält.

### Wenn der Rechner beim Laden hängt

Symptom: nach `--load` oder `sudo modprobe dvb_usb_tbs5580` friert der Rechner ein, nur ein Neustart
hilft. Der Kernel-Log liegt dann nicht mehr im laufenden System, aber oft in einer der beiden Senken:

```bash
sudo ls /sys/fs/pstore/                              # crash-dump des letzten Absturzes
sudo cat /sys/fs/pstore/dmesg-ramoops-0 | tail -60
sudo journalctl -k -b -1 | tail -60                  # vorherige Sitzung, falls persistent
```

Die Host-Prüfung mit `./scripts/sat-viewer.sh --host-status` liest den aktuellen Zustand.
Weitere Ladeversuche am betroffenen Rechner bleiben ausgesetzt.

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
curl -sSfLO https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/scripts/tbs-vm-runner.py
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
