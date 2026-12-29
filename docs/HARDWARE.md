# Hardware und Treiber

## TBS5580 unter Linux

Die TBS5580 (PCIe, DVB-S/S2) wird vom Mainline-Kernel nicht zuverlässig unterstützt. Nötig ist der
Treiberzweig von TBS:

```bash
git clone https://github.com/tbsdtv/linux_media.git --depth 1
cd linux_media
make
sudo make install
sudo depmod -a
sudo modprobe -r dvb_usb_v2   # falls geladen
sudo reboot
```

Nach dem Neustart prüfen:

```bash
dmesg | grep -i -E "dvb|tbs|frontend"
ls -l /dev/dvb/adapter0/
```

Erwartet werden `frontend0..n`, `demux0..n`, `dvr0..n` und – bei gestecktem Modul – `ca0`. Die vom Gerät
gemeldete Anzahl an Frontends und Demux-Geräten zeigt `satviewd probe`.

Typische Stolperstellen:

- **Kein `/dev/dvb`:** Treiber nicht geladen (`lsmod | grep -i tbs`), falsche Kernel-Version (TBS-Treiber
  bauen gegen die laufenden Kernel-Header, `linux-headers-$(uname -r)` installieren), Secure Boot blockiert
  das Modul.
- **Frontend vorhanden, kein Lock:** LNB-Versorgung, DiSEqC-Konfiguration und Frequenz prüfen. Test mit
  `satviewd tune 12692 H 22000` und Blick auf `satviewd status`.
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

1. CI-Slot an der TBS5580 (bzw. ein CI-Modul an der Karte),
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
satviewd probe               # welche Geräte existieren
satviewd tune 12692 H 22000  # Lock auf einem bekannten Transponder
satviewd status              # Lock, Signal, SNR, CAM
satviewd scan --mode=config  # Sendersuchlauf über die Starttransponder
satviewd services            # was gefunden wurde
```
