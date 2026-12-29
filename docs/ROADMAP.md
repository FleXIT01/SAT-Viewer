# Roadmap

Der Prototyp 0.1 deckt Suche, Verwaltung, Streaming und Aufnahme auf Linux ab. Die Reihenfolge unten ist
nach Nutzen für den praktischen Betrieb sortiert, nicht nach technischem Reiz.

## M1 – Auf echter Hardware verifizieren (nächster Schritt)

- Sendersuchlauf mit der TBS5580 auf Astra 19,2° Ost, Abgleich der gefundenen Sender mit einem bekannten
  Receiver.
- Tuning-Parameter der Startliste gegen die NIT-Realität prüfen (FEC/Modulation/Rolloff), DiSEqC-Pfad mit
  Multischalter testen.
- CI-Slot mit ORF-Modul: Slot-Erkennung, Modulbereitschaft und Verhalten beim Umschalten auf einen
  verschlüsselten Sender dokumentieren.
- Ergebnis: `docs/HARDWARE.md` mit echten Messwerten statt Richtwerten.

## M2 – Eingebettete Wiedergabe

- Video/Audio-Dekodierung im Client statt im externen Player: GStreamer (Linux, `playbin` mit
  `tsdemux`/`dvbbasebin`) bzw. Media Foundation (Windows).
- Player-Fenster mit Vollbild, Umschalten der Audiospur, Teletext und Untertitel.
- Daemon bleibt Zulieferer des Transportstroms; der Client wird ein eigenes Frontend (Qt, Slint oder
  natives Fenster) statt der Weboberfläche.

## M3 – Windows-Tuneranbindung (BDA)

- Geräteaufzählung über `ICreateDevEnum`/BDA Source Filters, Netzwerkprovider DVB-S.
- Filtergraph aufbauen, `ITuneRequest` setzen, Samples über Sample Grabber in die Streaming-Pipeline
  einspeisen, sodass `/stream/<id>` unter Windows genauso funktioniert.
- DiSEqC über das BDA-DiSEqC-Interface; Grenzfälle (Unicable, Multischalter) dokumentieren.

## M4 – EPG und Komfort

- EIT-Parser ist vorhanden, aber nicht an API und Oberfläche angeschlossen: EPG-Ansicht, Suche, Timer.
- Aufnahme-Timer (einmalig, wiederkehrend), Aufnahmeverzeichnis, Namensschema.
- Favoritenlisten, Sortierung nach LCN/Bouquet, Sender umbenennen und ausblenden.

## M5 – Mehr Tuner, mehrere Clients

- Mehrere Tuner der Karte parallel nutzen (Transponder-Zuteilung, ein Stream pro Tuner).
- Streams transcodieren (FFmpeg) für Clients, die kein MPEG-TS verstehen; HLS-Ausgabe.
- Aufnahme und Livebild gleichzeitig auf verschiedenen Tunern.

## M6 – CI/CAM-Vertiefung

- Vollständige EN-50221-Session: Ressourcenmanager, Anwendungs-Sessions, CA-PMT-Aushandlung,
  Menüführung des Moduls.
- Verhalten bei Kartenentnahme, Modultausch und Mehrfach-PMT dokumentieren und testen.
- Unverändert gilt: keine Software-Entschlüsselung, kein Cardsharing.

## M7 – Politur vor 1.0

- Installationspakete (`.deb`, MSI), Autostart des Daemons, Konfigurationsoberfläche.
- Fehlertoleranz: automatische Neuinitialisierung nach Lock-Verlust, Wiederholversuche, Logging.
- Lasttests des HTTP-Streamings, Speicherverbrauch bei langen Aufnahmen.
- Lizenz final festlegen, Beitragsrichtlinien, Release-Automatisierung.
