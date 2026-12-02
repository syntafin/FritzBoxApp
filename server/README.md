# FritzBoxApp 24/7 Collector-Server (Synology NAS / Docker)

Dieser leichtgewichtige Rust-Server (~15–25 MB RAM) sammelt rund um die Uhr Statistiken von deiner FRITZ!Box, auch wenn dein PC ausgeschaltet ist:

- **Datendurchsatz & Datenvolumen** (alle 5 Sekunden)
- **Geräte-Onlinezeiten / Anwesenheit** (alle 60 Sekunden)
- **Smart-Home-Werte** (Temperatur & Leistung in Watt, alle 2 Minuten)
- **DSL-Leitungsdiagnose** (SNR, Dämpfung, Fehler, alle 5 Minuten)

## Einrichtung auf einer Synology NAS (Container Manager)

1. Kopiere das Repository auf dein NAS (z. B. nach `/volume1/docker/fritzbox-app`).
2. Passe in der **`docker-compose.yml` im Hauptordner** die Zugangsdaten (`FRITZ_HOST`, `FRITZ_USER`, `FRITZ_PASSWORD`, optional `API_TOKEN`) an.
   - **Wichtig bei Sonderzeichen im Passwort:** Falls dein Passwort ein `$`-Zeichen enthält, interpretiert Docker Compose das als Variable! Schreibe in der `docker-compose.yml` statt `$` einfach **`$$`** (z. B. `abc$$123` für `abc$123`).
3. Öffne im Synology **Container Manager** den Reiter **Projekt** -> **Erstellen**, wähle den **Hauptordner** (`/volume1/docker/fritzbox-app`, dort liegt die `docker-compose.yml` mit `context: .` und `dockerfile: server/Dockerfile`) und starte das Projekt.
   *(Alternativ per SSH: `cd /volume1/docker/fritzbox-app && docker compose up -d --build`)*
4. Prüfe im Browser `http://<NAS-IP>:8787/api/health` -> sollte `{"ok":true,...}` zurückgeben.
5. Trage in der **FritzBoxApp (Desktop)** unter **Verbindung** -> *24/7 Statistik-Server (Synology NAS)* die Adresse `http://<NAS-IP>:8787` (und ggf. das `API_TOKEN`) ein und klicke auf **Server testen** & **Einstellungen speichern**.
