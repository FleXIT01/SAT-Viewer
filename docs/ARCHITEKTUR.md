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
- `ci`: EN-50221-Codec (TPDU, Session-Layer, APDU-Tags, CICAM-PMT) als reine Datenstrukturen.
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
  `CA_GET_DESCR_INFO`, `CA_SEND_MSG`/`CA_GET_MSG`, `CA_RESET`).
- `adapter`: Aufzählung von `/dev/dvb/adapterN` und Implementierung der Core-Traits.

## Streaming-Pipeline

Ein Sender wird als minimaler Einzelprogramm-Transportstrom ausgegeben:

1. Tuning über das Frontend des konfigurierten Adapters.
2. PID-Liste: PAT (0x0000), PMT-PID, PCR-PID und alle Elementary-Streams des Senders (maximal 8).
3. Pro PID ein eigenes Demux-Gerät (`demux_base + n`) mit `DMX_SET_PES_FILTER` und Ausgabe
   `DMX_OUT_TSDEMUX_TAP`; die Kernel-Seite führt alle Filter im DVR-Gerät zusammen.
4. Lesen aus `dvr0`, Ausgabe an den HTTP-Client oder in eine Datei.

PAT und PMT werden mitgefiltert, damit Player das Programm ohne fremde Tabellen auflösen können. Der
Nachteil ist eine PID pro Demux-Gerät; die TBS5580 stellt genügend Demux-Geräte bereit (im Zweifel
`demux_base` in der Konfiguration erhöhen).

## CI/CAM und ORF

Der CI-Slot wird über `/dev/dvb/adapterN/ca0` angesprochen. Ausgelesen werden Fähigkeiten des Geräts,
Slots und Modulzustand (`CA_CI_MODULE_PRESENT`, `CA_CI_MODULE_READY`). Der EN-50221-Codec in `sat-core`
kann TPDUs, Sessions und APDUs (CA_INFO, CA_APP_INFO, CICAM-PMT) kodieren und dekodieren; die PMT wird
nach dem in CI-Implementierungen üblichen Aufbau geschrieben (`capmt_cmd_id`, Programmnummer, Version,
Programm-Deskriptoren, je Stream Typ/PID/Deskriptoren).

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

- `satviewd` ist ein Single-Prozess-Daemon: ein Thread pro HTTP-Verbindung, Wiedergaben werden über einen
  `Mutex` serialisiert (ein Tuner, ein Stream).
- Die Senderdatenbank liegt in einem `Mutex<ChannelDatabase>` und wird nach jedem Scan atomar geschrieben
  (temporäre Datei + `rename`).
- Hardware wird pro Vorgang geöffnet und wieder geschlossen; es gibt keinen dauerhaft gehaltenen
  Tuner-Zustand. Das ist für einen Prototyp robust, kostet aber Umschaltzeit.
