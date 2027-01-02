# SAT-Viewer

Freier DVB-S/S2-Satelliten-Client für Linux und Windows – als Alternative zu DVBViewer gebaut, mit der
TBS5580 als Zielhardware. Verschlüsselte Programme (z. B. ORF) laufen ausschließlich über ein echtes
CI/CAM-Modul mit gültiger Karte; SAT-Viewer selbst entschlüsselt nichts.

**Status: Prototyp 0.1.** Unter Linux läuft die TBS5580 in einer virtuellen Maschine. Unter Windows 11 nutzt
SAT-Viewer denselben Weg über WSL 2. Ein eigener Windows-Empfang (BDA) ist offen.
Die Weboberfläche zeigt das laufende Programm direkt im Browser (MPEG-TS wird im Daemon zu fragmented MP4 umgepackt und über Media Source Extensions abgespielt). Ein externer Player bleibt
als Ausweichweg für Formate, die der Browser nicht kann.

## Installieren und aktualisieren

### Linux (Ubuntu ab 24.04, Linux Mint ab 22, Debian ab 13)

Diesen Befehl einmal ins Terminal einfügen. Er braucht dein Passwort, baut Programm und Treiber, legt
SAT-Viewer im Anwendungsmenü an und startet es:

```bash
curl -fsSL https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/install.sh | sh
```

### Windows 11 (experimentell, noch nicht mit einer Box geprüft)

PowerShell öffnen und diesen Befehl einfügen. Er richtet die Linux-Umgebung von Windows (WSL 2) und die
USB-Weitergabe [usbipd-win](https://github.com/dorssel/usbipd-win) ein und legt ein Symbol auf den Desktop:

```powershell
irm https://raw.githubusercontent.com/FleXIT01/SAT-Viewer/main/install.ps1 | iex
```

War WSL noch nicht eingerichtet, verlangt der Befehl einen Neustart. Führe ihn danach noch einmal aus.

### Updates

In SAT-Viewer auf „Nach Updates suchen“ klicken. Das lädt die neue Version von GitHub und startet neu. Lässt
sie sich nicht bauen, startet die bisherige. Die Oberfläche fragt höchstens einmal in der Stunde bei GitHub
nach, ob es etwas Neues gibt. Ein Fenster zeigt den Fortschritt und fragt nach dem Passwort. Auch
der Installationsbefehl aktualisiert eine vorhandene Installation.

## Benutzung mit der TBS5580

Die Box darf an **jedem USB-Anschluss** stecken, samt CI-Modul und Karte. SAT-Viewer erkennt sie an ihrer
USB-Kennung. Zieht sie im Betrieb an einen anderen Anschluss um, übernimmt die virtuelle Maschine sie erneut.
Es darf nur eine TBS5580 angesteckt sein.

Der Treiber läuft nur in einer virtuellen Maschine, am Host bleibt er gesperrt. Beim Betrieb der Box am
Host ist der Rechner früher eingefroren, die Ursache ist nicht geklärt. Deshalb fragt der erste Start einmal
nach. Beim Start über das Anwendungsmenü erscheinen Fortschritt, Passwortabfrage und Fehler in Fenstern,
ein Terminal ist nicht nötig. Das Protokoll liegt unter `~/.cache/satviewer/start.log`. Aus einem Terminal
gestartet, muss dieses offen bleiben. Der erste Start baut den Treiber und prüft ihn ohne Box, spätere
Starts nutzen das Ergebnis, solange Kernel und Skripte gleich bleiben.

- **Aufnahmen** liegen im Videoordner unter `SAT-Viewer`, unter Windows im Videoordner von Ubuntu. Die
  Oberfläche lädt sie auch herunter.
- **Einstellungen, Senderliste und Timer** liegen unter `/var/lib/satviewer-vm-usb-test`.
- **Mit dem PC starten:** Rechtsklick auf das Symbol oder `./scripts/sat-viewer.sh --autostart`. Dann laufen
  Timer auch nach einem Neustart ohne Passwort. `--no-autostart` beendet das.
- **Handy, Tablet, Fernseher:** Unter *Einstellungen* einschalten. SAT-Viewer zeigt dann Adresse und Code.
  Geräte im Heimnetz können schauen, aufnehmen und Timer setzen, aber keine Einstellungen ändern. Der Zugang
  läuft unverschlüsselt über HTTP und gehört deshalb nicht ins Internet. DLNA kennt keinen Code.
- **Tasten:** Zahlen wählen den Senderplatz, Bild auf und Bild ab schalten um.

Aus einem eigenen Klon startet SAT-Viewer so:

```bash
./scripts/sat-viewer.sh              # starten, der Browser öffnet sich von selbst
./scripts/sat-viewer.sh --stop       # beenden, wie der Knopf „Beenden“ in der Oberfläche
./scripts/sat-viewer.sh --install    # Eintrag im Anwendungsmenü anlegen (--uninstall entfernt ihn)
```

`--host-status` liest nur den Zustand des Hosts, `--ohne-tuner` startet die Oberfläche mit eigenen Testdaten.
Weitere Testwege stehen in der [Hardware-Dokumentation](docs/HARDWARE.md#usb-einzelgerät-testen).

## Was funktioniert

| Bereich | Stand |
| --- | --- |
| Tuner-Anbindung Linux (LinuxDVB, DVB-S/S2) | implementiert: Frontend, DVBv5-Properties, DiSEqC, Status/SNR |
| Sendersuchlauf | implementiert: PAT/PMT/SDT/NIT/BAT/EIT-Auswertung, LCN-Sortierung |
| Senderdatenbank | implementiert: JSON, Zusammenführung, Suche, LCN |
| Live-Streaming | implementiert: PID-Filter → DVR → HTTP (`/stream/<id>`, MPEG-TS) |
| Videobild im Browser | implementiert: Remuxer MPEG-TS → fragmented MP4 (`/mse/<id>`), Wiedergabe über MSE. Geschärfte Vergrößerung, Glättung für Halbbilder (1080i) und neue Verbindung nach Aussetzern. |
| Zeitversetzte Wiedergabe | Pause, Zurückspulen und Rückkehr zum Live-Bild. Ohne weitere Einstellung rund eine Minute, unter *Aufnahmen* auf bis zu vier Stunden auf der Festplatte erweiterbar. |
| Aufnahme | implementiert: `.ts` auf Platte, Start und Stopp per Weboberfläche, mit wählbarer Dauer oder bis zum Sendungsende, höchstens vier Stunden. Nach einer Störung geht sie in einer neuen Datei weiter. Unter *Aufnahmen* lassen sich die Dateien ansehen, auch laufende, sowie umbenennen und schneiden. |
| Mehrere Sender gleichzeitig | implementiert: beliebig viele Aufnahmen und bis zu vier Bilder nebeneinander oder als Bild im Bild, solange die Sender auf **derselben Frequenz** liegen. Nicht erreichbare Sender erscheinen blass. Mit der Box noch nicht geprüft. |
| Ton, Untertitel, Teletext | implementiert: Tonspur wählen, DVB- und Teletext-Untertitel, Teletext im Browser und der Link zu HbbTV-Angeboten des Senders |
| Aufnahmeformat | implementiert: TS (Original mit allen Tonspuren) oder MP4 (gleiches Bild, erste Tonspur als AAC). MP4 entsteht nach dem Ende der Aufnahme aus dem TS und nur bei H.264- und HEVC-Sendern, sonst bleibt das TS. Fertige TS-Aufnahmen lassen sich einzeln umwandeln. |
| Timer | implementiert: aus dem TV-Programm oder von Hand, einmalig, täglich, Montag bis Freitag oder wöchentlich, mit Vor- und Nachlauf und Warnung bei Überschneidung. Nach einer Störung geht die Aufnahme in einer neuen Datei weiter. Ein fälliger Timer beendet Livebild und Suchlauf. |
| EPG | implementiert: TV-Programm aller Sender als Tabelle für mehrere Tage. SAT-Viewer sammelt es, wenn der Tuner frei ist, und speichert es. |
| Serien und Suchaufträge | implementiert: alle Folgen eines Titels auf einem Sender oder alles mit einem Suchwort auf allen Sendern, auf Wunsch ohne Wiederholungen mit gleicher Beschreibung |
| Erinnerungen | implementiert: Hinweis zwei Minuten vor einer Sendung, solange SAT-Viewer im Browser offen ist |
| Handy und Tablet | implementiert: Zugriff im Heimnetz nach Eingabe eines Codes, standardmäßig aus (*Einstellungen*) |
| Fernseher (DLNA) | implementiert: Aufnahmen und Sender für Fernseher und VLC im Heimnetz, standardmäßig aus. An echten Fernsehern noch nicht geprüft. |
| Programmsuche | implementiert: Titel und Beschreibung aller kommenden Sendungen, Aufnahme direkt aus den Treffern |
| Favoriten und Ausblenden | implementiert, dazu Umbenennen, Mehrfachauswahl und eigene Reihenfolge unter *Sender ordnen* |
| Einstellungen | implementiert: Weboberfläche und `GET`/`PUT /api/config` |
| CI/CAM (ORF) | implementiert: Modulstatus und Senderauswahl im Modul (EN 50221, CA-PMT) über `/dev/dvb/adapterN/ca0`. Mit TBS5580, Modul (CA-ID 0x6E2) und ORF 2 HD geprüft. |
| Weboberfläche + HTTP-API | implementiert: Player, Senderliste, EPG, Timer, Aufnahmen, Einstellungen |
| Tuner-Anbindung Windows (DirectShow/BDA) | Registrierte BDA-Tuner werden aufgelistet. Tuning und Empfang sind offen. |

## Hardware

- **TBS5580** – eine **USB-Box** (Cypress-FX2-Bridge, Si2183-Demodulator, AV2018-Tuner) für DVB-S/S2/S2X
  mit CI-Schacht, keine PCIe-Karte. Sie braucht den TBS-Treiber (nicht im Mainline-Kernel) **und** zwei
  Firmware-Dateien; Windows nutzt den TBS-BDA-Treiber.
- Universal-LNB (Standard: 9,75/10,6 GHz, 22-kHz-Umschaltung bei 11,7 GHz). Einkabel-Anlagen
  (Unicable, EN 50494 und EN 50607) sind in den *Einstellungen* wählbar, aber noch an keiner Anlage geprüft.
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

Danach im Browser `http://127.0.0.1:8230` öffnen und rechts einen Sender anklicken – das Bild erscheint
im Player. Unter dem Bild liegen die Reiter *Programm*, *Timer*, *Aufnahmen* und *Einstellungen*.

Konfiguration und Datenbank liegen unter `~/.config/satviewer/config.json` und
`~/.local/share/satviewer/channels.json` (Windows: `%APPDATA%`). Abweichende Pfade über `--config=<datei>`.

### HTTP-API

| Route | Zweck |
| --- | --- |
| `GET /` | Weboberfläche (Player, Senderliste, Programm, Timer, Aufnahmen, Einstellungen) |
| `GET /api/status` | Adapter, Frontend, Lock/SNR, CAM-Status, Player, laufende Aufnahmen (`recordings`) |
| `GET /api/doctor` | Umgebungsprüfung als Textbericht (Treiber, Firmware, Geräte, Rechte) |
| `GET /api/services?all=1` | Senderliste als JSON; ohne `all` ohne ausgeblendete Sender |
| `POST /api/services/update` | Favorit, Ausblenden, Name und Reihenfolge setzen (JSON: `ids`, `favorite`, `hidden`, `name`, `order`) |
| `POST /api/scan?mode=stored\|config` | Sendersuchlauf starten. Fortschritt und Ergebnis stehen in `/api/status` unter `scan` |
| `POST /api/scan/stop` | Sendersuchlauf abbrechen, gefundene Sender bleiben |
| `GET /api/epg?id=<id>` | Gespeichertes Programm des Senders |
| `POST /api/epg/refresh` | Programm aller Sender neu laden |
| `GET /api/guide?from=<unix>&until=<unix>` | Programm aller Sender in einem Zeitraum |
| `POST /api/play?id=<id>` | Wiedergabe im externen Player starten |
| `GET /api/config` | Konfiguration, Pfade |
| `PUT /api/config` | Konfiguration ersetzen (JSON-Rumpf), speichert auf Platte |
| `GET /api/search?q=<text>` | Kommende Sendungen suchen |
| `POST /api/series?id=<id>&title=<text>&before=<sek>&after=<sek>&skip_repeats=0\|1` | Serienaufnahme anlegen oder ändern. `id=0` sucht den Text auf allen Sendern. |
| `POST /api/series/delete?series=<id>` | Serienaufnahme und ihre geplanten Timer löschen |
| `GET /api/timers` | Timer und Serien |
| `POST /api/timers?id=<id>&start=<unix>&duration=<sek>&repeat=once\|daily\|weekdays\|weekly` | Timer anlegen |
| `POST /api/timers/delete?timer=<id>` | Timer löschen |
| `POST /api/record?id=<id>&seconds=<sek>` | Aufnahme starten (Datei landet im Aufnahmeverzeichnis) |
| `POST /api/record/stop?file=<name>` | Diese Aufnahme beenden, ohne `file` alle |
| `GET /api/recordings` | Aufnahmen im Verzeichnis mit Größe und Länge |
| `GET /api/recordings/download?file=<name>` | Aufnahme herunterladen, auch in Teilen (`Range`) |
| `POST /api/recordings/convert?file=<name>` | TS-Aufnahme zusätzlich als MP4 speichern |
| `POST /api/recordings/rename?file=<name>&title=<text>` | Aufnahme umbenennen |
| `POST /api/recordings/delete?file=<name>` | Aufnahme löschen |
| `POST /api/recordings/cut` | Teile einer Aufnahme als neue MP4-Datei speichern |
| `POST /api/lan?enabled=0\|1&dlna=0\|1&renew=1` | Zugriff im Heimnetz, Fernseher und neuer Code |
| `POST /api/shutdown` | Streams und Aufnahmen abschließen und beenden |
| `POST /api/update` | Beenden und neue Version laden (nur nach Start über `scripts/sat-viewer.sh`) |
| `GET /stream/<id>` | MPEG-TS-Livestream (für mpv, VLC, jeden TS-Player) |
| `GET /mse/<id>` | fragmented MP4 für den Browser-Player (siehe unten) |
| `GET /mse/recording?file=<name>&start=<sek>` | Aufnahme ab einer Stelle im selben Format |
| `GET /mse/timeshift?id=<id>&start=<sek>` | Laufender Sender ab einer früheren Stelle |

Die API beantwortet nur Anfragen der eigenen Oberfläche und von Programmen wie mpv oder curl. Anfragen
fremder Webseiten und öffentlicher Domainnamen lehnt der Server mit HTTP 403 ab. Andere Geräte kommen nur über
Port 8231 und mit Code an die API, ohne Einstellungen, Updates und Beenden.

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

- Unterstützt werden **H.264**, **HEVC**, **AAC-LC** und **MPEG Layer II**. Der Daemon wandelt MP2 für den Browser in AAC-LC um.
- **HEVC/H.265** zeigt nur ein Browser, der es dekodieren kann, oft nur mit passender Grafikkarte. Sonst und
  bei alten MPEG-2-Sendern (SD) bietet die Oberfläche den externen Player an.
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
  davon funktionieren. Die Senderliste enthält rund 630 Dienste von Astra 19,2° Ost, auch ORF 1 HD und
  ServusTV HD. Dauerbetrieb ist ungeprüft.
- **Windows:** Der Weg über WSL 2 ist noch nicht mit einer Box geprüft. Der eigene Zugriff über BDA
  (`sat-bda`) listet nur registrierte Tuner auf.
- **Browser-Player:** Alte SD-Sender in MPEG-2 und Dolby-Ton laufen nur im externen Player (mpv/VLC).
- **Ein Tuner:** Alles, was gleichzeitig läuft, muss auf derselben Frequenz liegen. Sonst antwortet die API mit
  HTTP 409. Ob das CI-Modul zwei verschlüsselte Sender gleichzeitig schafft, hängt vom Modul ab.
- **Noch offen:** Menü des CI-Moduls, Sat>IP, mehrere Tuner, verkleinerte Bilder für langsame Netze.
- **ISO 6937 teilweise:** Die DVB-Zeichentabelle ist für westeuropäische Texte (inkl. Umlauten über
  kombinierende Akzente) umgesetzt; seltene Zeichen außerhalb dieses Bereichs werden ersatzweise
  abgebildet.

## Lizenz

MIT, siehe [LICENSE](LICENSE). Die Lizenz kann vor dem ersten stabilen Release geändert werden, solange
alle Beiträge unter der neuen Lizenz weitergegeben werden können.
