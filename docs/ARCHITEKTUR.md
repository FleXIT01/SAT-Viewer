# Architektur

## Zielbild

SAT-Viewer soll auf Linux und Windows dasselbe leisten wie DVBViewer: Sender suchen, verwalten, anschauen,
aufnehmen – mit einer TBS5580 und, falls gesteckt, einem CI/CAM-Modul mit ORF-Karte. Die einzige
Gemeinsamkeit der beiden Plattformen ist die Satelliten-Zwischenfrequenz; alles andere (Geräteanbindung,
Tuning, Demux) ist auf Linux und Windows grundverschieden. Genau an dieser Bruchkante ist die Architektur
getrennt.

```
                    +--------------------------------------+
                    |  satviewd: CLI, HTTP-API, Web-UI     |
                    +------------------+-------------------+
                                       |
                    +------------------+-------------------+
                    |  sat-core: Modelle, DVB-SI-Parser,   |
                    |  Scan-Logik, Senderdatenbank,        |
                    |  EN-50221-Codec                      |
                    +------------------+-------------------+
                                       |
             +-------------------------+-------------------------+
             |                                                   |
  +----------+-----------+                            +----------+-----------+
  | sat-linuxdvb          |                            | sat-bda              |
  | LinuxDVB: ioctl,      |                            | DirectShow/BDA:      |
  | DVBv5, Demux, DVR,    |                            | Tunerequest, COM     |
  | CA-Gerät              |                            | (Gerüst)             |
  +-----------------------+                            +----------------------+
```

## Crates

### `sat-core` (plattformunabhängig, kein Hardwarezugriff)

- `model`: `Transponder`, `Service`, `Satellite`, `LockInfo`, Enums für Modulation, FEC, Pilot, Rolloff,
  Polarisation, DiSEqC. Enthält **zwei** Abbildungen der Coderaten: `si_byte()` für DVB-SI-Deskriptoren und
  `kernel_value()` für die Kernel-Enums. Die beiden Nummerierungen sind unterschiedlich (`Fec::F3_5` ist im
  SI `7`, im Kernel `10`), weshalb sie getrennt geführt werden.
- `psi`: MPEG-2-Section-Parser inklusive CRC32 (MPEG-2-Polynom), PAT, PMT, SDT, NIT, BAT, EIT und der
  Deskriptoren 0x09 (CA), 0x43 (Satellite Delivery System), 0x48 (Service), 0x4D (Short Event), 0x83 (LCN).
  Frequenz und Symbolrate im Deskriptor 0x43 sind BCD-codiert (Symbolrate 28 Bit = 7 BCD-Stellen, die
  letzte Stelle teilt sich ein Byte mit `FEC_inner`) – das ist eine klassische Fehlerquelle und deshalb
  separat getestet.
- `charset`: DVB-Textdekodierung. Standard ist ISO 6937, dessen Umlaute aus einem Byte für das Akzentzeichen
  (0xC1–0xCF) und einem Grundbuchstaben zusammengesetzt werden; zusätzlich werden die Steuercodes für
  ISO-8859-x, UTF-16BE und UTF-8 ausgewertet.
- `ts`: TS-Paketparser (188 Byte), Reassemblierung von Sections über Paketgrenzen, Continuity-Counter,
  Stuffing. Grundlage für alle Section-Leser.
- `scan`: `ScanCollector` verarbeitet Sections und erzeugt `Service`-Datensätze; `scan_transponder` fährt
  über die Traits an. Der Collector kennt keine Hardware und ist deshalb mit synthetischen Tabellen
  vollständig testbar.
- `channels`: Senderdatenbank als JSON, Zusammenführung über `(Transponder, service_id)`; LCN bleibt
  erhalten, wenn ein erneuter Scan keine mitbringt.
- `remux`: MPEG-TS → fragmented MP4 für den Browser (siehe unten).
- `ci`: Host-Seite von EN 50221 als Zustandsautomat ohne Hardwarezugriff (`CamSession`, `CaPmt`).
- `tuner`: Traits `Tuner`, `SectionSource`, `TransportStream`, `AdapterInfo`, `CaSlot`; dazu
  `lock_with_retries`.

### `sat-linuxdvb` (nur Linux, `#![cfg(target_os = "linux")]`)

- `ioctl`: `_IO`/`_IOR`/`_IOW`-Berechnung in `const fn`, `poll`-Helfer, `O_NONBLOCK`. Die Ergebnisse sind
  gegen die Werte der echten Kernel-Header geprüft (`FE_SET_PROPERTY = 1074818898`,
  `DMX_SET_FILTER = 1077702443`, `CA_GET_MSG = 2165075844`, …).
- `abi`: Strukturabbildungen. `struct dtv_property` ist im Kernel `packed` und 76 Byte groß; da Felder eines
  gepackten Structs nicht referenziert werden dürfen, ist der Typ als Byte-Puffer modelliert und bietet
  Zugriff über Offsets (`cmd`, `data`, `result`, Statistik-Slots à 9 Byte).
- `frontend`: DVBv5-Tuning. Die Property-Liste ist eine reine Funktion (`build_tune_properties`) und damit
  testbar: `DTV_CLEAR`, Delivery-System, Frequenz als Zwischenfrequenz, Symbolrate, FEC, Inversion,
  Modulation, 13/18 V nach Polarisation, 22 kHz nach Band, bei DVB-S2 zusätzlich Pilot und Rolloff,
  optional Stream-ID, zuletzt `DTV_TUNE`.
- `demux`/`dvr`/`ca`: Section- und PES-Filter, DVR-Stream, CI-Gerät (`CA_GET_CAP`, `CA_GET_SLOT_INFO`,
  `CA_GET_DESCR_INFO`, `CA_RESET`, TPDUs über `read`/`write`).
- `adapter`: Aufzählung von `/dev/dvb/adapterN` und Implementierung der Core-Traits.

## Streaming-Pipeline

Ein Sender wird als minimaler Einzelprogramm-Transportstrom ausgegeben:

1. Tuning über das Frontend des konfigurierten Adapters.
2. PID-Liste: PAT (0x0000), PMT-PID, PCR-PID und alle Elementary-Streams des Senders.
3. Jeder Datenstrom öffnet ein eigenes Demux-Gerät (`PidStream`), fügt dort alle PIDs hinzu und liest die
   Pakete mit `DMX_OUT_TSDEMUX_TAP` direkt daraus. Das DVR-Gerät erlaubt dagegen nur einen Leser.
4. Ausgabe an den HTTP-Client, in eine Datei oder in den Puffer zum Zurückspulen.

PAT und PMT werden mitgefiltert, damit Player das Programm ohne fremde Tabellen auflösen können.

### Ein Tuner für mehrere Sender

Sender desselben Transponders (`Transponder::is_near`) teilen sich den Empfang: `Reception` hält den Tuner,
solange ihn ein Datenstrom braucht, und prüft das Signal für alle. `TunerUse` in `httpd.rs` weist Sender anderer
Frequenzen mit HTTP 409 ab, ein fälliger Timer hat Vorrang vor dem Livebild. Das CI-Modul bekommt alle
laufenden verschlüsselten Sender als Liste von CA-PMTs (`FIRST`, `MORE`, `LAST`).

`timeshift.rs` schreibt den laufenden Sender auf Wunsch in einen Ring aus Dateien unter
`recordings/.timeshift` und löscht die ältesten.

## Wiedergabe im Browser (Remuxer)

Der Browser kann MPEG-TS nicht direkt abspielen. Statt FFmpeg/GStreamer anzubinden, packt der Daemon den
Transportstrom selbst in fragmented MP4 um (`sat-core/src/remux`), das der Browser über Media Source
Extensions (MSE) wiedergibt. Das ist reines Rust ohne externe Bibliotheken und funktioniert damit unter
Linux und Windows gleich.

Aufbau in Schichten:

- `pes`: TS-Paket → PES. Ein `PidDemuxer` führt pro PID einen eigenen Puffer, prüft den
  Continuity-Counter (Duplikate werden verworfen, Pakete neben einer Lücke als beschädigt markiert) und beachtet `PES_packet_length` als Obergrenze.
  `PesAssembler` setzt PES-Köpfe zu vollständigen Zugriffseinheiten zusammen und liest PTS/DTS.
- `avc`: Annex-B-Split in NAL-Units, SPS-Parser (Auflösung inklusive Crop), Bau von `avcC` und des
  Codec-Strings (`avc1.PPCCLL`). Keyframe ist ausschließlich eine IDR-NAL (Typ 5).
- `hevc`: Parametersätze (VPS, SPS, PPS), Bau von `hvcC` und des Codec-Strings (`hvc1…`).
- `aac`: ADTS-Kopf → Access Unit, `AudioSpecificConfig` aus Profil/Samplerate/Kanälen, `esds`-Box.
- `boxes`: MP4-Box-Writer (Längen, `full box`-Köpfe, `tfdt` v1).
- `mod` (Remuxer): hält je Track die Beschreibung, schreibt das Init-Segment und sammelt Samples zu
  Fragmenten von rund zwei Sekunden.

Bewusste Entscheidungen:

- **Zwei Init-Segmente statt einem.** Jeder Track bekommt ein eigenes `moov` mit genau einem `trak`
  (Track-ID 1). Ein gemeinsames `moov` mit zwei Spuren wäre pro `SourceBuffer` mehrdeutig, und MSE
  verlangt pro `SourceBuffer` ein eigenes Init-Segment. Audio kann deshalb auch dann starten, wenn die
  Video-SPS noch fehlt.
- **Fragmente erst nach dem Init.** Der Remuxer gibt das Init-Segment einmalig aus (`Output::Init`) und
  puffert Samples, bis es geschrieben ist – sonst verwirft der Browser das Fragment.
- **Schnitt an Keyframes.** Geflusht wird an einer IDR-Grenze; der letzte Keyframe bleibt Start des
  nächsten Fragments, damit kein Fragment mit einem P-Frame beginnt.
- **Standbild statt Klötzchen.** Nach verlorenen Paketen fehlt dem Decoder die Grundlage für die folgenden
  Bilder. Der Remuxer lässt sie bis zum nächsten Keyframe weg.
- **Bildverbesserung im Browser.** `picture.js` zeichnet das Bild über WebGL in Bildschirmauflösung
  (Catmull-Rom mit Nachschärfung, abschaltbar). Bei Sendern mit `frame_mbs_only_flag = 0` mischt es davor die
  Zeilen, die ein Kammmuster zeigen.
- **Eigenes Transportformat.** Die Antwort auf `/mse/<id>` beginnt mit einer JSON-Kopfzeile (Mime-Typ je
  Track, Auflösung, Base64-kodiertes Init-Segment), gefolgt von Frames
  `[u8 Track][u32 Länge][Nutzlast]` (Track 0 = Video, 1 = Audio). Kein Container, kein Multiplexing –
  der Client schiebt jede Nutzlast in den `SourceBuffer` des passenden Tracks.
- **HTTP-Status erst bei Daten.** Der Header wird erst gesendet, wenn der erste verwertbare Chunk fließt.
  Kommt innerhalb von zehn Sekunden nichts (kein Lock, kein Empfang, kein Tuner), antwortet der Server mit
  503 und einer lesbaren Meldung statt mit einer leeren 200-Antwort.
- **H.264 oder HEVC mit AAC oder MP2.** MPEG Layer II wird für die Browserwiedergabe in AAC-LC umgewandelt.
  MPEG-2-Bilder und Dolby-Ton kann der Remuxer nicht, dort bleibt der externe Player. Die Oberfläche erkennt
  das und bietet ihn an.

## Oberfläche, EPG, Timer

- Die Weboberfläche (`crates/satviewd/webui`, als `include_str!` im Binary) besteht aus einer Seite mit
  Player, Senderliste und vier Reitern (Programm, Timer, Aufnahmen, Einstellungen). Kein Build-Schritt,
  kein Framework.
- Das EPG liegt in `epg.json`. Ein Thread sammelt es je Transponder (EIT, Table-IDs 0x4E–0x6F), wenn der
  Tuner eine Minute frei war, und gibt ihn sofort ab, sobald ihn jemand braucht. Transponder mit Favoriten
  kommen zuerst. Während der Wiedergabe liest er den eingestellten Transponder mit.
- Timer liegen als JSON in `timers.json`; ein Thread prüft alle 15 Sekunden, startet fällige Aufnahmen und
  schreibt den Status zurück (`geplant`, `läuft`, `fertig`, `fehler`).
- Ein fälliger Timer beendet Livestreams anderer Frequenzen und Suchläufe. Eine manuelle Aufnahme behält den Tuner, der Timer
  nimmt danach den Rest der Sendung auf oder gilt als verpasst. Nach einem Neustart wird eine unterbrochene
  Timer-Aufnahme in einer neuen Datei fortgesetzt.
- Favoriten und Ausblenden sind Flags am `Service` in der Senderdatenbank; `channels::visible` und
  `channels::favorites` filtern, ein erneuter Scan behält die Flags.

- Suchaufträge sind Serien ohne festen Sender (`service_id` 0). Erinnerungen speichert der Browser.

## Andere Geräte im Heimnetz

Der Gast ist nur vom eigenen PC erreichbar. `scripts/satviewer_lan.py` läuft beim Starthelfer am Host, nimmt
auf Wunsch Verbindungen aus privaten Netzen an Port 8231 an und gibt jede Anfrage mit dem Kopf
`X-SatViewer-Lan` weiter. `satviewd` verlangt dann den Code (`lan.rs`), merkt sich das Gerät über ein Cookie und
lässt Einstellungen, Updates, externe Player und das Beenden nicht zu. Nach zehn falschen Codes ist zehn Minuten
Pause. Für DLNA beantwortet der Starthelfer die Suche der Fernseher (SSDP), `satviewd` liefert unter `/dlna/`
Beschreibung, Ordner und Dateien. Diese Adressen kennen keinen Code und sind getrennt einschaltbar.

## CI/CAM und ORF

Der CI-Slot wird über `/dev/dvb/adapterN/ca0` angesprochen. Ausgelesen werden Fähigkeiten des Geräts,
Slots und Modulzustand (`CA_CI_MODULE_PRESENT`, `CA_CI_MODULE_READY`).

Beim ersten verschlüsselten Sender startet `cam::CamController` einen Thread, der das Modul im ersten Slot
zurücksetzt und danach verbunden bleibt, denn der Modulstart dauert mehrere Sekunden. Der Kernel erlaubt
nur einen Zugriff auf `ca0`, deshalb liefert der Thread auch den Slot-Status. `satviewd` liest die PMT des
Senders und übergibt sie als CA-PMT, beschränkt auf die CA-Systeme, die das Modul meldet. Ändert sich die
PMT während des Empfangs, bekommt das Modul die neue Fassung. Menüs des Moduls (MMI) werden abgelehnt.

**Bewusste Grenze:** Es gibt keine Software-Entschlüsselung, keine Schlüsselverwaltung und kein
Cardsharing. Verschlüsselte Sender funktionieren nur, wenn ein Modul mit gültiger Karte gesteckt ist und
die Hardware entschlüsselt. Fehlt das Modul, werden die Sender trotzdem gefunden und als `CAM` markiert.

## Windows-Backend (geplant)

Windows kennt kein LinuxDVB. Der Weg führt über DirectShow/BDA:

1. Geräte aufzählen über den System Device Enumerator (`ICreateDevEnum`) mit der Kategorie
   „BDA Source Filters“; Netzwerkprovider `CLSID_DVBSNetworkProvider`.
2. Filtergraph: Netzwerkprovider → BDA-Tunerfilter (`ITuner`) → BDA-Capture-Filter → MPEG-2-Demux →
   Sample Grabber/Datei-Senke.
3. Tuning: `ITuneRequest` über den Tuner erzeugen (`ITuningSpace::CreateTuneRequest`), Frequenz in Hz,
   Symbolrate, Polarisation und Modulation setzen; DiSEqC über den BDA-DiSEqC-Interface des Tuners.
4. CI: BDA bietet keinen Zugriff auf ein CAM im Sinne von EN 50221; Entschlüsselung verschlüsselter Sender
   läuft bei Windows ausschließlich über das Modul im CI-Slot und den Treiber.

`sat-bda` enthält heute die Parameterabbildung (`BdaTuneRequest`: Frequenz, Symbolrate, Polarisation,
Modulation, LNB-Grenzen, DiSEqC-Port, Tuning-Space-Kennungen) und meldet für alles Weitere klar
`Unsupported`. Die COM-Anbindung ist der nächste größere Schritt, siehe [ROADMAP.md](ROADMAP.md).

## Threading und Zustand

- `satviewd` ist ein Single-Prozess-Daemon: ein Thread pro HTTP-Verbindung und einer je Aufnahme.
  `TunerUse` zählt, wer den Tuner auf welcher Frequenz nutzt.
- Die Senderdatenbank liegt in einem `Mutex<ChannelDatabase>` und wird nach jedem Scan atomar geschrieben
  (temporäre Datei + `rename`).
- Der Tuner wird mit dem ersten Datenstrom geöffnet und mit dem letzten geschlossen; es gibt keinen dauerhaft gehaltenen
  Tuner-Zustand. Das ist für einen Prototyp robust, kostet aber Umschaltzeit.
