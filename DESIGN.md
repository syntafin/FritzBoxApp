# DESIGN.md — FritzBoxApp

## Identität & Charakter
- **Produkt:** Lokale Desktop-App zur Überwachung und Steuerung einer FRITZ!Box im Heimnetz.
- **Charakter:** Sachliches, ruhiges Netzwerk- und Heim-Werkzeug. Klar, aufgeräumt, ohne Spielereien.
- **Zielgruppe:** Heimnetz-Nutzer, die Status, Durchsatz, Geräte, Smart Home und Telefonie auf einen Blick prüfen und direkt handeln wollen.

## Gestaltungs-Regler (Dials)
- **ENERGY:** 2 (zurückhaltend, klar strukturiert, Fokus auf echte Live-Daten statt Dekoration)
- **RHYTHM:** 2 (ruhiger Wechsel aus Status-Kopfzeile, kompakten Messwerten und strukturierten Listen/Karten je nach Inhalt)
- **MOTION:** 1 (nur funktionale Zustandswechsel wie Hover, Fokus und dezente Status-Übergänge; keine Endlos-Animationen)

## Farbsystem (Hell & Dunkel umschaltbar, Systemstandard)
Beide Modi sind vollwertig und erfüllen mindestens WCAG AA (4,5:1 für Fließtext, 3:1 für große Überschriften und UI-Grenzen).

### Basis- & Akzentfarben
- **Akzent (gezielt eingesetzt für aktive Navigation, primäre Aktion, Fokus-Hervorhebung):**
  - Hell: `#B42318` (Hover `#912018`, Text auf Akzent `#FFFFFF`)
  - Dunkel: `#E5534B` (Hover `#F06A62`, Text auf Akzent `#121417`)
- **Hell-Modus:**
  - Hintergrund (`--bg`): `#F5F6F8`
  - Oberfläche (`--surface`): `#FFFFFF`
  - Sekundärfläche (`--surface-subtle`): `#ECEFF3`
  - Primärtext (`--text`): `#14181D`
  - Sekundärtext (`--text-muted`): `#4A5564`
  - Rahmen (`--border`): `#D3D9E0`
- **Dunkel-Modus:**
  - Hintergrund (`--bg`): `#111418`
  - Oberfläche (`--surface`): `#181C22`
  - Sekundärfläche (`--surface-subtle`): `#20262E`
  - Primärtext (`--text`): `#EDF1F5`
  - Sekundärtext (`--text-muted`): `#9DA7B5`
  - Rahmen (`--border`): `#2D3540`
- **Zustandsfarben (nur für echte Systemzustände: Online/Verbunden, Warnung/Update, Fehler/Offline):**
  - Erfolg/Online: Hell `#065F46` auf `#ECFDF3` (Rand `#A7F3D0`) | Dunkel `#6EE7B7` auf `#0D2B22` (Rand `#14533E`)
  - Warnung/Update: Hell `#92400E` auf `#FFFBEB` (Rand `#FDE68A`) | Dunkel `#FCD34D` auf `#2E2209` (Rand `#6B4C0E`)
  - Fehler/Offline: Hell `#991B1B` auf `#FEF2F2` (Rand `#FECACA`) | Dunkel `#FCA5A5` auf `#2F1416` (Rand `#6E2226`)

## Typografie
- **Grundschrift:** `"Segoe UI Variable", "Segoe UI", system-ui, -apple-system, sans-serif` (fügt sich nativ in Windows ein und bleibt bei dichten Tabellen und Statuswerten gut lesbar).
- **Zahlen & technische Werte:** `font-variant-numeric: tabular-nums` für Durchsatzraten, IP-Adressen, Laufzeiten, Temperaturen und Watt-Werte, damit laufende Messwerte nicht springen.
- **Hierarchie:** Klare Größenstufen (Seitentitel `1.35rem`, Bereichstitel `1.05rem`, Fließtext `0.92rem`, Hilfstext `0.82rem`). Keine Großbuchstaben-Labels mit extremem Letter-Spacing.

## Layout & Navigation
- **Grundstruktur:** Schmale linke Navigationsleiste (`210px`, auf schmalen Fenstern einklappbar/oben) mit klar fokussierten Einzelansichten.
- **Navigationselemente:** Nur tatsächlich implementierte Bereiche erscheinen als aktive Ziele; noch ausstehende Phasen bleiben entweder weg oder sind klar als nicht aktiv gekennzeichnet.
- **Theme-Umschalter:** Direkt erreichbar in der Fußzeile der Navigationsleiste (System / Hell / Dunkel).
- **Flächen & Kanten:** Klare 1px-Rahmen statt starker Schatten, moderate Radien (`4px` für Eingaben/Buttons, `6px` für Panels), kein Glassmorphismus, kein Glow.

## Zustände & Bedienbarkeit
- Jede Datenansicht bietet echte **Lade-**, **Leer-** und **Fehlerzustände** mit Ursache und nächster Aktion.
- Alle interaktiven Elemente sind vollständig per Tastatur (`Tab`, `Enter`, `Space`, `Escape`) bedienbar und zeigen einen klaren Fokus-Ring (`:focus-visible`).
- Alle Messwerte stammen ausschließlich von der FRITZ!Box oder aus der lokalen Datenbank; keine Platzhalter-Zahlen.
