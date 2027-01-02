# Roadmap

Der Prototyp 0.1 deckt Suche, Verwaltung, Streaming, Wiedergabe im Browser, Aufnahme, EPG, Timer und
Einstellungen auf Linux ab. Die Reihenfolge unten ist nach Nutzen für den praktischen Betrieb sortiert,
nicht nach technischem Reiz. Erledigte Punkte bleiben als abgehakt stehen, damit der Stand nachvollziehbar
ist.

## M1 – Auf echter Hardware verifizieren (nächster Schritt)

- [x] `satviewd doctor` prüft Kernel, USB-Gerät, Kernelmodul, Firmware, `/dev/dvb`, Rechte und Secure Boot
  und nennt zu jedem fehlenden Punkt den passenden Befehl; derselbe Bericht liegt unter `/api/doctor` und
  in der Weboberfläche.
- [x] Eine physische TBS5580 hat im RAM-Gast beide Frontends registriert und den CI-Schacht initialisiert.
- [x] Der VM-Starter startet den Daemon auf dem Satelliten-Frontend, leitet die Weboberfläche an den
  lokalen Browser weiter und speichert Einstellungen, Sender, Timer und Aufnahmen auf dem Host.
- [x] Livebild, Umschalten und Aufnahme mit der TBS5580 im RAM-Gast kurz geprüft.
- [ ] Einen gemeldeten Stillstand des Linux-Hosts beim Betrieb mit der echten TBS5580 eingrenzen.
  Der Treiber läuft bis dahin nur im RAM-Gast.
- Sendersuchlauf mit der TBS5580 auf Astra 19,2° Ost, Abgleich der gefundenen Sender mit einem bekannten
  Receiver.
- Tuning-Parameter der Startliste gegen die NIT-Realität prüfen (FEC/Modulation/Rolloff), DiSEqC-Pfad mit
  Multischalter testen.
- CI-Slot mit ORF-Modul: Slot-Erkennung, Modulbereitschaft und Verhalten beim Umschalten auf einen
  verschlüsselten Sender dokumentieren.
- Ergebnis: `docs/HARDWARE.md` mit echten Messwerten statt Richtwerten.

## M2 – Eingebettete Wiedergabe (teilweise erledigt)

- [x] Videobild ohne externen Player: der Daemon packt MPEG-TS in fragmented MP4 um, der Browser spielt es
  über Media Source Extensions. Funktioniert auf Linux und Windows gleich, ohne FFmpeg/GStreamer.
- [x] Vollbild und Ton in der Weboberfläche; Aufnahme starten/stoppen aus dem Player.
- [x] Weiterschauen während der Aufnahme, Aufnahmen im Browser ansehen und spulen.
- [x] Aufnahmeformat TS oder MP4, Dauer wählen, Aufnahmen umbenennen.
- [x] HEVC/H.265, wenn der Browser es dekodieren kann.
- [x] Umschalten der Audiospur, Teletext, Untertitel, Link zu HbbTV.
- [x] Bis zu vier Sender einer Frequenz nebeneinander, langes Zurückspulen über die Festplatte.
- [ ] Eigenes Frontend (Qt, Slint oder natives Fenster) statt der Weboberfläche, falls das im Alltag
  gewünscht ist. Die Weboberfläche bleibt der einfachste Weg und ist keiner Pflicht vorgeschaltet.

## M3 – Windows-Tuneranbindung (BDA)

- [ ] Den Weg über WSL 2 und usbipd-win (`install.ps1`) mit einer echten Box prüfen.
- Geräteaufzählung über `ICreateDevEnum`/BDA Source Filters, Netzwerkprovider DVB-S.
- Filtergraph aufbauen, `ITuneRequest` setzen, Samples über Sample Grabber in die Streaming-Pipeline
  einspeisen, sodass `/stream/<id>` unter Windows genauso funktioniert.
- DiSEqC über das BDA-DiSEqC-Interface; Grenzfälle (Unicable, Multischalter) dokumentieren.

## M4 – EPG und Komfort (teilweise erledigt)

- [x] EPG aus EIT (Present/Following) über `GET /api/epg` und im Reiter *Programm*; von dort Timer anlegen.
- [x] Einmalige Aufnahme-Timer mit Aufnahmeverzeichnis und Namensschema (`Sender-Zeitstempel.ts`), Status
  in `timers.json`, Prüfung alle 15 Sekunden.
- [x] Favoriten und Ausblenden von Sendern (Flags in der Senderdatenbank, bleiben beim erneuten Scan).
- [x] Wiederkehrende Timer und Serienaufnahmen, Suche im TV-Programm.
- [x] EPG über mehrere Tage (EIT schedule) als Tabelle, im Hintergrund gesammelt und gespeichert.
- [x] Sender umbenennen, eigene Reihenfolge.
- [x] Suchaufträge über alle Sender, Erinnerungen, Aufnahmen schneiden.
- [ ] Sortierung nach Bouquet.

## M5 – Mehr Tuner, mehrere Clients

- [x] Mehrere Aufnahmen und Bilder eines Transponders über einen Tuner.
- [x] Zugriff von Handy und Tablet mit Code, DLNA für Fernseher.
- [ ] Unicable an einer echten Anlage prüfen.
- Mehrere Tuner der Karte parallel nutzen (Transponder-Zuteilung, ein Stream pro Tuner).
- Streams transcodieren (FFmpeg) für Clients, die kein MPEG-TS verstehen; HLS-Ausgabe.
- Aufnahme und Livebild gleichzeitig auf verschiedenen Tunern.

## M6 – CI/CAM-Vertiefung

- [x] EN-50221-Session: Ressourcenmanager, Anwendungs-Sessions und CA-PMT für den gewählten Sender.
- [x] ORF 2 HD mit echtem Modul (CA-ID 0x6E2) entschlüsselt, angezeigt und aufgenommen.
- [ ] Menüführung des Moduls (MMI).
- Verhalten bei Kartenentnahme, Modultausch und Mehrfach-PMT dokumentieren und testen.
- Unverändert gilt: keine Software-Entschlüsselung, kein Cardsharing.

## M8 – Userspace-Treiber für die TBS5580 (kernelunabhängig)

Der Kernelmodul-Weg bindet SAT-Viewer an Kernelversionen, die TBS baut (heute 4.19 bis 6.14, mit dem
TBS-Installer bis 7.0). Die Box hängt aber nur an USB: Cypress-FX2-Bridge, Si2183-Demodulator,
AV2018-Tuner. Diese Bausteine lassen sich vollständig aus dem Userspace über `usbfs` ansprechen – der
macOS-Port `tbs5580-macos` macht genau das und ist der Beleg, dass es ohne Kernelmodul geht.

geplanter Zuschnitt:

- [ ] `sat-usb`: Zugriff über `/dev/bus/usb/BBB/DDD` (`USBDEVFS_CLAIMINTERFACE`, Control- und
  Bulk-Transfers), Deskriptor-Parsing aus `/sys/bus/usb/devices/*/descriptors`.
- [ ] Transportschicht mit `UsbTransport`-Trait, damit Protokolltests ohne Hardware laufen.
- [ ] Firmware-Upload über die FX2-Bridge (`dvb-usb-id5580.fw`).
- [ ] I2C-über-USB für Si2183 und AV2018: Tuning, Lock-Status, Signalwerte.
- [ ] TS-Streaming und CI/EN-50221 (die Vendor-Requests 0xa2/0xa4/0xa5/0xa6/0xa8 stehen im TBS-Treiber).
- [ ] Rückfallreihenfolge im Daemon: `/dev/dvb` wenn vorhanden, sonst Userspace-Treiber.

Solange dieser Weg nicht fertig ist, bleibt der Kernelmodul-Pfad der einzige mit Bild – der Userspace-Teil
wird deshalb schrittweise und ohne den bestehenden Pfad zu beschädigen ergänzt.

## M7 – Politur vor 1.0

- [x] Autostart mit dem PC (Dienst, auf Wunsch).
- Installationspakete (`.deb`, MSI).
- [x] Konfigurationsoberfläche: Reiter *Einstellungen* und `GET`/`PUT /api/config`.
- [x] Update-Knopf in der Oberfläche.
- [x] Neue Verbindung nach Aussetzern während der Browserwiedergabe.
- Fehlertoleranz bei Aufnahmen nach Lock-Verlust, Logging.
- Lasttests des HTTP-Streamings, Speicherverbrauch bei langen Aufnahmen.
- Lizenz final festlegen, Beitragsrichtlinien, Release-Automatisierung.
