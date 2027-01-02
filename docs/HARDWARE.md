# Hardware und Treiber

**Hostbetrieb ausgesetzt.** SAT-Viewer sperrt die Installation und das Laden der TBS-Module am Host.
Der Gasttest ohne USB bleibt verfügbar. Der Einzelgerätetest ist experimentell.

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
3. Der Gast verwendet einen festgelegten TBS-Quellstand mit Anpassungen für aktuelle Kernel.
   Der gemeinsame Build umfasst den Gerätetreiber und den dazugehörigen DVB-USB-Kern.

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

Frühere Installationen können eine Sperre in `/etc/modprobe.d/satviewer-tbs.conf` hinterlassen.
Diese verhindert das automatische Laden über die Gerätekennung. Ein manueller Modulaufruf kann
die Sperre umgehen. Der aktuelle Gast-Build verändert diese Datei und den Host-Modulbaum nicht.

### Erster Schritt: prüfen statt raten

```bash
satviewd doctor
```

Der Befehl prüft in dieser Reihenfolge und sagt zu jedem Punkt, was zu tun ist: Kernelversion, USB-Gerät
(`734c:5580`, dazu Cypress-FX2 `04b4:8613`), geladene DVB-Module, Firmware in `/lib/firmware`, vorhandene
`/dev/dvb`-Geräte, Lesbarkeit für den angemeldeten Benutzer, Secure Boot und die letzten TBS-Meldungen aus
`dmesg`. Mit `satviewd doctor --verbose` kommt die vollständige USB-Geräteliste dazu – nützlich, um
den erkannten Zustand zu prüfen. Denselben Bericht gibt die Weboberfläche unter
*Einstellungen → Umgebung prüfen*.

### Treiber für den Gast bauen

`scripts/tbs-driver.sh` und das in `satviewd drivers --script` eingebettete Skript unterstützen
nur den Build in einem neuen Verzeichnis. Das VM-Setup übernimmt diesen Schritt automatisch.
Die früheren Host-Optionen `--load`, `--full`, `--tbs-installer` und `--remove` brechen vor
Änderungen am System ab. Auch der direkte Start von `satviewd` sperrt DVB-Zugriffe, wenn
`dvb_usb_tbs5580` am Host geladen ist.

### In der VM testen

Der reguläre Start `./scripts/sat-viewer.sh` übergibt die Box an den Gast und fragt davor einmalig
nach. `./scripts/sat-viewer.sh --host-status` liest
den Host-Kernel und die USB-Geräteliste. Einstellungen und Aufnahmen früherer Läufe liegen im
Datenverzeichnis `/var/lib/satviewer-vm`.

Die Oberfläche kann für einen Funktionstest ohne angeschlossenen Tuner im Gast laufen.
`./scripts/sat-viewer.sh --ohne-tuner` speichert Testdaten unter `/var/lib/satviewer-vm-demo`.

### USB-Einzelgerät testen

`./scripts/tbs-test-vm.sh --check --usb-test` ermittelt die Box anhand der USB-Kennung
`734c:5580` über sysfs. Die Vorprüfung öffnet das Gerät nicht. Sie prüft ausschließlich
die USB-Seite, die VM-Voraussetzungen prüft das Setup.

`./scripts/sat-viewer.sh --usb-test` baut den Gast und startet zunächst den Test ohne USB.
Der zweite Start erfordert ein interaktives Terminal und die Eingabe von `TEST`. Das Skript
prüft das Gerät erneut und übergibt es anhand der Kennung `734c:5580` an QEMU, unabhängig vom Anschluss.
Bei mehreren Boxen, einer gebundenen Schnittstelle oder einem geladenen Host-Treiber
bricht der Test ab. Die Testdaten liegen in `/var/lib/satviewer-vm-usb-test`.

**Risiko bei physischer Hardware.** Der frühere Stillstand ist ungeklärt. Der Host
bedient weiterhin den USB-Controller. QEMU blockiert Gast-Resets, kann das Gerät aber
beim Beenden selbst zurücksetzen. Empfang, Umschalten, Aufnahme und ORF 2 HD über das
CI-Modul wurden am 2. Jänner 2027 in der VM kurz bestätigt, ein Dauertest steht aus.
Solange geschaut oder aufgenommen wird, muss das Terminal mit der VM offen bleiben.

### Test mit einem dedizierten Controller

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

`--check` prüft die Voraussetzungen. Der Gast startet standardmäßig mit Softwareemulation.
`--kvm` aktiviert KVM mit Zugriff auf `/dev/kvm`. Die Optionen `--usb` und `--experimental-usb`
brechen vor dem Setup ab.

Der erste Lauf meldet Erfolg, sobald alle Module im Gast geladen sind. Der Hardwaretest
verlangt das Satelliten-Frontend `/dev/dvb/adapter0/frontend1`. Bei einem fehlgeschlagenen
Ladeschritt, einem Kernel-Fehler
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

### Wenn der Gast-Build scheitert

Die Ausgabe des Setups nennt den fehlgeschlagenen Schritt. Prüfe, ob die Kernel-Header zur
gewählten Version passen und der Modulbaum `dvb_core` enthält.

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

Danach neu holen. Eigene Commits gehen dabei nicht verloren, solange sie auf GitHub liegen:

```bash
cd ~
mv SAT-Viewer SAT-Viewer.alt
git clone https://github.com/FleXIT01/SAT-Viewer.git
cd SAT-Viewer && cargo build --release
```

Die drei VM-Skripte lassen sich auch einzeln herunterladen:

```bash
mkdir -p ~/tbs-tools && cd ~/tbs-tools
curl -sSfLO https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/scripts/tbs-driver.sh
curl -sSfLO https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/scripts/tbs-test-vm.sh
curl -sSfLO https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/scripts/tbs-vm-runner.py
chmod +x tbs-driver.sh tbs-test-vm.sh
sh -n tbs-driver.sh && sh -n tbs-test-vm.sh && echo "Skripte in Ordnung"
```

Der VM-Test benötigt alle drei Dateien im selben Verzeichnis.

### Typische Stolperstellen

- **Kein `/dev/dvb` am Host:** Bei gesperrtem TBS-Treiber ist das der erwartete Zustand.
- **`/dev/dvb` vorhanden, aber „Permission denied“:** Der Benutzer muss in der Gruppe `video` sein
  (`sudo usermod -aG video $USER`, danach neu anmelden). `satviewd doctor` prüft das mit.
- **Kein Lock trotz Lock-fähigem Frontend:** LNB-Versorgung, DiSEqC-Konfiguration und Frequenz prüfen.
  Test mit `satviewd tune 12692 H 22000` und Blick auf `satviewd status`.
- **Wenig Demux-Geräte:** `demux_base` in der Konfiguration so setzen, dass genug Geräte für PAT, PMT, PCR
  und die Elementarströme frei sind.
- **Nur ein Adapter sichtbar, obwohl mehrere Tuner:** TBS legt je Tuner einen eigenen Adapter an; mit
  `adapter` in der Konfiguration wird ausgewählt.

## LNB und DiSEqC

Standardwerte: unteres Band 9,75 GHz, oberes Band 10,6 GHz, Umschaltung bei 11,7 GHz, 13 V für vertikal,
18 V für horizontal. Unicable und Multischalter mit anderen Grenzen lassen sich in der Konfiguration ändern:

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
