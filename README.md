# SAT-Viewer

Freier DVB-S/S2-Satelliten-Client für Linux und Windows – als Alternative zu DVBViewer gebaut, mit der
TBS5580 als Zielhardware. Verschlüsselte Programme (z. B. ORF) laufen ausschließlich über ein echtes
CI/CAM-Modul mit gültiger Karte; SAT-Viewer selbst entschlüsselt nichts.

**Status: Prototyp 0.1.** Der Linux-Pfad (LinuxDVB) ist implementiert und getestet, der Windows-Pfad (BDA)
ist als Gerüst vorhanden. Es gibt noch keine Oberfläche mit eingebettetem Videobild – die Wiedergabe wird
an mpv/VLC übergeben.

## Was funktioniert

| Bereich | Stand |
| --- | --- |
| Tuner-Anbindung Linux (LinuxDVB, DVB-S/S2) | implementiert: Frontend, DVBv5-Properties, DiSEqC, Status/SNR |
| Sendersuchlauf | implementiert: PAT/PMT/SDT/NIT/BAT/EIT-Auswertung, LCN-Sortierung |
| Senderdatenbank | implementiert: JSON, Zusammenführung, Suche, LCN |
| Live-Streaming | implementiert: PID-Filter → DVR → HTTP (`/stream/<id>`, MPEG-TS) |
| Aufnahme | implementiert: `.ts` auf Platte, zeitbegrenzt oder bis Abbruch |
| CI/CAM (ORF) | implementiert: CI-Slot- und Modulstatus über `/dev/dvb/adapterN/ca0`, EN-50221-Codec |
| Weboberfläche + HTTP-API | implementiert: Senderliste, Empfangsstatus, Suchlauf, Wiedergabe-Start |
| Tuner-Anbindung Windows (DirectShow/BDA) | **Gerüst**: Tuning-Parameter-Abbildung vorhanden, COM-Anbindung offen |
| Eingebettete Videowiedergabe | **offen**: Wiedergabe startet im externen Player |

## Hardware

- **TBS5580** (PCIe, DVB-S/S2), Linux: TBS-Treiber aus `tbsdtv/linux_media` (nicht im Mainline-Kernel),
  Windows: TBS-BDA-Treiber.
- Unicable/Universal-LNB (Standard: 9,75/10,6 GHz, 22-kHz-Umschaltung bei 11,7 GHz).
- Für ORF: CI-/CI+-Modul passend zur ORF-Karte im CI-Slot der Karte.

Details, Treiberinstallation und Prüfbefehle: [docs/HARDWARE.md](docs/HARDWARE.md).

## Bauen

Voraussetzung: Rust 1.77 oder neuer (Edition 2021).

```bash
cargo build --release
cargo test
```

Das Ergebnis ist `target/release/satviewd` (Linux/macOS) bzw. `target\release\satviewd.exe` (Windows).

## Benutzung

```bash
satviewd probe                     # Adapter, Frontends, CI-Slots
satviewd scan                      # Sendersuchlauf über alle bekannten Transponder
satviewd scan --mode=config        # nur die Starttransponder aus der Konfiguration
satviewd services                  # Senderliste (LCN, Name, Satellit, Transponder, Flags)
satviewd status                    # Lock, SNR, CI-Modul, Player
satviewd tune 12692 H 22000        # Transponder direkt anfahren (MHz, Polarisation, kSym/s)
satviewd serve                     # HTTP-API und Weboberfläche auf http://127.0.0.1:8230
satviewd play <id>                 # Wiedergabe im Player starten (Daemon startet bei Bedarf mit)
satviewd record <id> --seconds=600 --out=orf1.ts
satviewd ci                        # CI-Slot-/CAM-Status
```

Konfiguration und Datenbank liegen unter `~/.config/satviewer/config.json` und
`~/.local/share/satviewer/channels.json` (Windows: `%APPDATA%`). Abweichende Pfade über `--config=<datei>`.

### HTTP-API

| Route | Zweck |
| --- | --- |
| `GET /` | Weboberfläche (Senderliste, Empfangsstatus, Suchlauf) |
| `GET /api/services` | Senderliste als JSON |
| `GET /api/status` | Adapter, Frontend, Lock/SNR, CAM-Status, Player |
| `GET /api/scan?mode=stored\|config` | Sendersuchlauf auslösen und Ergebnis zurückgeben |
| `GET /api/play?id=<id>` | Wiedergabe im externen Player starten |
| `GET /stream/<id>` | MPEG-TS-Livestream des Senders |

Der Stream funktioniert mit jedem Player, der MPEG-TS über HTTP versteht:

```bash
mpv http://127.0.0.1:8230/stream/12345
```

## Architektur in einem Absatz

Vier Crates: `sat-core` (Modelle, DVB-SI-Parser, Scan-Logik, Senderdatenbank, EN-50221-Codec, ohne
Plattformcode), `sat-linuxdvb` (LinuxDVB-Anbindung über ioctl, DVBv5-Properties, Demux, DVR, CA-Gerät),
`sat-bda` (Windows-Gerüst: Abbildung der Tuning-Parameter auf BDA-Tunerequests), `satviewd` (Daemon mit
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

- **Keine Hardware im Test:** Die LinuxDVB-Pfade sind gegen die Kernel-ABI (Header-Werte, Strukturgrößen,
  ioctl-Codes) geprüft und durch Tests abgedeckt, liefen aber noch nicht auf einer echten TBS5580.
  Ein Sendersuchlauf ohne Karte ist hier naturgemäß nicht reproduzierbar.
- **Windows ist offen:** `sat-bda` bildet Tuning-Parameter ab und meldet sonst klar „nicht implementiert“.
  Der Daemon läuft unter Windows, die Tuner-Anbindung fehlt.
- **Kein eingebetteter Player:** Ohne FFmpeg/GStreamer-Anbindung übernimmt mpv/VLC die Dekodierung.
- **ISO 6937 teilweise:** Die DVB-Zeichentabelle ist für westeuropäische Texte (inkl. Umlauten über
  kombinierende Akzente) umgesetzt; seltene Zeichen außerhalb dieses Bereichs werden ersatzweise
  abgebildet.
- **Ein Tuner gleichzeitig:** Der Daemon bedient pro Tuner einen Stream; parallele Wiedergaben werden mit
  HTTP 503 abgewiesen.

## Lizenz

MIT, siehe [LICENSE](LICENSE). Die Lizenz kann vor dem ersten stabilen Release geändert werden, solange
alle Beiträge unter der neuen Lizenz weitergegeben werden können.
