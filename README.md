# SAT-Viewer

Freier DVB-S/S2-Satelliten-Client für Linux und Windows – als Alternative zu DVBViewer gebaut, mit der
TBS5580 als Zielhardware. Verschlüsselte Programme (z. B. ORF) laufen ausschließlich über ein echtes
CI/CAM-Modul mit gültiger Karte; SAT-Viewer selbst entschlüsselt nichts.

**Status: Prototyp 0.1.** Für Linux gibt es einen VM-Starter für die TBS5580. Der Windows-Pfad (BDA)
listet die in Windows registrierten BDA-Tuner auf. Tuning und Empfang sind offen.
Die Weboberfläche zeigt das laufende Programm direkt im Browser (MPEG-TS wird im Daemon zu fragmented MP4 umgepackt und über Media Source Extensions abgespielt). Ein externer Player bleibt
als Ausweichweg für Formate, die der Browser nicht kann.

## TBS5580 unter Linux

Nach einem Stillstand des Linux-Hosts sind die Installation und das Laden der TBS-Treiber am Host
gesperrt. Der reguläre Start mit Hardware bleibt ausgesetzt.
Die Host-Prüfung liest den Kernel- und USB-Zustand, ohne eine VM zu starten:

```bash
./scripts/sat-viewer.sh --host-status
```

Einstellungen, Senderliste, Timer und Aufnahmen aus vorherigen Läufen liegen unter
`/var/lib/satviewer-vm`. `./scripts/sat-viewer.sh --ohne-tuner` startet die Oberfläche im
Gast mit einem eigenen Testdatenverzeichnis.

Die [USB-Vorprüfung](docs/HARDWARE.md#usb-einzelgerät-testen) findet die Box unabhängig
vom Anschluss. Der experimentelle Einzelgerätetest ist mit einem verbleibenden Risiko
für den Host verbunden.

## Was funktioniert

| Bereich | Stand |
| --- | --- |
| Tuner-Anbindung Linux (LinuxDVB, DVB-S/S2) | implementiert: Frontend, DVBv5-Properties, DiSEqC, Status/SNR |
| Sendersuchlauf | implementiert: PAT/PMT/SDT/NIT/BAT/EIT-Auswertung, LCN-Sortierung |
| Senderdatenbank | implementiert: JSON, Zusammenführung, Suche, LCN |
| Live-Streaming | implementiert: PID-Filter → DVR → HTTP (`/stream/<id>`, MPEG-TS) |
| Videobild im Browser | implementiert: Remuxer MPEG-TS → fragmented MP4 (`/mse/<id>`), Wiedergabe über MSE |
| Zeitversetzte Browser-Wiedergabe | Pause, Zurückspulen im Live-Puffer und Rückkehr zum Live-Bild. Bis zu rund einer Minute, abhängig vom verfügbaren Browserspeicher. |
| Aufnahme | implementiert: `.ts` auf Platte, Start und Stopp per Weboberfläche, dort höchstens vier Stunden |
| Timer | implementiert: Anlegen aus der Senderliste oder aus dem EPG, Hintergrundprüfung alle 15 s. Ein fälliger Timer beendet Livebild und Suchlauf. |
| EPG | implementiert: EIT-Auswertung (Present/Following) für den gewählten Sender, auch während der Wiedergabe |
| Favoriten und Ausblenden | implementiert: Stern in der Senderliste, ausgeblendete Sender verschwinden |
| Einstellungen | implementiert: Weboberfläche und `GET`/`PUT /api/config` |
| CI/CAM (ORF) | implementiert: Modulstatus und Senderauswahl im Modul (EN 50221, CA-PMT) über `/dev/dvb/adapterN/ca0`. Mit TBS5580, Modul (CA-ID 0x6E2) und ORF 2 HD geprüft. |
| Weboberfläche + HTTP-API | implementiert: Player, Senderliste, EPG, Timer, Aufnahmen, Einstellungen |
| Tuner-Anbindung Windows (DirectShow/BDA) | Registrierte BDA-Tuner werden aufgelistet. Tuning und Empfang sind offen. |

## Hardware

- **TBS5580** – eine **USB-Box** (Cypress-FX2-Bridge, Si2183-Demodulator, AV2018-Tuner) für DVB-S/S2/S2X
  mit CI-Schacht, keine PCIe-Karte. Sie braucht den TBS-Treiber (nicht im Mainline-Kernel) **und** zwei
  Firmware-Dateien; Windows nutzt den TBS-BDA-Treiber.
- Universal-LNB (Standard: 9,75/10,6 GHz, 22-kHz-Umschaltung bei 11,7 GHz). Unicable ist noch offen.
- Für ORF: CI-/CI+-Modul passend zur ORF-Karte im CI-Schacht der Box.

Erster Befehl bei „kein Bild“ ist immer die Umgebungsprüfung:

```bash
satviewd doctor     # Kernel, USB-Gerät, Kernelmodul, Firmware, /dev/dvb, Rechte, Secure Boot
```

Sie sagt im Klartext, was fehlt, und nennt die passenden Befehle. Dasselbe gibt es in der Weboberfläche
unter *Einstellungen → Umgebung prüfen*. Der folgende Aufruf bereitet den isolierten
Treiber-Test vor und startet ihn:

```bash
sudo ./scripts/tbs-test-vm.sh --setup
```

Weitere Details stehen in der [Hardware-Dokumentation](docs/HARDWARE.md).

## Bauen

Voraussetzung: Rust 1.77 oder neuer (Edition 2021).

```bash
cargo build --release
cargo test
```

Das Ergebnis ist `target/release/satviewd` (Linux/macOS) bzw. `target\release\satviewd.exe` (Windows).
Dieses Verzeichnis liegt **nicht** im Suchpfad: entweder mit Pfad aufrufen (`./target/release/satviewd
probe`) oder einmalig installieren:

```bash
cargo install --path crates/satviewd --release   # danach genügt „satviewd probe“ ohne Pfad
```

Ohne Installation funktioniert jeder Befehl auch über `cargo run --release -- <befehl>`.

## Benutzung

```bash
satviewd doctor                    # Treiber, Firmware, Geräte und Rechte prüfen
satviewd drivers                   # erklärt den Gast-Build (--script: eingebettetes Skript)
satviewd probe                     # Adapter, Frontends, CI-Slots
satviewd scan                      # Netzwerksuchlauf inklusive neu erkannter Transponder
satviewd scan --mode=config        # nur die Starttransponder aus der Konfiguration
satviewd services                  # Senderliste (LCN, Name, Satellit, Transponder, Flags)
satviewd status                    # Lock, SNR, CI-Modul, Player
satviewd tune 12692 H 22000        # Transponder direkt anfahren (MHz, Polarisation, kSym/s)
satviewd serve                     # Weboberfläche und HTTP-API auf http://127.0.0.1:8230
satviewd play <id>                 # Wiedergabe im Player starten (Daemon startet bei Bedarf mit)
satviewd record <id> --seconds=600 --out=orf1.ts
satviewd ci                        # CI-Slot-/CAM-Status
```

Danach im Browser `http://127.0.0.1:8230` öffnen, links einen Sender anklicken – das Bild erscheint
im Player. Rechts neben dem Bild liegen die Reiter *Programm*, *Timer*, *Aufnahmen* und *Einstellungen*.

Konfiguration und Datenbank liegen unter `~/.config/satviewer/config.json` und
`~/.local/share/satviewer/channels.json` (Windows: `%APPDATA%`). Abweichende Pfade über `--config=<datei>`.

### HTTP-API

| Route | Zweck |
| --- | --- |
| `GET /` | Weboberfläche (Player, Senderliste, Programm, Timer, Aufnahmen, Einstellungen) |
| `GET /api/status` | Adapter, Frontend, Lock/SNR, CAM-Status, Player |
| `GET /api/doctor` | Umgebungsprüfung als Textbericht (Treiber, Firmware, Geräte, Rechte) |
| `GET /api/services?all=1` | Senderliste als JSON; ohne `all` ohne ausgeblendete Sender |
| `POST /api/service?id=<id>&favorite=0\|1&hidden=0\|1` | Favorit/Ausblenden setzen |
| `POST /api/scan?mode=stored\|config` | Sendersuchlauf auslösen und Ergebnis zurückgeben |
| `GET /api/epg?id=<id>` | Programminformationen des Senders (Live-Abfrage über EIT, ca. 6 s) |
| `POST /api/play?id=<id>` | Wiedergabe im externen Player starten |
| `GET /api/config` | Konfiguration, Pfade |
| `PUT /api/config` | Konfiguration ersetzen (JSON-Rumpf), speichert auf Platte |
| `GET /api/timers` | Timerliste |
| `POST /api/timers?id=<id>&start=<unix>&duration=<sek>` | Timer anlegen |
| `POST /api/timers/delete?timer=<id>` | Timer löschen |
| `POST /api/record?id=<id>&seconds=<sek>` | Aufnahme starten (Datei landet im Aufnahmeverzeichnis) |
| `POST /api/record/stop` | Laufende Aufnahme beenden |
| `GET /api/recordings` | Aufnahmen im Verzeichnis mit Größe |
| `GET /api/recordings/download?file=<name>` | Aufnahme als TS-Datei herunterladen |
| `GET /stream/<id>` | MPEG-TS-Livestream (für mpv, VLC, jeden TS-Player) |
| `GET /mse/<id>` | fragmented MP4 für den Browser-Player (siehe unten) |

Die API beantwortet nur Anfragen der eigenen Oberfläche und von Programmen wie mpv oder curl. Anfragen
fremder Webseiten und öffentlicher Domainnamen lehnt der Server mit HTTP 403 ab.

Der TS-Stream funktioniert mit jedem Player, der MPEG-TS über HTTP versteht:

```bash
mpv http://127.0.0.1:8230/stream/12345
```

### Videobild im Browser

Beim Klick auf einen Sender lädt die Oberfläche `/mse/<id>`. Der Daemon liest den Transportstrom,
filtert die PIDs des Senders, baut aus PES-Paketen H.264- und AAC-Frames und schreibt daraus
fragmented MP4. Der Browser hängt die Daten über Media Source Extensions an ein `<video>`-Element.

Übertragen wird ein einfaches eigenes Protokoll: eine Kopfzeile als JSON (Mime-Typ, Auflösung,
Base64-Init-Segmente je Track), danach Frames im Format `[Track 0=Video, 1=Audio][Länge u32][Daten]`.

- Unterstützt werden **H.264**, **AAC-LC** und **MPEG Layer II**. Der Daemon wandelt MP2 für den Browser in AAC-LC um.
- **HEVC/H.265 und UHD** kann der Remuxer nicht, dort meldet die Oberfläche das und bietet den
  externen Player an.
- Kommt innerhalb von zehn Sekunden kein verwertbarer Datenstrom (kein Lock, kein Empfang), antwortet
  der Server mit HTTP 503 und einer lesbaren Meldung statt mit einer leeren 200-Antwort.

## Architektur in einem Absatz

Vier Crates: `sat-core` (Modelle, DVB-SI-Parser, Scan-Logik, Senderdatenbank, EN-50221-Codec, ohne
Plattformcode), `sat-linuxdvb` (LinuxDVB-Anbindung über ioctl, DVBv5-Properties, Demux, DVR, CA-Gerät),
`sat-bda` (Windows: BDA-Geräteliste und Abbildung der Tuning-Parameter), `satviewd` (Daemon mit
CLI, HTTP-API und Weboberfläche). Hardware wird hinter den Traits `Tuner`, `SectionSource` und
`TransportStream` gekapselt; alles Protokollnahe ist ohne Hardware testbar.

Vollständige Beschreibung: [docs/ARCHITEKTUR.md](docs/ARCHITEKTUR.md). Nächste Schritte:
[docs/ROADMAP.md](docs/ROADMAP.md).

## Rechtliches zu ORF und verschlüsselten Programmen

- SAT-Viewer enthält **keine** Entschlüsselungslogik, keine Schlüssel, kein Cardsharing und keine
  Emulation eines CAM. Entschlüsselt wird ausschließlich im gesteckten CI-Modul der Hardware.
- Der Empfang verschlüsselter ORF-Programme setzt eine gültige ORF-Karte, ein passendes CI+-Modul und
  die Einhaltung der Nutzungsbedingungen von ORF voraus. Das ist Sache des Betreibers.
- Freie Programme (unverschlüsselte Sender auf Astra 19,2° Ost) funktionieren ohne Karte und ohne CAM.

## Grenzen dieses Prototyps

- **Hardware-Stand:** Eine echte TBS5580 hat im VM-Gast den CI-Schacht und das Satelliten-Frontend
  registriert. Livebild (Das Erste HD, ZDF HD), ORF 2 HD über das CI-Modul und eine kurze Aufnahme
  davon funktionieren. Die Senderliste enthält 475 Dienste von Astra 19,2° Ost. Dauerbetrieb ist ungeprüft.
- **Windows:** `sat-bda` listet registrierte BDA-Tuner auf. Das Einstellen und Auslesen eines Senders sind offen.
- **Browser-Player für H.264 mit AAC oder MP2:** HEVC, UHD und exotische Codecs laufen nicht über den Remuxer;
  dort bleibt der externe Player (mpv/VLC) der Weg. Der Browser entscheidet selbst, ob er den Codec
  dekodieren kann – die Oberfläche zeigt es an.
- **Ein Tuner gleichzeitig:** Wiedergabe, Aufnahme und EPG-Abfrage teilen sich den Tuner; läuft etwas,
  antworten die anderen Routen mit HTTP 409. Das EPG des eingestellten Transponders bleibt abrufbar.
- **ISO 6937 teilweise:** Die DVB-Zeichentabelle ist für westeuropäische Texte (inkl. Umlauten über
  kombinierende Akzente) umgesetzt; seltene Zeichen außerhalb dieses Bereichs werden ersatzweise
  abgebildet.

## Lizenz

MIT, siehe [LICENSE](LICENSE). Die Lizenz kann vor dem ersten stabilen Release geändert werden, solange
alle Beiträge unter der neuen Lizenz weitergegeben werden können.
