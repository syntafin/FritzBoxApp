# FritzBoxApp

Eine schlanke Windows-Desktop-App (Tauri v2 + Rust + Vue 3) zur Überwachung und Steuerung deiner FRITZ!Box im Heimnetz.

## Funktionen

- **Internet & Datendurchsatz:** Verbindungsstatus, externe IP, Laufzeit, Leitungskapazität, Live-Durchsatz (alle 2 Sekunden) und lokal in SQLite gespeicherte Langzeitstatistiken (Tag, Woche, Monat, 3 Monate, Jahr).
- **Heimnetz & WLAN:** Liste aller bekannten und aktiven Geräte inkl. Suche, Filter und Wake-on-LAN sowie Steuerung aller WLAN-Netze (2,4 GHz, 5 GHz, Gäste-WLAN) inkl. scanbarem Wi-Fi-QR-Code.
- **Smart Home:** Übersichtskarten für DECT-ULE-, HAN-FUN- und Zigbee-Geräte (Schaltzustand + direktes Schalten, Temperatur, aktuelle Leistung in Watt, Gesamtenergie in kWh, Netzspannung, Batterie).
- **Telefonie:** Echtzeit-Anzeige laufender Anrufe per CallMonitor (Port `1012`) inkl. Windows-Desktop-Benachrichtigung, durchsuchbare Anrufliste, Telefonbuch und Anrufbeantworter (Abhören im integrierten Player, als gehört markieren, einzeln oder gesammelt löschen).
- **System:** Geräteinformationen, Prüfung auf verfügbare FRITZ!OS-Updates, durchsuchbares Ereignislog und integrierter App-Auto-Updater.
- **Desktop-Integration:** System-Tray (Minimieren beim Schließen), Windows-Autostart, Passwortspeicherung im Windows-Anmeldeinformations-Tresor (`keyring`) und Hell-/Dunkel-Modus nach Systemstandard.

## Voraussetzungen an der FRITZ!Box

1. **TR-064 aktivieren:** In der FRITZ!Box-Oberfläche unter *Heimnetz -> Netzwerk -> Netzwerkeinstellungen* den Punkt **„Zugriff für Anwendungen zulassen“** aktivieren.
2. **Benutzerrechte:** Der verwendete FRITZ!Box-Benutzer benötigt Berechtigungen für *FRITZ!Box-Einstellungen*, *Smart Home* und *Sprachnachrichten/Telefonie*.
3. **CallMonitor für laufende Anrufe (optional):** Einmalig an einem angeschlossenen Telefon `#96*5*` wählen (zum Deaktivieren `#96*4*`).

## Lokale Entwicklung

Voraussetzungen: [Rust (stable)](https://rustup.rs/) und [Node.js 22+](https://nodejs.org/).

```powershell
npm install
npm run tauri dev
```

*(Falls die PowerShell-ExecutionPolicy `.ps1`-Skripte blockiert, `npm.cmd` statt `npm` verwenden.)*

### Tests & Build

```powershell
npm run build
cargo test -p fritz-api -p fritz-store
cargo check --workspace
```

## Releases & Auto-Updater

Das Repository enthält zwei GitHub-Actions-Workflows:

- **CI (`.github/workflows/ci.yml`):** Prüft Frontend-Build, TypeScript-Typen, Rust-Unit-Tests und den kompletten Workspace bei jedem Push und Pull Request.
- **Release & Updater (`.github/workflows/release.yml`):** Erzeugt automatisch signierte Windows-Installer (`NSIS` + `MSI`) sowie die `latest.json` für den integrierten Tauri-Auto-Updater.

### Neues Release veröffentlichen

1. Versionsnummer in `package.json`, `Cargo.toml` und `src-tauri/tauri.conf.json` erhöhen.
2. Committen und einen Versionstag pushen:
   ```powershell
   git tag v0.1.0
   git push origin main --tags
   ```
3. Der Release-Workflow baut, signiert und veröffentlicht das GitHub-Release automatisch. Bestehende Installationen erkennen das Update danach direkt unter **System -> FritzBoxApp-Updates**.
