# OpsPulse: Designkonzept der Weboberfläche

Stand 28.11.2026. Gilt für `frontend/` (React 19, TypeScript, Vite, Tailwind CSS v4, shadcn/ui).
Tokens: `design/tokens.css`. Klickbare Entwürfe: `design/mockup/`. Screenshots: `design/mockup/screens/`.

Verbindlich darüber stehen `AICodeGuidelines/design/principles.md`, `writing.md`, `guard-tests.md`
und `owner.md`. Wo dieses Konzept etwas offen lässt, gelten sie.

---

## 1. Haltung und Leitidee

**Leitidee: ein Lagebild für genau einen Host.** OpsPulse verwaltet keinen Fuhrpark, sondern eine
Maschine. Die Oberfläche beantwortet deshalb immer zuerst dieselben drei Fragen, in dieser
Reihenfolge: Womit bin ich verbunden? Was braucht mich jetzt? Was darf ich hier tun?

Daraus folgen drei Bausteine, die das Produkt wiedererkennbar machen:

1. **Die Statuszeile.** Eine Zeile am unteren Rand, wie in tmux oder vim: Host, Agent-Verbindung,
   Steuerung an oder nur lesend, offene Alerts, angemeldete Person, Uhrzeit des Servers. Sie ist auf
   jeder Seite da und ändert nie ihren Platz. Auf dem Telefon wandert sie verkürzt nach oben.
2. **Der Lagesatz.** Die Übersicht hat keine Kachelwand mit großen Zahlen, sondern eine Überschrift,
   die den Zustand in einem Satz sagt („Drei offene Alerts, sonst läuft alles“), darunter die offenen
   Alerts und ein Lagebild mit einer Zeile je Modul. Jede Zeile ist ein Satz, kein Zähler.
3. **Das Pulsband.** Zustand über Zeit als Reihe schmaler Balken. Ruhe ist niedrig, ein Ausschlag ist
   hoch: in Ordnung 35 % Höhe, auffällig 68 %, gestört 100 %. Höhe und Farbe sagen dasselbe, man
   erkennt eine Störung also auch ohne Farbsehen. Es beruht auf echten Daten (`heartbeat_pings`,
   `container_observations`, `tls_checks`, `deliveries`) und taucht überall auf, wo es einen Verlauf
   gibt. Das ist das eine auffällige Element. Alles andere bleibt still.

**Eine Regel für die Schrift statt Dekoration:** Was wörtlich vom Host kommt (Unit-Namen, Pfade,
Hashes, Ports, IPs, Logzeilen, Messwerte), steht in der Mono. Was OpsPulse sagt (Beschriftungen,
Sätze, Knöpfe), steht in der Sans. So sieht man einer Zeichenkette an, ob man sie in ein Terminal
kopieren kann.

**Was das Konzept bewusst nicht tut:** kein Tiefschwarz mit Neongrün, keine Glows, keine
Farbverläufe, keine farbigen Rahmen um Gewähltes, keine farbigen Balken links, keine Kartenwand mit
gleichem Radius und Schatten, keine Versalien-Etiketten über Überschriften. „Terminal“ heißt hier
Dichte, Mono für Maschinentext, eine Statuszeile und Tastaturbedienung, nicht Kostüm.

---

## 2. Grundentscheidungen

| Thema | Entscheidung | Begründung |
|---|---|---|
| Schrift | Atkinson Hyperlegible Next (Sans) und Atkinson Hyperlegible Mono | Für Lesbarkeit entworfen: `0`/`O`, `1`/`l`/`I`, `rn`/`m` sind eindeutig, die Null ist durchgestrichen. Das zählt bei Hashes, Ports und Unit-Namen nachts auf dem Telefon. Eine Familie in zwei Schnitten, beide variabel (200–800), tabellarische Ziffern vorhanden. Lizenz SIL OFL 1.1. |
| Farbe | Graphit mit leichtem Blaustich, warmes Papierweiß als Text, Eisblau als einziger Akzent | Akzent kollidiert mit keiner Statusfarbe. Statusfarben gehören allein dem Status. |
| Theme | Dunkel als Standard, dazu Hell und „System“. Hoher Kontrast folgt `prefers-contrast` | Dunkel passt zum Bereitschaftsdienst nachts. Hell wird gebraucht: helles Büro, Beamer, Screenshots in Berichten, Menschen mit Astigmatismus. Da alle Farben Tokens sind, kostet es nur die zweite Wertetabelle. Die Prinzipien fordern ohnehin Hell, Dunkel und hohen Kontrast. |
| Diagramme | Apache ECharts (Apache-2.0), über `echarts/core` nur Linie, Balken, Raster, Tooltip, DataZoom, MarkLine, Canvas-Renderer | Telemetrie läuft live per SSE mit vielen Punkten. ECharts zeichnet auf Canvas und hängt neue Punkte an, ohne den React-Baum neu zu rendern. Recharts rendert jede Serie als SVG über React und wird bei Sekundentakt und mehreren tausend Punkten zäh. Zoom, Schwellenlinien und Zeitachsen sind eingebaut. Die Bundle-Größe ist zweitrangig, weil das Frontend im Binary liegt und im LAN ausgeliefert wird. |
| Kleine Verläufe | Pulsband, Verlaufslinie und Balkenanzeige sind eigene Komponenten (CSS und ein `<svg>`) | In einer Tabelle mit 50 Zeilen wären 50 Chart-Instanzen Verschwendung. |
| Icons | Lucide (`lucide-react`, ISC), 16 px, Strichstärke 1,6. Dazu sieben eigene gefüllte Statuszeichen | Lucide ist die Grundlage von shadcn/ui, wird pro Icon gebündelt, braucht kein CDN. Statuszeichen sind eigene Formen, damit Status nie nur Farbe ist (siehe 6.3). |
| Editor | Monaco, lokal gebündelt, als eigener Chunk nachgeladen. Auf dem Telefon kein Monaco | Details in 12.7. |
| Echtzeit | Ein `EventSource` je sichtbarem Strom, zentral verwaltet | Details in 12.2. |

**Schriften im Bundle** (kein CDN, kein Google Fonts zur Laufzeit):

- `atkinson-hyperlegible-next-latin-wght-normal.woff2` (34 kB) und, sobald Polnisch, Tschechisch
  oder Türkisch gebraucht wird, `-latin-ext-`.
- `atkinson-hyperlegible-mono-latin-wght-normal.woff2` (18 kB).
- Quelle: npm `@fontsource-variable/atkinson-hyperlegible-next` und `-mono` als
  Entwicklungsabhängigkeit, Vite kopiert die Dateien. Lizenztexte liegen in `design/mockup/fonts/`
  und gehören in die Drittlizenzen des Binaries.
- `font-display: swap`, beide Dateien per `<link rel="preload">`.
- Kursive wird nicht geladen. Hervorhebung geschieht über Gewicht.

---

## 3. Informationsarchitektur und Navigation

### 3.1 Bereiche

Sechs Gruppen in der Seitenleiste. Die Gruppierung folgt der Frage, die jemand hat, nicht dem Aufbau
des Backends.

| Gruppe | Eintrag | Route | Inhalt |
|---|---|---|---|
| (ohne) | Übersicht | `/` | Lagesatz, offene Alerts, Lagebild, Auslastung, Host |
| | Alerts | `/alerts` | Offen, bestätigt, erledigt; Regeln |
| Dienste | Container | `/containers`, `/containers/:name` | Liste, Detail mit Logs, Quadlet, Verlauf |
| | Quadlets | `/quadlets`, `/quadlets/:scope/:name` | Dateien, Editor |
| | Proxy | `/proxy/file`, `/proxy/routes`, `/proxy/certs` | Caddyfile mit Verlauf, Routen, Zertifikate |
| | Systemd | `/units`, `/units/:scope/:unit` | Angeheftete Units, Journal |
| Host | Telemetrie | `/host` | CPU, RAM, Swap, Platten je Mount, Netz |
| | Ports | `/host/ports` | Offene Ports mit Prozess |
| | Updates | `/host/updates` | Offene Pakete, Neustart-Radar |
| | Sicherheit | `/security/firewall`, `/selinux`, `/sessions`, `/logins` | Firewall, SELinux, Sitzungen, abgewiesene Logins |
| Wächter | Heartbeats | `/heartbeats`, `/heartbeats/:uuid` | Liste, Detail mit Meldungen |
| | TLS-Radar | `/tls`, `/tls/:id` | Endpunkte, Prüfverlauf |
| | Config-Drift | `/drift`, `/drift/:id` | Überwachte Dateien, Revisionen, Diff |
| Werkzeuge | File-Drop | `/files` | Hochladen, Kurzlinks |
| | Webhook-Relay | `/relay/deliveries`, `/sources`, `/targets` | Zustellungen, Quellen, Ziele |
| Verwaltung | Audit-Log | `/audit` | Einträge, Kettenprüfung |
| | Benutzer | `/users` | Konten, Rollen (nur Admin) |
| | API-Tokens | `/tokens` | Eigene Tokens, als Admin alle |
| | Einstellungen | `/settings` | Instanz, Anmeldung, Aufbewahrung, Darstellung |
| außerhalb | Anmeldung | `/login` | |
| öffentlich | Download-Seite | `/d/:slug` | File-Drop-Empfänger, ohne App-Rahmen |

Zustand, der teilbar sein soll, steht in der URL: gewählter Tab, Filter, gewählte Zeile, Zeitraum.
Ein Link aus dem Chat der Bereitschaft öffnet genau diese Ansicht.

### 3.2 Rahmen der App

```
ab 1280 px                                   768 bis 1279 px          unter 768 px
+----------+---------------------------+     +--+------------------+   +----------------+
| OpsPulse |  Seitenkopf               |     |  | Seitenkopf       |   | Host   Agent Q |
| Suchen   |  ------------------------ |     |  | ---------------- |   +----------------+
|          |                           |     |  |                  |   | Seitenkopf     |
| Übersicht|  Inhalt, höchstens        |     |  | Inhalt           |   | Inhalt         |
| Alerts 3 |  1440 px breit            |     |  |                  |   |                |
| Dienste  |                           |     |  |                  |   |                |
|  ...     |                           |     |  |                  |   +----------------+
+----------+---------------------------+     +--+------------------+   | Üb Al Co He Me |
| Host | Agent | Steuerung | Alerts  Uhr |   | Statuszeile         |   +----------------+
+----------------------------------------+   +---------------------+
```

- **Seitenleiste** 232 px, darunter Symbolleiste 56 px mit Tooltips rechts neben dem Symbol. Aktueller
  Eintrag: `--bg-active` und kräftigeres Gewicht, kein Balken, kein Rahmen. Der Zähler an „Alerts“ trägt
  das Statuszeichen der höchsten offenen Stufe; in der Symbolleiste steht dafür ein Punkt in der Farbe
  dieser Stufe am Glockensymbol.
- **Aufbau der Seitenleiste:** Kopf (Wortmarke, Umschalter) und Suchfeld oben, Fuß (Konto mit Name und
  Rolle, Abmelden) unten stehen fest; nur die Einträge dazwischen rollen, mit ausgeblendeter Kante,
  solange in die Richtung noch etwas liegt. So wird nichts gestaucht und Konto und Abmelden sind in
  jeder Fensterhöhe erreichbar. In Fenstern unter 832 px Höhe rücken die Einträge auf 28 px zusammen.
- **Umschalter** im Kopf klappt ab 768 px zwischen Seitenleiste und Symbolleiste um. Die Wahl gilt in
  diesem Browser; wer zur Form zurückkehrt, die die Fensterbreite ohnehin vorsieht, gibt die Wahl
  wieder an die Breite ab.
- **Statuszeile** 28 px, Mono 12 px. Segmente von links: Host, Agent, Steuerung, kritische Alerts,
  Warnungen. Rechts: Person und Rolle, Theme, Uhrzeit des Servers mit Zeitzone. Segmente sind
  Knöpfe: „Agent“ öffnet ein Popover mit Version, Protokoll und letztem Lebenszeichen, „Alerts“
  springt zur gefilterten Liste. Unter 1280 px fallen Warnungen und Person weg.
- **Kopfzeile mobil** 44 px: Hostname, Agent-Punkt, bei Bedarf „nur lesend“, Suche.
- **Tab-Leiste mobil** 56 px: Übersicht, Alerts (mit Zähler), Container, Heartbeats, Mehr. „Mehr“
  öffnet die vollständige Navigation als Fach von links (dieselbe Gliederung wie die Seitenleiste,
  Ziele 44 px, Konto und Abmelden im Fuß). Ein Tipp auf einen Eintrag schließt das Fach.
- **F6** springt zwischen Seitenleiste, Inhalt und Statuszeile. Ein Sprunglink „Zum Inhalt“ ist das
  erste fokussierbare Element.

### 3.3 Seitenkopf

Brotkrumen (nur ab der zweiten Ebene), Titel (`h1`), ein Satz Unterzeile mit dem Wichtigsten, rechts
die Aktionen. Höchstens eine Hauptaktion (`btn-primary`) je Seite. Bei Objekten steht der Zustand
direkt neben dem Namen im Titel.

---

## 4. Layout und Raster

- **Raster:** 4 px. Inhaltsbereich höchstens 1440 px, Seitenrand 24 px (mobil 16 px), 12 Spalten,
  Spaltenabstand 16 px.
- **Umbruch nach Breite des Inhaltsbereichs, nicht des Fensters.** `<main>` ist ein Container
  (`container: main / inline-size`). Ob eine Tabellenspalte Platz hat, hängt davon ab, ob daneben
  die Seitenleiste steht. Fensterbreite steuert nur den Rahmen (Seitenleiste, Symbolleiste,
  Tab-Leiste).

| Inhaltsbreite | Wirkung |
|---|---|
| unter 640 px | Telefon-Darstellung: Tabellen zeigen Zustand und Namen mit zweiter Zeile, Nebenspalten weg, Zeilen 48 px, Schnellaktionen der Zeilen weg |
| unter 800 px | Spaltenlayouts werden einspaltig, Spalten der Stufe `md` weg |
| unter 1200 px | Spalten der Stufe `lg` weg (Image, Pulsband in breiten Tabellen) |
| ab 1152 px | Liste und Detail nebeneinander (`split`), Detail bleibt beim Scrollen stehen |
| unter 1500 px | Spalten der Stufe `xl` weg (Ports) |

- **Welche Spalte zuerst weicht**, legt jede Tabelle fest. Regel: Zustand und Name bleiben immer.
  Danach bleibt, was die Bereitschaft zum Handeln braucht (Neustarts, Fälligkeit), vor dem, was nur
  beschreibt (Image, Takt).
- **Drei Seitenformen:**
  1. *Liste:* Werkzeugzeile (Filter-Chips, Suche), Tabelle in einer Tafel.
  2. *Liste mit Detail:* links Tabelle, rechts Tafel des gewählten Eintrags. Unter 1152 px
     Inhaltsbreite öffnet das Detail als eigene Seite (mobil) oder als Seitenfach von rechts (480 px).
  3. *Objektseite:* Kopf mit Zustand und Aktionen, Tabs, links Hauptinhalt (8 Spalten), rechts
     Eckdaten (4 Spalten).
- **Kein waagerechtes Scrollen der Seite** bei 360, 390, 768, 900, 1024, 1280, 1440, 1920 px. Für
  die Mockups geprüft, auch dass keine Tabelle seitlich rollen muss. Ausnahme mit eigenem
  Rollbalken: Code, Diff und Logs ohne Zeilenumbruch.
- **Kein Springen:** Tabellen laden mit Skelettzeilen in endgültiger Höhe, Zahlen stehen in der Mono
  und rechtsbündig, Live-Werte ändern nie die Spaltenbreite.

---

## 5. Typografie

Zwei Familien, klare Rollen:

| Rolle | Familie | Verwendung |
|---|---|---|
| `--font-sans` | Atkinson Hyperlegible Next | Alles, was OpsPulse sagt |
| `--font-mono` | Atkinson Hyperlegible Mono | Alles, was wörtlich vom Host kommt, alle Messwerte, Statuszeile, Code, Logs, Tastenkürzel |

Für beide gilt `font-variant-numeric: tabular-nums` (auf `body`), für die Mono zusätzlich
`font-variant-ligatures: none`.

| Token | Größe / Zeile | Gewicht | Einsatz |
|---|---|---|---|
| `text-xs` | 12 / 16 | 400, 500 | Tabellenkopf, Statuszeile, Marken, zweite Zeile in Tabellen |
| `text-sm` | 13 / 18 | 400 | Tabellen, Logs, Code, Feldbeschriftung |
| `text-base` | 14 / 20 | 400 | Fließtext, Knöpfe, Navigation |
| `text-md` | 16 / 24 | 650 | Dialogtitel, Eingabe der Befehlspalette |
| `text-lg` | 20 / 28 | 650 | Seitentitel, einzelner Messwert |
| `text-xl` | 24 / 32 | 650 | Titel der Anmeldung |
| `text-2xl` | 32 / 40 | 500 | Reserve für eine Telemetrie-Kennzahl, sonst nicht |

- Drei Gewichte: 400 (`regular`), 500 (`medium`, Beschriftungen), 650 (`strong`, Titel, Namen,
  Gewähltes). Kein anderes Gewicht im Code.
- Laufweite 0, ab `text-lg` −0,01 em. Keine Versalien für Beschriftungen, keine gesperrte Schrift.
- Zeilenlänge für Sätze höchstens 72 Zeichen (`max-width: 72ch` an Unterzeilen und Hinweisen).
- Unter 768 px steht die Wurzel auf 106,25 %. Dadurch wächst die ganze Skala um etwa 6 %, ohne dass
  eine Komponente eigene Mobilgrößen braucht.
- **Zahlen:** Messwerte in Mono, rechtsbündig, Einheit durch geschütztes Leerzeichen getrennt
  („61 %“, „1,4 GiB“). Dezimalkomma, Tausenderpunkt. Binäre Einheiten (KiB, MiB, GiB), weil die
  Werte so vom Kernel kommen.
- **Sätze:** Satzschreibung, keine Titelschreibung. Anführungen „…“. Bereiche mit Halbgeviertstrich
  (9–17 Uhr).

---

## 6. Farbsystem

Alle Werte stehen in `tokens.css`. Hex ist die Quelle, OKLCH steht als Kommentar daneben.
Im Code gibt es außerhalb dieser Datei keine literale Farbe.

### 6.1 Flächen, Linien, Text (dunkel)

| Token | Hex | OKLCH | Rolle |
|---|---|---|---|
| `--bg` | `#14171c` | 20.4% 0.011 261 | Hintergrund der App |
| `--surface` | `#1a1e24` | 23.4% 0.013 258 | Tafeln, Seitenleiste |
| `--surface-2` | `#20252c` | 26.3% 0.015 257 | Tabellenkopf, Felder, Knöpfe |
| `--surface-3` | `#262c34` | 29.1% 0.017 256 | Dialog, Popover, Menü |
| `--code-bg` | `#0f1216` | 18.1% 0.010 256 | Logs, Editor, Diff, Statuszeile |
| `--bg-hover` | `#242a32` | 28.3% 0.017 256 | Hover |
| `--bg-active` | `#2c333d` | 31.9% 0.020 257 | gewählt, aktuell, gedrückt |
| `--border` | `#2c333c` | | gliedernde Haarlinie |
| `--border-strong` | `#3d4651` | | Kante von Knöpfen, Grundlinie des Pulsbands |
| `--border-control` | `#6b7684` | | Kante von Eingabefeldern, 3,3:1 bis 3,9:1 auf allen Flächen |
| `--text` | `#e9e7e2` | 92.8% 0.007 89 | Haupttext |
| `--text-muted` | `#b1b5bb` | 77.2% 0.010 258 | Nebentext |
| `--text-subtle` | `#979ea8` | 69.7% 0.017 257 | Meta, Tabellenkopf, Zeitstempel |
| `--accent` | `#7cc4e8` | 78.6% 0.088 231 | Links, Hauptaktion, Live-Punkt |
| `--focus-ring` | `#d3d6da` | | Fokusring, neutral |

Tiefe entsteht durch Helligkeit der Fläche, nicht durch Schatten. Schatten (`--shadow-overlay`)
tragen nur Dialog, Popover, Menü, Meldung und der schwebende Knopf im Log.

### 6.2 Status

Fünf Bedeutungen, überall dieselben. Jede hat Vordergrund (Symbol, kleiner Text, Füllung von Balken)
und eine getönte Fläche (`-soft`) für Marken und Hinweise.

| Bedeutung | Token | dunkel | hell | Zeichen | Höhe im Pulsband |
|---|---|---|---|---|---|
| in Ordnung | `--ok` | `#6fcf8e` | `#17703b` | gefüllter Kreis mit Haken | 35 % |
| auffällig | `--warn` | `#e8b64c` | `#855600` | gefülltes Dreieck mit Ausrufezeichen | 68 % |
| gestört | `--crit` | `#ff8a8a` | `#b3261e` | gefülltes Achteck mit Kreuz | 100 % |
| unbekannt | `--unknown` | `#a3aab4` | `#59626e` | gestrichelter Ring mit Punkt | 2 px Grundlinie |
| pausiert | `--paused` | `#aab1e6` | `#4f4ca6` | gefülltes Quadrat mit Pausenzeichen | 35 %, quer gestreift |
| neu (Sonderfall von unbekannt) | `--unknown` | | | leerer Ring | 2 px |
| Hinweis | `--accent` | | | gefüllter Kreis mit i | |

Zuordnung der Zustände aus Protokoll und Schema:

| Quelle | in Ordnung | auffällig | gestört | unbekannt | pausiert |
|---|---|---|---|---|---|
| Heartbeat | `up` „pünktlich“ | `late` „verspätet“ | `down` „ausgeblieben“, `failed` „fehlgeschlagen“ | `new` „neu“ | `paused` „pausiert“ |
| Container | läuft und healthy, läuft ohne Health-Check | `starting` länger als erwartet | unhealthy oder Neustart-Schleife „Zombie“, Exit-Code ungleich 0 „abgestürzt“ | beendet mit 0 „beendet“, „startet“ | „pausiert“ |
| Unit (`ActiveState`) | `active` | `maintenance`, `reloading`, `refreshing` | `failed` | `inactive`, `activating`, `deactivating`, `unknown` | |
| TLS-Endpunkt | `ok` „gültig“ | `warning` (unter 30 oder 14 Tagen) | `critical` (unter 3 Tagen), `expired`, `invalid`, `unreachable` | `unknown` „noch nicht geprüft“ | Prüfung aus |
| Drift | `in_sync` „unverändert“ | `drifted` „weicht ab“ | `missing` „fehlt“, `error` | `unknown`, `not_allowed` „nicht freigegeben“ | Überwachung aus |
| Zustellung | `delivered` | `failed` „Wiederholung geplant“ | `dead` „aufgegeben“ | `pending`, `in_flight` | Ziel aus |
| Alert | erledigt | `warning` | `critical` | | bestätigt (eigene Marke, bleibt in der Liste) |
| Audit | `success` „ausgeführt“ | `denied` „abgelehnt“ (Schloss) | `failure` „fehlgeschlagen“ | | |
| Journal (`SyslogPriority`) | | `warning` | `emerg` bis `err` | `debug` gedämpft | |

Regeln:

- **Status nie nur über Farbe.** Jede Statusanzeige ist Zeichen plus Wort. In sehr schmalen Spalten
  darf das Wort entfallen, dann trägt das Zeichen `role="img"` mit `aria-label` und einen Tooltip.
- **Statusfarbe nie als Rahmen.** Sie steht in Zeichen, kleinem Text, Balkenfüllung und getönten
  Flächen. Eine Fehlerzeile im Log bekommt `--crit-soft` als Hintergrund, keine Linie.
- **Sparsam.** In einer gesunden Tabelle ist nur das kleine grüne Zeichen farbig. Der Rest ist grau.
  Farbe heißt: hier ist etwas.
- Balkenanzeigen (CPU, Platte) sind neutral grau, ab 80 % `--warn`, ab 92 % `--crit`. Schwellen sind
  Einstellungen.

### 6.3 Kontrast (berechnet, WCAG 2.x)

Text und Statusvordergrund auf den Flächen, auf denen sie vorkommen. Mindestwert 4,5:1.

| Vordergrund | dunkel: `bg` | `surface` | `surface-2` | `bg-active` | hell: `bg` | `surface` | `bg-active` |
|---|---|---|---|---|---|---|---|
| `--text` | 14,5 | 13,5 | 12,5 | 10,3 | 15,2 | 16,9 | 13,0 |
| `--text-muted` | 8,7 | 8,1 | 7,5 | 6,2 | 7,1 | 7,9 | 6,1 |
| `--text-subtle` | 6,7 | 6,2 | 5,7 | 4,7 | 5,6 | 6,2 | 4,8 |
| `--accent` | 9,3 | 8,7 | 8,0 | 6,6 | 5,9 | 6,5 | 5,0 |
| `--ok` | 9,4 | 8,8 | 8,1 | 6,7 | 5,5 | 6,2 | 4,7 |
| `--warn` | 9,6 | 8,9 | 8,2 | 6,8 | 5,7 | 6,3 | 4,9 |
| `--crit` | 7,9 | 7,4 | 6,8 | 5,6 | 5,9 | 6,5 | 5,0 |
| `--unknown` | 7,7 | 7,1 | 6,6 | 5,4 | 5,6 | 6,2 | 4,8 |
| `--paused` | 8,7 | 8,1 | 7,4 | 6,2 | 6,5 | 7,2 | 5,5 |

| Paar | dunkel | hell |
|---|---|---|
| Statusfarbe auf eigener `-soft`-Fläche (ok / warn / crit / unknown / paused) | 7,1 / 7,0 / 6,4 / 5,9 / 6,8 | 5,3 / 5,4 / 5,4 / 5,2 / 5,8 |
| `--text` auf `--diff-add-bg` / `--diff-del-bg` | 11,5 / 12,5 | 14,5 / 13,8 |
| `--on-accent` auf `--accent` (Hauptknopf) | 9,2 | 6,5 |
| `--on-danger` auf `--danger-fill` (gefährlicher Knopf) | 5,2 | 6,5 |
| `--focus-ring` auf `--bg` / `--surface-3` | 12,3 / 9,7 | 7,1 / 7,9 |
| `--border-control` auf `bg` / `surface` / `surface-2` | 3,9 / 3,6 / 3,3 | 3,4 / 3,8 / 3,5 |

`--border` und `--border-strong` sind reine Gliederung und tragen keine Bedeutung, sie müssen 3:1
nicht erreichen. Alles, was Bedeutung trägt (Statuszeichen, Balken, Pulsband, Feldkanten), liegt
über 3:1. Der Guard-Test rechnet diese Tabelle für jedes Theme nach (siehe 16).

### 6.4 Helles Theme und hoher Kontrast

Hell nutzt dieselben Token-Namen: kühles Papiergrau `#f2f3f5`, weiße Tafeln, Text `#191d23`, Akzent
`#0b648f`. Logs und Editor werden hell mit, sie bleiben nicht dunkel, damit der Bildschirm nicht
zweigeteilt ist.

`prefers-contrast: more` hebt Text auf Weiß beziehungsweise Schwarz, macht Haarlinien sichtbar
(mindestens 3:1) und den Fokusring maximal. Es ist kein eigenes Theme zum Auswählen, es folgt dem
System.

Einstellung „Darstellung“: Dunkel, Hell, System. Wirkt sofort, wird je Benutzer gespeichert.

---

## 7. Abstände, Radien, Rahmen, Ebenen

- **Abstände:** Vielfache von 4 px. In Tafeln 16 px innen, zwischen Tafeln 16 px, zwischen
  Abschnitten einer Seite 24 px. Tabellenzellen 12 px waagerecht.
- **Höhen:** Knopf und Feld 32 px (mobil 44 px), Tabellenzeile 36 px (mobil 48 px, zweizeilig
  mehr), Tab 36 px, Navigationseintrag 32 px, Statuszeile 28 px.
- **Radien nach Rang:** 2 px (Pulsband, Marken, Tastenkürzel), 4 px (Knöpfe, Felder, Chips),
  6 px (Tafeln, Menüs, Hinweise), 10 px (Dialog, Blatt von unten). Rund nur Schalter und Live-Punkt.
- **Rahmen:** 1 px. Tafeln haben eine Haarlinie und keinen Schatten. Innerhalb einer Tafel trennen
  Haarlinien die Zeilen. Gesperrte Knöpfe haben eine gestrichelte Kante.
- **Fokus:** `outline: 2px solid var(--focus-ring)`, Abstand 2 px, nur bei `:focus-visible`,
  überall derselbe.
- **Ebenen:** `--z-sticky` 10, `--z-shell` 20, `--z-drawer` 30, `--z-dialog` 40, `--z-palette` 50,
  `--z-toast` 60. Kein anderer `z-index` im Code.

---

## 8. Bewegung

Bewegung zeigt, was sich durch eine Handlung geändert hat. Sonst steht die Oberfläche still.

| Anlass | Bewegung | Dauer |
|---|---|---|
| Hover, Druck | Hintergrundfarbe | 100 ms |
| Menü, Popover, Tab-Wechsel | Deckkraft, 4 px Versatz | 160 ms |
| Dialog, Seitenfach, Blatt von unten | Deckkraft und Verschiebung | 220 ms |
| Live-Verbindung steht | Der Punkt blinkt dreimal, dann steht er | 3 × 0,9 s |
| Zeile ändert ihren Zustand | Hintergrund blitzt einmal neutral auf (`--bg-active`) | 0,8 s |

- Keine Einblend-Animationen beim Laden, keine dauerhaft laufenden Animationen, kein Zählen von
  Zahlen. Neue Logzeilen erscheinen ohne Effekt.
- Skelette pulsieren nicht, sie sind ruhige Flächen.
- Nur `transform` und `opacity`, nichts, das das Layout neu berechnet.
- `prefers-reduced-motion`: alle Dauern 0, kein Blinken, kein Aufblitzen.

---

## 9. Iconografie

- **Lucide**, 16 px in Text und Knöpfen, 20 px in der Tab-Leiste, Strich 1,6, `currentColor`.
- Icons stehen nie allein, außer bei Knöpfen in Werkzeugzeilen. Die haben `aria-label` und Tooltip
  mit demselben Text.
- Feste Zuordnung der Module: Übersicht `layout-dashboard`, Alerts `bell`, Container `box`,
  Quadlets `file-cog`, Proxy `route`, Systemd `cog`, Telemetrie `activity`, Ports `network`,
  Updates `package-check`, Sicherheit `shield`, Heartbeats `heart-pulse`, TLS-Radar `radar`,
  Config-Drift `file-diff`, File-Drop `upload`, Webhook-Relay `webhook`, Audit-Log `scroll-text`,
  Benutzer `users`, API-Tokens `key-round`, Einstellungen `settings`.
- Aktionen: Starten `play`, Stoppen `square`, Neu starten `rotate-cw`, Neu laden `refresh-cw`,
  Anhalten `pause`, Zum Ende `arrow-down-to-line`, Kopieren `copy`, Zurücksetzen `undo-2`,
  Löschen `trash-2`, gesperrt `lock`.
- Akteure im Audit-Log: Person `user`, API-Token `bot`, System `server`.
- **Statuszeichen** sind sieben eigene, gefüllte Formen im 16er-Raster (siehe
  `mockup/assets/icons.js`, Symbole `s-ok`, `s-warn`, `s-crit`, `s-unknown`, `s-paused`, `s-new`,
  `s-info`). Sie unterscheiden sich in der Silhouette: Kreis, Dreieck, Achteck, gestrichelter Ring,
  Quadrat, leerer Ring. Im Frontend eine Komponente `<StatusGlyph kind>`.
- Wortmarke: der Schriftzug „OpsPulse“ in der Sans, Gewicht 650, davor eine Pulslinie als Zeichen.
  Die Pulslinie ist zugleich das Favicon.

---

## 10. Komponenteninventar

Basis ist shadcn/ui (Radix). Jede Komponente wird auf die Tokens umgestellt, Standardfarben,
Schatten und Ringe von shadcn entfallen.

| Komponente | Basis | Anpassung |
|---|---|---|
| `Button` | shadcn | Varianten `default` (neutral), `primary`, `danger`, `ghost`, `icon`. Kein Ring, Fokus aus Token. `aria-disabled` statt `disabled`, damit gesperrte Knöpfe fokussierbar bleiben und erklären können |
| `Input`, `Select`, `Checkbox`, `Switch`, `Textarea` | shadcn | Kante `--border-control`. Fehler: Text und Zeichen unter dem Feld, `aria-invalid`, kein roter Rahmen |
| `Chip` (Filter) | eigen | `aria-pressed`, Zähler in Mono |
| `Tabs` | shadcn | Gewählt: `--bg-active` und Gewicht, kein Unterstrich in Akzentfarbe |
| `Table` | shadcn plus TanStack Table | Klebender Kopf, Sortierung per Klick und Tastatur, Zeilenauswahl mit Pfeiltasten, Spaltenstufen `sm` bis `xl`, ab 200 Zeilen virtualisiert |
| `Panel` | eigen | Tafel mit Kopf, ersetzt `Card`. Keine Schatten |
| `StatusGlyph`, `Status` | eigen | Zeichen plus Wort, siehe 6.2 |
| `Tag` | shadcn `Badge` | Rechteckig, 2 px Radius, getönte Fläche |
| `PulseBand` | eigen | Siehe 12.1 |
| `Sparkline`, `Meter` | eigen | SVG beziehungsweise CSS |
| `TimeSeriesChart` | ECharts | Thema aus Tokens, siehe 12.8 |
| `LogStream` | eigen | Siehe 12.2 |
| `CodeEditor`, `CodeView` | Monaco, `<pre>` | Siehe 12.7 |
| `DiffView` | eigen, optional Monaco-Diff | Siehe 12.3 |
| `KeyValue` | eigen | `<dl>`, Wert umbricht, lange Hashes in Gruppen |
| `CopyLine` | eigen | Mono-Zeile mit Kopierknopf, Rückmeldung „Kopiert“ im Knopf für 2 s |
| `Notice` | shadcn `Alert` | Getönte Fläche plus Zeichen, kein Balken links |
| `Dialog`, `AlertDialog` | shadcn | Siehe 12.4. Mobil als Blatt von unten |
| `Drawer` (Seitenfach) | shadcn `Sheet` | 480 px von rechts, mobil ganze Seite |
| `Popover`, `DropdownMenu`, `Tooltip` | shadcn | Fläche `--surface-3` |
| `CommandPalette` | shadcn `Command` (cmdk) | Siehe 12.6 |
| `Toast` | shadcn `Sonner` | Am Computer unten links im Inhaltsbereich, am Telefon oben unter der Kopfzeile: dort sitzt nie eine Hauptaktion (Seitenkopf, Seitenfach und Dialogfuß liegen rechts, mittig oder unten). Meldungen fangen keine Klicks ab. Nur Rückmeldung auf eigene Aktionen, nie für Alerts |
| `EmptyState`, `ErrorState`, `Skeleton` | eigen | Siehe 11 |
| `StatusLine`, `Sidebar`, `TabBar`, `PageHeader` | eigen | Siehe 3.2 |
| `RelativeTime` | eigen | „vor 4 Min.“, Tooltip mit vollem Zeitstempel, aktualisiert sich einmal je Minute |
| `Kbd` | eigen | Deutsche Tastennamen: Strg, Umschalt, Eingabe, Esc, Entf |

---

## 11. Zustände

Jede Ansicht kennt diese Zustände. Der Rahmen (Seitenleiste, Kopf, Statuszeile) bleibt in allen
stehen.

| Zustand | Darstellung | Text (Muster) |
|---|---|---|
| **Lädt** (erstes Mal) | Skelettzeilen in endgültiger Höhe, Kopf und Filter schon da. Nach 300 ms sichtbar, vorher nichts | kein Text, `aria-busy` |
| **Aktualisiert** | Inhalt bleibt stehen, keine Überlagerung | Statuszeile zeigt den Live-Punkt |
| **Leer** (noch nichts angelegt) | Ein Satz, was hier stehen wird, und die Aktion zum Anlegen | „Noch kein Heartbeat. Lege einen an und trage die Ping-Adresse in deinen Cronjob ein.“ Knopf: „Heartbeat anlegen…“ |
| **Leer** (Filter trifft nichts) | Ein Satz und „Filter zurücksetzen“ | „Kein Container passt zu „redis-old“.“ |
| **Leer, und das ist gut** | Zeichen „in Ordnung“ und ein Satz | „Keine offenen Alerts.“ |
| **Fehler** (Anfrage scheitert) | `Notice` in Rot an der Stelle des Inhalts, mit dem, was fehlschlug, dem Grund in Klartext, dem Rohtext zum Aufklappen und „Erneut versuchen“ | „Die Updates konnten nicht geprüft werden: `dnf` hat nach 60 Sek. nicht geantwortet.“ |
| **Agent nicht erreichbar** | Statuszeile: Segment „Agent getrennt seit 14:31“ auf `--crit-soft`. Oben auf jeder Seite, die den Agent braucht, ein Hinweis. Die letzten bekannten Daten bleiben stehen, gedämpft, mit „Stand 14:31:02“. Steuerknöpfe gesperrt. Module ohne Agent (Heartbeats, TLS-Radar, File-Drop, Relay, Audit, Benutzer) arbeiten normal | „Der Agent antwortet nicht. Du siehst den Stand von 14:31:02. Prüfe auf dem Host `systemctl status opspulse-agent`.“ |
| **Live-Verbindung getrennt** | Statuszeile: „Live getrennt, neuer Versuch in 5 Sek.“ Ströme zeigen eine Trennzeile | „Verbindung getrennt um 14:31:02. Wird neu aufgebaut.“ |
| **Keine Berechtigung** (Rolle) | Seite: Zeichen „Schloss“, ein Satz, kein Inhalt. Einzelne Aktion: Knopf gesperrt mit Tooltip | „Dafür brauchst du die Rolle Operator. Deine Rolle: Betrachter.“ |
| **Nicht freigegeben** (Allowlist des Agents) | An der Unit oder Datei eine Marke, Aktion gesperrt | „Diese Unit steht nicht auf der Allowlist des Agents.“ |
| **Nur lesend** (Steuerung aus) | Siehe 12.5 | |
| **Auf diesem Host nicht vorhanden** (`Unsupported`, `HostCapabilities`) | Der Eintrag bleibt in der Navigation, die Seite sagt es in einem Satz | „Auf diesem Host läuft kein firewalld. Gefunden: nftables.“ |
| **Konflikt** (`Conflict`, Datei seit dem Lesen geändert) | Dialog mit drei Wegen: Unterschied ansehen, eigene Fassung als Entwurf behalten und neu laden, verwerfen | „Die Caddyfile wurde seit 14:20 auf dem Host geändert.“ |
| **Prüfung abgelehnt** (`ValidationFailed`) | Ausgabe unter dem Editor, Zeile im Editor markiert, „Anwenden…“ bleibt gesperrt | „Prüfung fehlgeschlagen: unbekannte Direktive „reverse_prxy“ in Zeile 17.“ |
| **Ausgelastet** (`Busy`) | Meldung, automatischer zweiter Versuch nach 2 Sek. | „Der Agent ist ausgelastet. Neuer Versuch läuft.“ |

Fehlertexte sagen, was scheiterte und was zu tun ist. Ein roher Fehlercode steht nie allein, er
steht aufklappbar unter dem Satz.

---

## 12. Übergreifende Muster

### 12.1 Pulsband

`<PulseBand items={[{state, from, to, label}]} />`

- Segmente 4 px breit, 2 px Abstand, 20 px hoch, auf einer Grundlinie. Höhe und Farbe nach 6.2.
  Pausiert ist quer gestreift, „keine Daten“ ist ein 2-px-Strich.
- Zwei Arten von Achse: *je Ereignis* (Heartbeat: die letzten 30 Läufe) oder *je Zeitfenster*
  (Container, TLS, Übersicht: 24 Stunden in 26 Fenstern, ein Fenster zeigt den schlechtesten Zustand
  darin). Die Spaltenüberschrift sagt, welche („Letzte 30 Läufe“, „24 Stunden“).
- `role="img"` mit einem Satz als `aria-label` („29 Läufe erfolgreich, einer verspätet, der letzte
  ausgeblieben“). Hover und Fokus auf einem Segment zeigen Zeit und Zustand im Tooltip, mit
  Pfeiltasten wandert man durch die Segmente.
- Eine Legende steht einmal je Seite im Kopf der Tafel, nicht an jeder Zeile.
- In Tabellen weicht das Pulsband unter 1200 px Inhaltsbreite, auf der Detailseite bleibt es.

### 12.2 Live-Strom (Container-Logs, Journal)

Quelle ist `JournalFollow` über SSE. Der Server reicht `JournalEntry` und `Lagged` durch.

```
+---------------------------------------------------------------------------+
| (•) Live, folgt dem Ende   [ Zeilen filtern ]  [Alle Stufen v] [Anhalten] |
+---------------------------------------------------------------------------+
| Heute, 28.11.2026 ------------------------------------------------------- |
| 14:31:02.114     GET /status.php 200 11ms                                 |
| 14:31:15.002  △  Memcache: Antwort nach 812ms, Schwelle 500ms             |
| /// 214 Zeilen fehlen hier. Der Agent kam mit dem Schreiben nicht nach /// |
| 14:31:52.667  ⬣  OCP\Files\NotFoundException: ...   (Zeile rot getönt)    |
|                                            [ Zum Ende und folgen ]        |
+---------------------------------------------------------------------------+
| 1.204 Zeilen im Fenster    Fenster hält höchstens 5.000 Zeilen    Quelle  |
+---------------------------------------------------------------------------+
```

- **Folgen** ist an, solange man am Ende steht. Scrollt man nach oben, endet das Folgen von selbst,
  der Strom läuft weiter, die Anzeige sagt „Live, du liest weiter oben“ und ein schwebender Knopf
  „Zum Ende und folgen“ erscheint. Taste `Ende` tut dasselbe.
- **Anhalten** (Leertaste, wenn der Strom den Fokus hat) friert die Anzeige ein. Neue Zeilen werden
  im Speicher gesammelt, die Anzeige zählt sie („Angehalten, 37 neue Zeilen warten“). „Fortsetzen“
  hängt sie an. Der Punkt wird zum Quadrat in `--paused`.
- **Filter:** Textfeld filtert das Fenster sofort im Browser und hebt Treffer hervor. Mit Eingabe
  wird der Filter als `contains` an den Server gegeben und der Rückblick neu geladen. Mindeststufe
  setzt `max_priority`. Im Journal zusätzlich Units (bis 64) und Zeitraum.
- **Lücke bei „lagged“:** An der Stelle der verlorenen Zeilen steht eine schraffierte Zeile in
  `--warn-soft`: „214 Zeilen fehlen hier. Der Agent kam mit dem Schreiben nicht nach.“ Dazu der Link
  „Lücke aus dem Journal nachladen“, der per `JournalQuery` zwischen den Cursors der Nachbarzeilen
  nachlädt und die Lücke ersetzt. Die Lücke bleibt im Fenster stehen, sie wird nie stillschweigend
  übergangen. `role="note"`.
- **Trennung:** eigene Zeile „Verbindung getrennt um 14:31:02. Wird neu aufgebaut.“ Nach dem
  Wiederverbinden setzt der Strom mit `after_cursor` fort. Fehlt etwas, erscheint eine Lücke.
- **Fenster:** höchstens 5.000 Zeilen (entspricht `MAX_JOURNAL_ENTRIES`), älteste fallen heraus,
  virtualisiert. „Ältere laden“ am oberen Rand holt eine Seite per `JournalQuery`.
- **Zeile:** Zeit (Mono, gedämpft, Millisekunden am Telefon ausgeblendet), Stufenzeichen nur ab
  Warnung, Text. Fehlerzeilen bekommen `--crit-soft` als Fläche, Warnungen farbigen Text, `debug`
  ist gedämpft. Klick auf eine Zeile klappt Felder auf (Unit, PID, Kennung, Cursor) und bietet
  „Zeile kopieren“ und „Link zu dieser Zeile“.
- **Umbruch** ist an, ein Knopf schaltet auf einzeilig mit waagerechtem Scrollen. „Fenster als Datei
  laden“ speichert die sichtbaren Zeilen als Text.
- **Barrierefreiheit:** `role="log"`, aber `aria-live="off"`, sonst liest ein Screenreader jede
  Zeile vor. Nur die Zustandsanzeige ist `aria-live="polite"`. Der Strom ist fokussierbar, Pfeiltasten
  und Bild auf/ab scrollen.
- **Last:** Zeilen werden gesammelt und höchstens alle 100 ms in den DOM geschrieben.

### 12.3 Diff

Ein Muster für Caddy-Versionen, Quadlets, Drift-Revisionen und das Vorher/Nachher im Audit-Log.

- Kopf: was mit was verglichen wird in Worten („Version 41 gegen die aktive Version 42“), Zähler
  `+1 −4` in Mono, Umschalter „Untereinander“ und „Nebeneinander“, rechts die Aktion der Seite.
- Standard ist **untereinander**. Nebeneinander gibt es ab 1000 px Inhaltsbreite, am Telefon nie.
- Zeile: alte Nummer, neue Nummer, Zeichen `+` oder `−`, Text. Hinzugefügt auf `--diff-add-bg`,
  entfernt auf `--diff-del-bg`. Das Zeichen trägt die Bedeutung zusätzlich zur Farbe und hat ein
  `aria-label`. Änderungen innerhalb einer Zeile werden durch kräftigeres Gewicht markiert, nicht
  durch eine zweite Farbe.
- Unveränderte Abschnitte sind eingeklappt („12 unveränderte Zeilen“), drei Zeilen Umgebung.
  Sprungmarken sagen, in welchem Block man ist („Zeile 6: cloud.example.internal“).
- Tabulatorbreite 4. Kein Zeilenumbruch, eigener waagerechter Rollbalken.
- Sonderfälle aus `FileBody` und `content_state`: „Binärdatei, nur der Hash hat sich geändert“,
  „Datei ist größer als 1 MiB, Inhalt wird nicht gespeichert“, „Inhalt wird für diese Datei nicht
  gespeichert“, „Datei fehlt“. Dann zeigt die Fläche Hash, Größe, Rechte, Besitzer und
  SELinux-Kontext als Vorher/Nachher-Tabelle.
- Änderungen an Metadaten (Rechte, Besitzer, SELinux-Kontext) stehen immer als eigene kleine Tabelle
  über dem Textdiff.
- Im Audit-Log wird JSON vor dem Vergleich sortiert und eingerückt. Geheimnisse sind schon vom
  Server geschwärzt und werden als „(geschwärzt)“ gezeigt.

### 12.4 Bestätigungen

Drei Stufen. Die Stufe hängt an der Folge der Aktion, nicht an ihrem Namen.

| Stufe | Wann | Darstellung |
|---|---|---|
| 0, ohne Rückfrage | Umkehrbar und folgenlos: Alert bestätigen, Heartbeat pausieren, Filter, Theme | Sofort, Meldung mit „Rückgängig“ |
| 1, Rückfrage | Unterbricht Betrieb, ist aber umkehrbar: neu starten, neu laden, Caddyfile anwenden, Quadlet speichern, `daemon-reload`, Baseline bestätigen | Dialog, Hauptknopf in Akzentfarbe mit dem Verb der Aktion |
| 2, Rückfrage mit rotem Knopf | Lässt etwas aus oder verwirft etwas: stoppen, Rollback, Token widerrufen, Benutzer sperren, Datei löschen, Sitzung beenden | Dialog, Knopf `danger` mit dem Verb |
| 3, Namen tippen | Unwiederbringlich mit Verlauf: Heartbeat, TLS-Endpunkt, Drift-Wache, Quelle, Ziel oder Benutzer löschen | Wie Stufe 2, Knopf erst aktiv, wenn der Name getippt ist |

Für alle Dialoge:

- Titel ist die Frage mit dem Namen des Objekts („`nextcloud` stoppen?“). Darunter ein bis zwei
  Sätze, was passiert. Dann ein Kasten **„Betroffen“** mit dem, was OpsPulse weiß: Unit, abhängige
  Proxy-Routen, laufende Sitzungen, Größe des Verlaufs.
- Knöpfe heißen nach der Aktion („Stoppen“, „Zurücksetzen“), nie „OK“ oder „Ja“. Derselbe Begriff
  steht danach in der Meldung („Container gestoppt.“).
- **Der Fokus startet auf „Abbrechen“.** Eingabe löst nie eine Aktion der Stufe 2 oder 3 aus.
  Esc schließt. Danach kehrt der Fokus zum auslösenden Knopf zurück.
- Aktionen mit `…` im Namen öffnen einen Dialog, Aktionen ohne laufen sofort.
- Während die Aktion läuft, bleibt der Dialog offen, der Knopf zeigt „Wird gestoppt…“ und ist
  gesperrt. Scheitert sie, steht der Fehler im Dialog.
- Mobil ist der Dialog ein Blatt von unten, die Knöpfe sind gleich breit und liegen im Daumenbereich.

Die Dialoge im Einzelnen stehen bei den Screens (Abschnitt 13).

### 12.5 Nur lesend: „Steuerbefehle sind im Agent deaktiviert“

Die Demo läuft zuerst so. Es gibt drei verschiedene Gründe, warum etwas nicht geht. Sie sehen
verschieden aus und sagen verschiedenes:

| Grund | Reichweite | Text |
|---|---|---|
| Steuerung im Agent aus | ganze Instanz, alle Aktionen über den Agent | „Steuerbefehle sind im Agent deaktiviert.“ |
| Rolle reicht nicht | diese Person | „Dafür brauchst du die Rolle Operator.“ |
| Nicht auf der Allowlist | dieses Objekt | „Diese Unit steht nicht auf der Allowlist des Agents.“ |

Verhalten bei „Steuerung aus“:

1. **Statuszeile:** Das Segment „Steuerung: an“ wird zu „Steuerung: nur lesend“ mit Schloss auf
   `--warn-soft`. Es ist immer sichtbar, mobil als „nur lesend“ in der Kopfzeile. Ein Klick öffnet
   ein Popover mit der Erklärung und, für Admins, dem Weg zum Einschalten.
2. **Hinweis auf der Seite:** Seiten mit Steueraktionen zeigen oben einmal einen Hinweis, der sagt,
   was hier gesperrt ist und was weiter geht („Starten, Stoppen und Neustarten sind gesperrt. Logs
   und Zustände siehst du weiter live.“). Er lässt sich für die Sitzung ausblenden.
3. **Benannte Knöpfe bleiben sichtbar und gesperrt.** Im Seitenkopf und in der Befehlspalette
   behalten sie ihre Beschriftung, bekommen ein Schloss statt ihres Icons, eine gestrichelte Kante
   und gedämpften Text. Sie bleiben fokussierbar (`aria-disabled="true"`). Klick, Eingabe oder
   Hover zeigen die Erklärung. So lernt man, wo die Steuerung sitzt, und eine Demo zeigt den vollen
   Umfang.
4. **Schnellaktionen in Tabellenzeilen verschwinden.** Zwanzig gesperrte Symbole in einer Liste
   sind Lärm. Die Liste wird zur reinen Leseansicht, der Hinweis oben sagt es.
5. **Editoren öffnen nur lesend.** Monaco mit `readOnly`, Marke „nur lesend“ in der Leiste.
   „Prüfen“ bleibt möglich (`CaddyValidate` ändert nichts), „Anwenden…“ und „Speichern…“ sind
   gesperrt. Versionen vergleichen geht, zurücksetzen nicht.
6. **Was weiter geht:** alles, was nur der Server tut. Heartbeats, TLS-Endpunkte, Drift-Wachen
   anlegen und bearbeiten, File-Drop, Relay, Alerts bestätigen, Benutzer und Tokens.
7. **Audit:** Ein Versuch über die API erscheint im Audit-Log mit Ergebnis „abgelehnt“ und Schloss.

Betroffen sind genau diese Anfragen: `UnitAction`, `DaemonReload`, `CaddyApply`, `WriteQuadlet`,
`DeleteQuadlet`.

Bei „Rolle reicht nicht“ gilt dasselbe Muster für Knöpfe (sichtbar, gesperrt, erklärend), aber ohne
Segment in der Statuszeile und ohne Seitenhinweis. Die Rolle steht rechts in der Statuszeile.

| Rolle | Anzeigename | Darf |
|---|---|---|
| `viewer` | Betrachter | Alles sehen außer Benutzern, Tokens anderer und Einstellungen. Nichts ändern |
| `operator` | Operator | Dazu: steuern, Editoren, Wächter anlegen, File-Drop, Alerts bestätigen, eigene Tokens |
| `admin` | Admin | Dazu: Benutzer, alle Tokens, Einstellungen, Ziele und Quellen des Relays, Löschen |

### 12.6 Befehlspalette (Strg+K)

- Öffnet mit Strg+K (macOS Cmd+K), mit dem Suchfeld der Seitenleiste, mobil mit der Lupe und dem Suchfeld im Navigationsfach.
  Nicht, während ein Dialog offen ist.
- Ein Feld, darunter Gruppen: **Zuletzt** (ohne Eingabe), **Springen** (Seiten), **Container**,
  **Units**, **Heartbeats**, **Aktionen**. Treffer aus Objekten zeigen rechts ihren Zustand mit
  Zeichen.
- Vorsätze: `>` nur Aktionen, `@` nur Container und Units, `#` Heartbeats. Unscharfe Suche über
  Namen, Domains und Unit-Namen.
- Aktionen sind kontextbezogen: auf der Seite von `nextcloud` stehen „Neu starten…“, „Logs folgen“,
  „Quadlet öffnen“ oben. Gefährliche Aktionen öffnen ihren Bestätigungsdialog, die Palette führt
  nie etwas Gefährliches direkt aus.
- Gesperrte Aktionen bleiben sichtbar mit Schloss und dem Grund rechts („im Agent deaktiviert“,
  „Rolle Operator nötig“).
- Tastatur: Pfeile wählen, Eingabe öffnet, Esc schließt, Strg+Eingabe öffnet im neuen Tab. Die
  Fußzeile zeigt diese Tasten. Fokus kehrt beim Schließen zurück.
- Springen ohne Palette: `g` dann ein Buchstabe (`g c` Container, `g h` Heartbeats, `g p` Proxy,
  `g a` Audit-Log, `g ü` Übersicht). `?` zeigt alle Kürzel. Kürzel wirken nicht in Feldern und
  nicht hinter Dialogen.
- Leer: „Nichts gefunden für „…“. Suche nach einem Container, einer Unit oder einer Seite.“
- Umsetzung: `cmdk`, `role="combobox"` mit `aria-activedescendant`, Liste `role="listbox"`.
  Mobil dockt die Palette oben an, die Tastatur verdeckt die Liste nicht.

### 12.7 Editor (Monaco)

- Lokal gebündelt (`monaco-editor` plus Worker über Vite `?worker`), der Lader von
  `@monaco-editor/react` wird auf die lokale Instanz gestellt, nichts kommt von einem CDN. Der
  Editor ist ein eigener Chunk und lädt erst beim Öffnen eines Editors. Bis dahin steht `CodeView`
  mit demselben Text.
- Nur die nötigen Sprachen: `ini` für Quadlets, ein eigener kleiner Monarch-Tokenizer für
  Caddyfile, `json` für Payloads.
- Zwei Themes aus den Tokens: `opspulse-dark`, `opspulse-light` (`--code-bg`, `--syn-*`). Schrift
  Atkinson Hyperlegible Mono 13 px, Ligaturen aus, Minimap aus, Tabulator bleibt Tabulator.
- **Aufbau:** Leiste (Pfad, Marke für den Zustand, Aktionen), Editor, darunter die Prüfausgabe.
  Zustandsmarken: „unverändert“, „Entwurf, 5 Zeilen neu“, „nur lesend“, „auf dem Host geändert“.
- **Ablauf Caddyfile:** bearbeiten, „Prüfen“ (`CaddyValidate`), Ergebnis unter dem Editor mit
  Markern an den Zeilen, dann „Anwenden…“. „Anwenden…“ ist gesperrt, solange die letzte Prüfung
  nicht zum aktuellen Text gehört oder fehlschlug. Der Dialog zeigt den Diff gegen die aktive
  Version.
- **Ablauf Quadlet:** „Speichern…“ zeigt den Diff, die Ausgabe des Generators
  (`generator_output`) und die Wahl „systemd danach neu laden“ (Standard an). Speichern startet den
  Container nicht neu, das sagt der Dialog und bietet danach „Jetzt neu starten…“ an.
- **Entwürfe** liegen im Browser (`localStorage` je Datei), bis sie angewendet oder verworfen
  werden. Verlässt man die Seite mit Entwurf, fragt OpsPulse nicht nach, der Entwurf bleibt liegen
  und ist im Verlauf als oberster Eintrag sichtbar.
- **Tastatur:** Strg+S prüft (Caddy) oder öffnet den Speichern-Dialog (Quadlet). Esc verlässt den
  Editor in Richtung Leiste, damit Tab nicht gefangen ist. Der Hinweis dazu steht in der Leiste.
- **Telefon:** kein Monaco. `CodeView` nur lesend, Diff und Rollback gehen. Ein Hinweis sagt es.

### 12.8 Diagramme (ECharts)

- Thema aus den Tokens: Achsen und Raster `--border`, Beschriftung `--text-subtle` in Mono 12 px,
  Linie `--text-muted`, Fläche darunter `--bg-active`. Farbe erst bei mehreren Serien, dann in
  fester Reihenfolge: `--accent`, `--paused`, `--warn`, `--ok`. Serien haben zusätzlich
  verschiedene Stricharten, die Legende zeigt Strich und Namen.
- Schwellen als gestrichelte `markLine` mit Beschriftung, überschrittene Bereiche als getönte
  `markArea`.
- Tooltip folgt dem Zeiger, zeigt alle Serien zum Zeitpunkt in Mono. Zeitachse in Ortszeit des
  Browsers, Umschalter 1 Std., 6 Std., 24 Std., 7 Tage. Ziehen zoomt.
- Jedes Diagramm hat eine Textalternative: ein Satz mit Minimum, Maximum und aktuellem Wert, und
  „Als Tabelle zeigen“.
- Live: neue Punkte werden angehängt (`appendData`), keine Animation der Linie.

### 12.9 Zeit und Zahlen

- Standard ist die Zeitzone des Browsers. Die Statuszeile zeigt die Zeit des Servers mit Zone. In
  den Einstellungen wählbar: Browser, Server, UTC.
- Listen zeigen relative Zeit („vor 4 Min.“, „seit 11 Std.“, „in 3 Std. 28 Min.“) mit dem vollen
  Zeitstempel im Tooltip. Logs, Audit-Log und Verlauf zeigen absolute Zeit.
- „Heute“ und „gestern“ statt Datum, sonst `28.11.` oder `28.11.2026`.
- Dauer: „11 Min. 48 Sek.“ in Sätzen, `11:48` in Tabellenspalten.
- Alle Formatierung aus einem Modul (`format.ts`), nie in Komponenten.

### 12.10 Tastatur

- Alles ist mit der Tastatur erreichbar. Tab-Reihenfolge folgt dem Lesefluss.
- Tabellen: Pfeil auf/ab wählt Zeilen, Eingabe öffnet, Leertaste wählt aus, wo es Mehrfachauswahl
  gibt. Die gewählte Zeile hat `aria-selected` und `--bg-active`.
- Tabs: Pfeil links/rechts, `Pos1`, `Ende`.
- Esc schließt nur das Oberste (Tooltip vor Popover vor Dialog vor Seitenfach).
- F6 wechselt die Region. Strg+K öffnet die Palette. `/` setzt den Fokus in die Suche der Seite.
- Auf Objektseiten: `r` „Neu starten…“, `l` Logs, `e` Editor. Sie öffnen bei gefährlichen Aktionen
  immer den Dialog.

### 12.11 Sprache

- Deutsch, Du-Form, überall. Alle Texte über den i18n-Katalog, Englisch als zweite Sprache später
  möglich.
- Glossar (ein Begriff je Sache): Computer (nie „Rechner“), Host (die verwaltete Maschine),
  Container, Quadlet, Unit, Proxy (das Modul), Caddyfile, Route, Heartbeat, Meldung (ein Ping),
  Takt, Karenz, Alert, bestätigen (einen Alert zur Kenntnis nehmen), Baseline, Abweichung (Drift),
  Zustellung, Quelle, Ziel, Betrachter/Operator/Admin, anwenden (Konfiguration aktiv machen),
  zurücksetzen (Rollback), Verlauf, Zustand (nicht „Status“ in Spaltenköpfen).
- Technische Eigennamen bleiben, wie sie sind: `healthy`, `unhealthy`, `enforcing`, Exit-Code,
  `daemon-reload`.
- Auslassungspunkte direkt am Wort bei Aktionen, die einen Dialog öffnen („Anwenden…“), und bei
  laufenden Vorgängen („Wird gestoppt…“). Platzhalter in Feldern beschreiben den Inhalt ohne Punkte
  („Name, Image oder Port“).
- Keine Emojis, keine Ausrufezeichen, kein „Bitte“ und kein „Leider“.

---

## 13. Screens

Für jeden Screen: Zweck, Aufbau von oben nach unten, was Vorrang hat, Interaktionen, Bestätigungen.
Entwürfe liegen dort vor, wo „Mockup“ steht.

### 13.1 Anmeldung (`/login`). Mockup: `login.html`

- **Aufbau:** zwei Hälften. Links linksbündig: Wortmarke, „Anmelden an ops01“, Formular
  (Benutzername, Passwort, „Anmelden“), Trenner „oder“, „Mit Firmenkonto anmelden (OIDC)“, wenn
  OIDC eingerichtet ist. Rechts auf `--code-bg` ein Text in Mono wie `/etc/issue`: Name der
  Instanz, Version, Hinweis auf das Audit-Log, Dauer der Sitzung. Der Text ist in den Einstellungen
  änderbar (Anmeldehinweis). Vor der Anmeldung stehen dort weder Kernel noch Distribution.
  Der Text steht in einer Karte mit Kopfzeile (Live-Punkt, Hostname) auf einem feinen Raster, das zum
  Rand ausläuft; darüber die Pulslinie des Logos über die volle Breite, auf der ein kurzer Abschnitt in
  `--accent` wandert (bei reduzierter Bewegung steht sie still).
- **Formular:** Felder 44 px mit Symbol, Passwort mit Knopf zum Zeigen, Hinweis bei aktiver
  Feststelltaste, „Anmelden“ über die volle Breite, gesperrt bis beide Felder gefüllt sind.
- **Mobil:** Formular oben, der Text darunter.
- **Zustände:** falsches Passwort („Benutzername oder Passwort stimmt nicht. Noch 2 Versuche, danach
  ist das Konto 15 Min. gesperrt.“), gesperrt („Konto gesperrt bis 14:47.“), deaktiviert,
  Passwort muss geändert werden (zweiter Schritt mit neuem Passwort), Sitzung abgelaufen („Deine
  Sitzung ist abgelaufen. Melde dich wieder an, du landest dort, wo du warst.“), Server nicht
  erreichbar.
- **Fehleranzeige:** getönter Hinweis über dem Formular, `role="alert"`, Fokus springt ins
  Passwortfeld. Die Meldung verrät nicht, ob es den Benutzer gibt.
- Kein „Angemeldet bleiben“, die Dauer legt die Instanz fest.

### 13.2 Übersicht (`/`). Mockup: `index.html`

- **Zweck:** in fünf Sekunden wissen, ob etwas brennt, und mit einem Klick dort sein.
- **Aufbau:**
  1. Lagesatz als `h1`. Varianten: „Alles ruhig“, „Ein offener Alert, sonst läuft alles“,
     „Drei offene Alerts, sonst läuft alles“, „Der Agent antwortet nicht“. Darunter Host,
     Distribution, Laufzeit, Stand.
  2. Links (8 Spalten): **Offene Alerts**, kritische zuerst. Je Alert: Zeichen, Titel als Satz,
     zweite Zeile mit Zahlen und Zeit, rechts „Logs ansehen“ oder „Verlauf ansehen“ (springt zur
     Ursache) und „Bestätigen“. Ohne Alerts schrumpft die Tafel auf eine Zeile „Keine offenen
     Alerts.“
  3. Darunter **Lagebild**: eine Zeile je Modul mit Zustandszeichen, Name, Satz, Pulsband der
     letzten 24 Stunden. Die ganze Zeile ist ein Link. Module, die der Host nicht hat, erscheinen
     nicht.
  4. Rechts (4 Spalten): **Auslastung** (CPU und RAM mit Verlaufslinie der letzten Stunde, Load,
     Swap, je Mount ein Balken, auffällige Mounts mit Zeichen), **Host** (System, Kernel, gestartet,
     Neustart nötig, Agent, erkannte Fähigkeiten), **Zuletzt geändert** (die letzten drei Einträge
     des Audit-Logs als Sätze).
- **Vorrang:** Alerts vor Lagebild vor Auslastung. Mobil in dieser Reihenfolge untereinander.
- **Live:** Auslastung jede Sekunde, der Rest bei Ereignis. Geänderte Zeilen blitzen einmal auf.
- **Bestätigen** eines Alerts läuft ohne Rückfrage, mit „Rückgängig“ in der Meldung.

### 13.3 Alerts (`/alerts`)

- Tabs: **Offen**, **Bestätigt**, **Erledigt**, **Regeln**.
- Tabelle: Stufe, Titel, Quelle (Modul und Objekt als Link), seit, zuletzt ausgelöst, bestätigt von,
  Benachrichtigung (Zustand der Zustellung als Link ins Relay). Filter-Chips nach Stufe und Quelle
  (`heartbeat`, `tls`, `drift`, `container`, `unit`, `updates`, `reboot`, `agent`, `disk`).
- Detail im Seitenfach: Nachricht, Etiketten, Zeitleiste (ausgelöst, benachrichtigt, bestätigt,
  erledigt), Link zur Ursache.
- **Regeln:** Tabelle (Name, Quelle, ab Stufe, Ziel, bei Erledigung melden, Wiederholung, aktiv).
  Bearbeiten im Seitenfach, ein Formular mit „Speichern“. „Testmeldung senden“ je Regel.
- Löschen einer Regel: Stufe 2.
- Alerts erscheinen nie als Toast. Sie stehen in der Statuszeile, an der Navigation und auf der
  Übersicht.

### 13.4 Container, Liste (`/containers`). Mockup: `containers.html`

- **Werkzeugzeile:** Chips „Alle“, „Laufen“, „Zombies“, „Beendet“ mit Zählern, Suche über Name,
  Image, Port.
- **Tabelle:** Zustand, Name (darunter Health oder Grund), Image mit Tag (darunter Digest, 12
  Zeichen), Ports, CPU (Zahl und Balken), RAM, Neustarts, läuft seit, 24 Stunden (Pulsband),
  Schnellaktionen. Sortiert nach Schwere, dann nach Namen. Zombies stehen oben.
- **Zombie:** Zustand „Zombie“ mit Störungszeichen, unter dem Namen der Grund („Neustart-Schleife,
  unhealthy“), die Zahl der Neustarts mit Zeichen. Unter der Tabelle steht die Regel in einem Satz.
  Schwellen sind Einstellungen.
- **Weichen der Spalten:** Ports, dann Image und Pulsband, dann CPU und „läuft seit“. Am Telefon
  bleiben Zustand, Name mit Grund, Neustarts.
- **Schnellaktionen:** Neu starten und Stoppen (oder Starten) als Symbolknöpfe. Am Telefon und bei
  „nur lesend“ nicht da.
- Klick auf die Zeile öffnet das Detail.
- **Dialoge:** „Container neu starten?“ (Stufe 1), „Container stoppen?“ (Stufe 2), jeweils mit Unit
  und betroffenen Proxy-Routen.

### 13.5 Container, Detail (`/containers/:name`). Mockup: `container.html`

- **Kopf:** Name in Mono, Zustand daneben, Unterzeile (läuft seit, Neustarts, Quadlet). Aktionen:
  „Neu starten…“, „Stoppen…“ oder „Starten“.
- **Tabs:** **Logs** (Standard), **Quadlet**, **Verlauf**.
- **Links (8 Spalten):** der gewählte Tab.
  - Logs: Live-Strom nach 12.2.
  - Quadlet: Editor nach 12.7 mit der Datei des Containers.
  - Verlauf: Ereignisse aus `container_observations` und dem Audit-Log (gestartet, gestoppt,
    unhealthy, Quadlet geändert) mit Zeit und Auslöser.
- **Rechts (4 Spalten):** Auslastung (CPU, RAM mit Verlaufslinie, Klick öffnet das große Diagramm),
  Eckdaten (Image, voller Digest zum Kopieren, Ports, Route als Link in den Proxy, Health, Unit,
  gestartet, Container-ID).
- **Bei einem Zombie:** über den Tabs ein roter Hinweis mit dem Grund und den letzten drei
  Exit-Codes. Die Logs öffnen gefiltert auf „ab Warnung“.
- **Mobil:** Kopf, Aktionen, Tabs, Logs in voller Breite. Eckdaten sind ein vierter Tab.

### 13.6 Quadlets (`/quadlets`)

- Umschalter für den Geltungsbereich: System, Benutzer (mit Auswahl des Benutzers).
- Tabelle: Datei, Art (`.container`, `.network`, `.volume`, `.pod`, `.kube`, `.image`), erzeugte
  Unit mit Zustand, geändert, Größe.
- „Quadlet anlegen…“: Dialog mit Name, Art und Vorlage, öffnet dann den Editor.
- Editor-Seite: Leiste (Pfad, Zustand, „Speichern…“, „Löschen…“), Monaco, darunter die Ausgabe des
  Generators. Rechts: erzeugte Unit mit Zustand und „Zur Unit“, letzte Änderungen aus dem Audit-Log.
- **Löschen:** Stufe 2. Der Dialog nennt die Unit, die dadurch verschwindet, und bietet „systemd
  danach neu laden“.
- **Konflikt** (`expected_sha256` passt nicht): Dialog aus Abschnitt 11.

### 13.7 Proxy (`/proxy/...`). Mockup: `caddy.html`

Kopf: Zustand von Caddy (Version, Dienst, Admin-API), aktive Version mit Zeit. Drei Tabs.

**Caddyfile und Verlauf**

- Links der Editor (12.7) mit Prüfausgabe, rechts der **Verlauf** als Liste.
- Verlaufseintrag: Zeichen (angewendet, abgelehnt, von außen), „Version 42, heute 11:02“, Marke
  („aktiv“, „abgelehnt“, „von außen“, „nicht angewendet“), darunter wer, über welchen Weg (Editor,
  Routen, Rollback, Import) und der Kommentar. Abgelehnte Versionen zeigen die Meldung der Prüfung.
- Oben im Verlauf steht „Dein Entwurf“, solange es einen gibt.
- **Klick auf eine Version** tauscht links den Editor gegen den Diff „Version 41 gegen die aktive
  Version 42“ mit dem Knopf „Auf Version 41 zurücksetzen…“. Klick auf „Dein Entwurf“ bringt den
  Editor zurück. Mit Umschalt+Klick wählt man zwei Versionen zum Vergleich.
- **Von außen geändert** (`host_sha256` weicht ab): Hinweis über dem Editor „Die Caddyfile wurde auf
  dem Host geändert, nicht über OpsPulse.“ mit „Als Version übernehmen“ und „Unterschied ansehen“.
- **Dialog „Entwurf anwenden?“** (Stufe 1): Satz zum Ablauf („Scheitert das Laden, stellt der Agent
  Version 42 wieder her.“), Kasten mit Änderung, Prüfung und neuer Versionsnummer, Feld „Kommentar
  für den Verlauf“. Knopf „Anwenden“.
- **Dialog „Auf Version 41 zurücksetzen?“** (Stufe 2): was verloren geht (aus dem Diff abgeleitet),
  was mit dem Entwurf passiert. Knopf „Zurücksetzen“. Ein Klick im Verlauf plus diese Bestätigung
  ist der „1-Klick-Rollback“. Ganz ohne Rückfrage wäre er für eine Proxy-Konfiguration zu scharf.
- Mobil: Datei nur lesend, Verlauf darunter, Diff und Zurücksetzen gehen.

**Routen**

- Tabelle: Domain, Ziel, Container, TLS, Zustand (aktiv, aus, im Entwurf, Ziel antwortet nicht).
- Rechts das Formular **Route anlegen**: Domain, Ziel mit Vorschlägen aus laufenden Containern und
  ihren veröffentlichten Ports (als Chips „paperless :8010“, nur solche ohne Route), Pfad
  (optional), TLS (automatisch, interne CA, aus), „Antworten komprimieren“, „WebSocket
  durchreichen“, Notiz. Knopf „In den Entwurf übernehmen“.
- Eine Route wird nie sofort aktiv. Sie landet im Entwurf der Caddyfile, der Hinweis sagt es. So
  gibt es nur einen Weg, auf dem Konfiguration scharf wird.
- Routen, die OpsPulse nicht aus dem Formular kennt (von Hand in der Caddyfile), erscheinen als
  „nur in der Caddyfile“ und sind hier nicht bearbeitbar.
- Löschen oder Ausschalten einer Route: Stufe 1, wirkt ebenfalls über den Entwurf.

**Zertifikate**

- Tabelle: Zustand, Domain (alle Subjects), Aussteller mit Art (ACME, intern, andere), gültig ab,
  läuft ab, Rest in Tagen. Sortiert nach Rest. Stufen wie im TLS-Radar (30, 14, 3 Tage).
- Detail im Seitenfach: Seriennummer, Speicherpfad, Link „Im TLS-Radar beobachten“.

### 13.8 Systemd (`/units`, `/units/:scope/:unit`)

- **Liste:** angeheftete Units. Zustand (`ActiveState` mit `sub_state` als zweite Zeile), Name,
  Anzeigename, aktiv seit, „Alert bei Ausfall“ als Schalter, Schnellaktionen (Starten, Stoppen, Neu
  starten, Neu laden). Reihenfolge per Ziehen oder Alt+Pfeil.
- „Unit anheften…“ öffnet eine Suche über alle Units des Hosts (`ListUnits`) mit Filter nach Art
  und Zustand. Units außerhalb der Allowlist lassen sich anheften und ansehen, die Steuerung ist
  dort mit „nicht freigegeben“ gesperrt.
- **Detail:** Kopf mit Zustand und Aktionen. Links das Journal der Unit als Live-Strom (12.2),
  rechts Eckdaten (Beschreibung, geladen aus, aktiviert, Haupt-PID, Speicher, Tasks, letzter
  Exit-Code).
- Zusätzlich **Journal** als eigener Tab der Liste: Strom über mehrere Units, Filter nach Units,
  Stufe, Zeitraum, Text.
- **Dialoge:** Neu starten und Neu laden Stufe 1, Stoppen Stufe 2. Für Units, an denen der Zugang
  hängt (`sshd`, `opspulse-agent`, `opspulse`, `caddy`, `firewalld`), steht ein zusätzlicher Satz im
  Dialog („Wenn du `sshd` stoppst, kommst du nur noch über die Konsole auf den Host.“) und die
  Aktion wird Stufe 3.
- `daemon-reload` ist eine Aktion im Seitenkopf, Stufe 1.

### 13.9 Telemetrie (`/host`)

- Zeitraum-Umschalter (1 Std., 6 Std., 24 Std., 7 Tage) für die ganze Seite.
- **CPU:** Diagramm Auslastung, darunter Load 1/5/15. Aufklappbar: je Kern ein schmaler Balken.
- **Arbeitsspeicher:** Diagramm belegt und verfügbar, Swap als zweite Linie. Zahlen in GiB.
- **Platten:** Tabelle je Mount (Mount, Gerät, Dateisystem, belegt, frei, Balken, „nur lesend“ als
  Marke). Klick zeigt den Verlauf. Schwellen 80 % und 92 %.
- **Netz:** je Schnittstelle Empfangen und Gesendet als Rate.
- Reihenfolge am Telefon: Platten zuerst, weil eine volle Platte der häufigste nächtliche Grund ist.

### 13.10 Ports (`/host/ports`)

- Tabelle: Protokoll, Adresse, Port, Prozess, PID, Benutzer, Unit (als Link). Suche, Chips „TCP“,
  „UDP“, „Nur von außen erreichbar“.
- Adressen `0.0.0.0` und `::` tragen die Marke „alle Schnittstellen“ mit Warnzeichen, wenn der Port
  in keiner Firewall-Zone freigegeben ist oder umgekehrt. Dieser Abgleich mit dem Firewall-Bericht
  ist der Mehrwert gegenüber `ss -tulpn`.
- Nur lesend, keine Aktionen.

### 13.11 Updates (`/host/updates`)

- **Kopf:** „23 Pakete offen, davon 4 Sicherheit“, geprüft wann, Paketmanager. Knopf „Jetzt prüfen“
  mit der Wahl „Paketlisten vorher aktualisieren“ (dauert, braucht Netz).
- **Neustart-Radar:** eigener Hinweis, wenn `reboot.required`: die Gründe als Sätze („Kernel
  5.14.0-503.16.1 ist installiert, es läuft 503.14.1.“, „Diese Pakete brauchen einen Neustart:
  glibc, systemd.“).
- **Tabelle:** Paket, installiert, verfügbar, Quelle, Sicherheit (Marke mit Schwere), Advisory.
  Chips „Alle“, „Sicherheit“. Sicherheitsupdates oben.
- OpsPulse installiert nichts und startet den Host nicht neu. Die Seite sagt das in einem Satz und
  zeigt den Befehl zum Kopieren (`dnf upgrade --security`).

### 13.12 Sicherheit (`/security/...`)

Vier Tabs.

- **Firewall:** Kopf mit dem aktiven Backend. Je nach Backend:
  - firewalld: Zonen als Abschnitte, die aktive und die Standardzone markiert. Je Zone Ziel,
    Schnittstellen, Quellen, Dienste, Ports, Weiterleitungen, Rich Rules (Mono), Masquerade.
  - ufw: Standards (eingehend, ausgehend, geroutet) und Regeln als Tabelle (Nr., nach, Aktion,
    von, IPv6, Kommentar).
  - nftables: Ketten nach Tabelle gruppiert (Familie, Hook, Priorität, Policy), Regeln in Mono.
  - Sind mehrere installiert, ein Umschalter. Ist keines aktiv: roter Hinweis „Auf diesem Host ist
    keine Firewall aktiv.“
- **SELinux:** Modus groß (enforcing in Ordnung, permissive auffällig, disabled gestört),
  Modus aus der Konfiguration, wenn er abweicht („Nach dem nächsten Neustart: permissive.“),
  Policy, `container-selinux` vorhanden, Verweigerungen der letzten 24 Stunden als Zahl mit Link
  ins Journal. Auf Debian ohne SELinux: „Auf diesem Host gibt es kein SELinux.“
- **Sitzungen:** Tabelle (Benutzer, TTY, von, Dienst, Art, seit). Entfernte Sitzungen oben. Nur
  lesend.
- **Abgewiesene Logins:** Zeitraum, Diagramm Versuche je Stunde, darunter Tabelle (Zeit, Art,
  Benutzer, Quell-IP, Dienst), aufklappbar zur Rohzeile. Darüber zwei Ranglisten: häufigste
  Quell-IPs, häufigste Benutzernamen. Die Quelle des Logs steht in der Fußzeile.

### 13.13 Heartbeats (`/heartbeats`). Mockup: `heartbeats.html`

- **Werkzeugzeile:** Chips nach Zustand mit Zählern, Legende des Pulsbands, „Heartbeat anlegen…“.
- **Tabelle:** Zustand, Name (darunter Takt und Karenz), letzte Meldung, fällig (relativ, bei
  Überfälligkeit „seit 11 Std.“ mit Zeichen), letzte 30 Läufe. Sortiert nach Schwere.
- **Detail** (rechts oder eigene Seite):
  - Bei Störung oben ein Hinweis, der die Lage erzählt („Seit 11 Stunden überfällig. Erwartet um
    03:30, die Karenz endete um 04:00. Der Job hat um 03:00 den Start gemeldet, aber kein Ende.“).
  - Ping-Adresse mit Kopierknopf, darunter die Varianten `/start`, `/fail`, `/<Exit-Code>`.
    Aufklappbar: fertige Zeilen für `curl` in einem Cronjob und für einen systemd-Timer.
  - Eckdaten: Takt, Karenz, Höchstdauer, Schlagworte, letzter Erfolg, Alert und dessen Zustellung.
  - Meldungen: Tabelle (Zeit, Art mit Zeichen, Dauer). Klick klappt Quell-IP, User-Agent und
    mitgeschickten Text auf. Ein Balkendiagramm der Dauer der letzten 30 Läufe zeigt, ob ein Backup
    langsamer wird.
  - Aktionen: „Pausieren“ beziehungsweise „Fortsetzen“ (Stufe 0), „Bearbeiten…“, „Löschen…“.
- **Anlegen und Bearbeiten:** Seitenfach mit Name, Beschreibung, Takt (Zahl und Einheit, dazu
  Schnellwahl stündlich, täglich, wöchentlich), Karenz, Höchstdauer (optional), Schlagworte. Unter
  den Feldern ein Satz, der die Regel ausschreibt („Meldet sich der Job bis 30 Min. nach dem
  erwarteten Zeitpunkt nicht, gilt er als ausgeblieben.“). Ein „Speichern“.
- **Löschen:** Stufe 3, weil die Ping-Adresse ungültig wird und Cronjobs dann ins Leere melden.
- „Ping-Adresse neu erzeugen…“: Stufe 2.

### 13.14 TLS-Radar (`/tls`)

- **Tabelle:** Zustand, Name, `host:port`, Protokoll, läuft ab, Rest in Tagen mit einem Balken, der
  die drei Schwellen als Marken trägt, zuletzt geprüft, Prüfverlauf als Pulsband. Sortiert nach
  Rest.
- **Stufen:** über 30 Tage in Ordnung. Unter 30 und unter 14 auffällig, die Zeile nennt die
  erreichte Schwelle („Schwelle 14 Tage erreicht“). Unter 3, abgelaufen, ungültig, nicht erreichbar:
  gestört. Die Schwellen je Endpunkt stehen in `warn_days`.
- **Detail:** Zertifikat (Subject, SANs, Aussteller, Seriennummer, Fingerabdruck, gültig von bis,
  TLS-Version), Prüfungen (Kette gültig, Name passt, Latenz), Verlauf der Prüfungen. Wechselt der
  Fingerabdruck, steht im Verlauf „Zertifikat erneuert“.
- **Anlegen:** Name, Host, Port, SNI (optional), Protokoll (TLS, SMTP, IMAP, POP3, LDAP mit
  STARTTLS), Kette prüfen, eigene CA (PEM), Schwellen, Prüfabstand. „Jetzt prüfen“ im Formular
  zeigt das Ergebnis vor dem Speichern.
- Löschen: Stufe 3.

### 13.15 Config-Drift (`/drift`)

- **Tabelle:** Zustand, Pfad (Mono), Bezeichnung, zuletzt geändert, zuletzt geprüft, Baseline von
  wem und wann.
- **Detail:**
  - Bei Abweichung oben: „Diese Datei weicht seit heute 12:58 von der Baseline ab.“ mit zwei
    Knöpfen: „Baseline bestätigen…“ und „Diff ansehen“.
  - Diff Baseline gegen aktuellen Stand (12.3), Metadaten als Vorher/Nachher.
  - Revisionen als Liste wie der Caddy-Verlauf, Klick zeigt den Diff zur Vorgängerin.
- **Dialog „Baseline bestätigen?“** (Stufe 1): „Der aktuelle Stand wird die neue Baseline. Der
  offene Alert wird erledigt.“ Der Dialog zeigt den Diff noch einmal eingeklappt und verlangt ihn
  nicht blind.
- OpsPulse schreibt diese Dateien nie zurück. Es gibt hier kein Wiederherstellen.
- **Anlegen:** Pfad, Bezeichnung, Prüfabstand, „Inhalt speichern“ (aus für Dateien mit
  Geheimnissen, dann nur Hash und Metadaten). Liegt der Pfad außerhalb der Allowlist des Agents,
  sagt es das Formular sofort.

### 13.16 File-Drop (`/files`)

- **Oben die Ablagefläche:** gestrichelte Fläche „Datei hierher ziehen oder auswählen“, darunter
  Ablauf (1 Std., 1 Tag, 7 Tage, eigenes Datum), „Höchstens … Abrufe“ (optional), „Mit Passwort
  schützen“ (optional, mit „Erzeugen“). Fortschritt als Balken mit Prozent und Rate, abbrechbar.
- Nach dem Hochladen steht der **Kurzlink** groß in einer Kopierzeile, das Passwort getrennt in
  einer zweiten. Hinweis: „Das Passwort siehst du nur jetzt.“
- **Tabelle:** Datei, Größe, hochgeladen von, läuft ab (relativ), Abrufe („2 von 5“), Passwort
  (Schloss), Link kopieren. Abgelaufene und gelöschte unter einem eigenen Chip, mit Grund
  (abgelaufen, von Hand, Abrufe erreicht).
- **Löschen:** Stufe 2 („Der Link funktioniert danach nicht mehr.“).
- **Download-Seite** für Empfänger (`/d/:slug`): ohne App-Rahmen, schlicht. Dateiname, Größe,
  SHA-256, Ablauf, gegebenenfalls Passwortfeld, „Herunterladen“. Fehler: „Dieser Link ist
  abgelaufen.“, „Höchstzahl der Abrufe erreicht.“ Sie verrät nichts über die Instanz.
- Mobil: Hochladen über die Dateiauswahl, die Ablagefläche wird ein Knopf.

### 13.17 Webhook-Relay (`/relay/...`)

Drei Tabs.

- **Zustellungen** (Standard): Tabelle der Warteschlange. Zustand, Ereignis (Art, Quelle),
  Ziel, Versuche („3 von 12“), nächster Versuch (relativ), letzter HTTP-Status, letzter Fehler.
  Chips: „Offen“, „Wiederholung geplant“, „Aufgegeben“, „Zugestellt“. Detail im Seitenfach:
  Payload (JSON, `CodeView`), alle Versuche (Zeit, Dauer, Status, Fehler, Ausschnitt der Antwort).
  Aktionen: „Jetzt erneut versuchen“ (Stufe 0), „Aufgeben…“ (Stufe 2).
- **Quellen:** Tabelle (Name, Kürzel, Adresse zum Kopieren, Token-Anfang, zuletzt empfangen,
  aktiv). Anlegen zeigt das Token einmal. Darunter je Quelle die Weiterleitungen (Muster der
  Ereignisart, Ziel, aktiv).
- **Ziele:** Tabelle (Name, Art: Teams, Mattermost, Matrix, SMTP, Webhook; aktiv, letzte
  Zustellung). Formular je Art mit den passenden Feldern. Geheimnisse werden nie zurückgezeigt, das
  Feld sagt „gesetzt, zum Ändern neu eingeben“. Dieses Formular hat ein gemeinsames „Speichern“,
  weil der Server die Felder zusammen prüft (Ausnahme laut `principles.md`, siehe offene Fragen).
  „Testnachricht senden“ zeigt das Ergebnis im Formular.
- Löschen von Quelle oder Ziel: Stufe 3, der Dialog nennt die Zahl der Weiterleitungen, Regeln und
  offenen Zustellungen, die mit verschwinden.

### 13.18 Audit-Log (`/audit`). Mockup: `audit.html`

- **Oben die Kettenprüfung** als Hinweis: „Hash-Kette lückenlos. 4.812 Einträge geprüft, zuletzt um
  14:30:02.“ mit „Jetzt prüfen“. Während der Prüfung ein Fortschrittsbalken mit Zähler. Bei einem
  Bruch wird der Hinweis rot: „Die Kette bricht bei Eintrag 3.118 vom 12.10.2026. Einträge davor
  sind unverändert, alles danach ist nicht mehr belegbar.“ mit „Zum Eintrag“. Der Bruch löst einen
  kritischen Alert aus.
- **Filter:** Suche (Aktion, Ziel, Person), Zeitraum, Akteure (Personen, API-Tokens, System),
  Ergebnis.
- **Tabelle:** Zeit (absolut), wer (mit Icon für die Art), Aktion (Mono, wie in der API), Ziel,
  Ergebnis. Neue Einträge erscheinen live oben, wenn man am Anfang steht, sonst ein Knopf „3 neue
  Einträge“.
- **Detail:** ein Satz, der den Eintrag in Worten sagt, Eckdaten (Zeit mit Millisekunden, wer mit
  Rolle und Art der Anmeldung, Quell-IP, Aktion, Ergebnis), Vorher/Nachher als Diff (12.3), Hash und
  Hash des Vorgängers in Mono, „passt zur Kette“ oder „passt nicht“.
- Es gibt keine Aktion zum Ändern oder Löschen, auch nicht für Admins, und keinen ausgegrauten Knopf
  dafür. Die Unterzeile sagt es einmal.
- **Exportieren…**: Zeitraum und Format (JSON Lines, CSV), mit den Hashes.

### 13.19 Benutzer (`/users`, nur Admin)

- Tabelle: Benutzername, Anzeigename, Rolle, Anmeldung (Passwort, OIDC), zuletzt angemeldet,
  Zustand (aktiv, gesperrt bis, deaktiviert, muss Passwort ändern).
- Anlegen und Bearbeiten im Seitenfach. Die Rolle wird mit drei Auswahlfeldern gewählt, jedes mit
  einem Satz, was sie darf. Einmalpasswort wird einmal gezeigt.
- Detail: aktive Sitzungen (Gerät, IP, seit, zuletzt gesehen) mit „Sitzung beenden…“.
- Dialoge: Rolle ändern Stufe 1, deaktivieren und Sitzung beenden Stufe 2, löschen Stufe 3.
  Der letzte Admin lässt sich nicht herabstufen oder löschen, der Knopf ist gesperrt und sagt warum.
- Eigenes Profil (über die Statuszeile): Anzeigename, Passwort ändern, eigene Sitzungen,
  Darstellung.

### 13.20 API-Tokens (`/tokens`)

- Tabelle: Name, Anfang des Tokens (Mono), Rechte, angelegt, läuft ab, zuletzt benutzt (Zeit und
  IP), Zustand.
- „Token anlegen…“: Name, Rechte (Auswahl nach Modul, lesen oder schreiben), Ablauf. Danach wird
  das Token **einmal** in einer Kopierzeile gezeigt: „Kopiere das Token jetzt. Es wird nicht noch
  einmal angezeigt.“ Der Dialog schließt erst nach „Ich habe es kopiert“.
- Widerrufen: Stufe 2. Widerrufene bleiben in der Liste, gedämpft.

### 13.21 Einstellungen (`/settings`, nur Admin)

Abschnitte als Seitenregister links: Instanz (Name, Anmeldehinweis, Zeitzone), Anmeldung
(Sitzungsdauer, Sperre nach Fehlversuchen, OIDC), Schwellen (Platte, Zombie, Neustart-Schleife),
Aufbewahrung (Messwerte, Logs im Fenster, Meldungen, Zustellungen), Agent (Version, Protokoll,
Fähigkeiten, Steuerung an oder aus mit dem Weg zum Ändern), Über (Version, Lizenzen der Schriften
und Bibliotheken).

- Einzelne Einstellungen wirken sofort mit „Rückgängig“ in der Meldung.
- OIDC ist die Ausnahme: ein Formular mit „Speichern“ und „Verbindung testen“, weil eine halbe
  Konfiguration die Anmeldung bricht.
- Der Abschnitt „Agent“ ist nur Anzeige. Die Steuerung wird in der Konfiguration des Agents auf dem
  Host geschaltet, nicht in der Weboberfläche. Das ist Absicht und steht dort.

---

## 14. Mobil

Die mobile Ansicht ist für die Bereitschaft gebaut: nachsehen, einordnen, das Nötigste tun.

- **Rahmen:** Kopfzeile mit Host, Agent und Suche. Tab-Leiste unten mit Übersicht, Alerts,
  Container, Heartbeats, Mehr.
- **Reihenfolge auf jeder Seite:** erst was brennt, dann der Rest. Auf der Übersicht Alerts,
  Lagebild, Auslastung, Host.
- **Tabellen** zeigen Zustand (Zeichen und Wort), Namen mit einer zweiten Zeile für das Wichtigste
  (Grund, Fälligkeit, Akteur) und höchstens eine Zahl. Die ganze Zeile ist die Tippfläche, 48 px
  hoch. Kein seitliches Rollen.
- **Detail** ist eine eigene Seite mit Zurück-Pfeil, kein Seitenfach.
- **Aktionen:** im Seitenkopf als Knöpfe in Daumenhöhe (44 px). Dialoge kommen als Blatt von unten.
- **Was mobil geht:** Alerts bestätigen, Container und Units steuern, Logs lesen und filtern,
  Heartbeats pausieren, Caddy-Version zurücksetzen, Baseline bestätigen, Zustellung erneut
  versuchen, File-Drop.
- **Was mobil nicht geht:** Bearbeiten in Monaco (Caddyfile, Quadlets), Diff nebeneinander,
  Ziehen zum Sortieren. Die Seiten sagen es in einem Satz und zeigen die Datei nur lesend.
- **Logs mobil:** Zeit ohne Millisekunden, 12 px Mono, Umbruch an, Werkzeugzeile umbricht in zwei
  Reihen, der Strom füllt die Höhe.
- Ruhe für die Nacht: dunkel ist Standard, keine Animation außer dem dreimaligen Blinken beim
  Verbinden, keine automatischen Seitenwechsel.
- Entwürfe: `mobile.html` zeigt vier Seiten nebeneinander in 390 px.

---

## 15. Barrierefreiheit

- **Kontrast:** WCAG AA für Text (4,5:1) in allen Themes, auch für gedämpfte Zeilen. 3:1 für alles
  Nichttextliche mit Bedeutung. Werte in 6.3, per Test abgesichert.
- **Status nie nur Farbe:** Zeichen mit eigener Silhouette plus Wort, im Pulsband zusätzlich die
  Höhe, im Diff `+` und `−`, in Diagrammen Stricharten.
- **Tastatur:** vollständig, siehe 12.10. Fokus immer sichtbar, neutral, nur bei `:focus-visible`.
  Fokus kehrt nach Dialog, Palette und Seitenfach zurück.
- **Semantik:** eine `h1` je Seite, Tafeln sind `section` mit `aria-labelledby`, Navigation in
  `nav` mit `aria-current="page"`, Tabellen mit `th scope`, Dialoge über Radix mit Fokusfalle.
- **Live-Regionen:** Meldungen `role="status"`, Fehler im Formular `role="alert"`, Zustandsanzeige
  des Stroms `aria-live="polite"`. Logzeilen und Messwerte sind nicht live, sonst wird die Seite
  für Screenreader unbenutzbar.
- **Gesperrtes** ist `aria-disabled` und bleibt fokussierbar, damit der Grund vorgelesen wird.
- **Ziele:** mindestens 24 × 24 px am Computer, 44 × 44 px am Telefon.
- **Zoom:** bis 200 % ohne Verlust, weil die Umbrüche an der Inhaltsbreite hängen und alle Maße in
  `rem` stehen.
- **Bewegung:** `prefers-reduced-motion` schaltet alles ab.
- **Sprache:** `lang="de"`, Fremdwörter aus dem System (`healthy`) in `<span lang="en">`.

---

## 16. Guard-Tests für das Frontend

Aus `guard-tests.md`, angepasst auf OpsPulse. Jede Regel dieses Konzepts bekommt einen Test.

Statisch (Vitest über die Stylesheets und Kataloge):

- Geschlossene Klammern, keine Merge-Marker.
- Literale Farben (`#hex`, `rgb()`, `hsl()`, `oklch()`) nur in `tokens.css`.
- Kein `font-weight` als Zahl, kein `z-index` als Zahl, kein `border-radius` in px, keine
  handgeschriebene Fokuskontur außerhalb von `tokens.css` und der Basisschicht.
- Keine Akzent- oder Statusfarbe in `border`, `outline` oder `box-shadow` bei Zustandsselektoren
  (Liste aus `guard-tests.md`, ergänzt um `[aria-selected]`, `[aria-current]`, `[aria-pressed]`,
  `[data-state]`).
- Kein `border-left` und kein `border-inline-start`, ohne Ausnahme. Das Mockup kommt ohne aus.
- Kontrast: die Tabelle aus 6.3 wird für `dark`, `light` und beide Hochkontrast-Varianten aus
  `tokens.css` nachgerechnet.
- Tailwind: keine Klasse aus der Standardpalette (`bg-blue-500`). `tokens.css` setzt
  `--color-*: initial`, der Test sucht zusätzlich im Quelltext.
- i18n: gleiche Schlüssel in allen Sprachen, kein „Rechner“, kein „Sie“ oder „Ihr“ als Anrede, kein
  Emoji, kein Leerzeichen vor `…`, keine Mitte-Punkte als Trenner.
- Kein Inline-`<script>` und kein Inline-`<style>` in `index.html`. Keine externe URL im Build
  (`grep` über `dist/` nach `http://` und `https://` außer in Lizenztexten).

Gerendert (Playwright):

- Bei 360, 390, 768, 900, 1024, 1280, 1440, 1920 px: `scrollWidth <= innerWidth` auf jeder Seite,
  und keine Tabelle ist breiter als ihre Tafel.
- Hover, Tastaturfokus und Auswahl: kein Rahmen, keine Kontur, kein Schatten im Farbton von Akzent
  oder Status. Der Fokusring hat die Farbe von `--focus-ring`.
- Bestätigungsdialoge: Fokus liegt nach dem Öffnen auf „Abbrechen“, Eingabe löst nichts aus.
- Nur lesend: alle Elemente mit `data-control` sind `aria-disabled` und lösen keinen Request aus.
- Keine Fehler oder Warnungen in der Konsole.
- `axe` ohne Verstöße auf jeder Seite in beiden Themes.

---

## 17. Zu den Mockups

`design/mockup/` ist reines HTML und CSS mit einer kleinen Skriptdatei. Öffne `index.html` direkt im
Browser, es braucht keinen Server.

| Datei | Zeigt |
|---|---|
| `index.html` | Übersicht |
| `containers.html` | Container-Liste, Dialoge Neu starten und Stoppen |
| `container.html` | Container-Detail: Live-Logs (laufen wirklich, mit Anhalten, Folgen, Lücke), Quadlet, Verlauf |
| `caddy.html` | Caddyfile mit Verlauf, Diff (Klick auf „Version 41“), Dialoge Anwenden und Zurücksetzen, Routen, Zertifikate |
| `heartbeats.html` | Liste mit allen sechs Zuständen, Detail, Dialog Löschen mit Namen |
| `audit.html` | Audit-Log mit Kettenprüfung und Vorher/Nachher |
| `login.html` | Anmeldung mit Fehlerzustand |
| `mobile.html` | Vier Seiten in 390 px nebeneinander |

- **Strg+K** öffnet die Befehlspalette. In der Statuszeile schaltet „Steuerung: an“ auf „nur lesend“
  um, das Sonnen-Symbol wechselt das Theme. Auch per Adresse: `?ro=1`, `?theme=light`,
  `?open=palette`, `?open=dlg-stop`, `?tab=routes`, `?sel=v41`.
- Navigationspunkte ohne eigene Seite zeigen eine Meldung statt eines toten Links.
- `assets/tokens.mockup.css` ist aus `tokens.css` erzeugt (`@theme` durch `:root` ersetzt).
  `assets/icons.js` enthält die benutzten Lucide-Icons und die sieben Statuszeichen als Sprite.
- `shots.sh` rendert alle Screenshots neu (Headless-Chromium). `screens/` enthält 21 Bilder:
  Desktop 1440 px, Tablet 900 px, Telefon 390 px, je einmal hell, nur lesend, Palette und Dialog.
- `tokens.css` ist mit Tailwind CSS 4.3.5 probeweise übersetzt: die Namen ergeben Klassen wie
  `bg-surface`, `text-ok`, `rounded-md`, `@sm:inline`, `@split:grid`, und die Standardpalette
  (`bg-blue-500`) ist abgeschaltet.
- Geprüft: kein waagerechter Überlauf und keine seitlich rollende Tabelle bei acht Breiten auf
  allen Seiten und Tabs, keine Konsolenfehler, keine literale Farbe und kein `border-left` im
  Stylesheet.

**Bewusste Vereinfachungen im Mockup:** Der Editor ist ein eingefärbtes `<pre>` statt Monaco. Die
Verlaufslinien sind einfache SVG-Linien statt ECharts. Filter, Suche und Sortierung reagieren
nicht. Tooltips sind `title`-Attribute.

---

## 18. Stand des Backends zu den Annahmen des Konzepts

Die Punkte, die beim ersten Entwurf offen waren, sind im Backend geklärt:

1. **Container** liest der Server direkt aus der Podman-API (`GET /containers`), nicht über den
   Agent. Alle Container werden gezeigt. Stammt einer aus einem Quadlet (`systemd_unit` gesetzt),
   verlinkt die Oberfläche auf Unit und Quadlet. Starten, Stoppen und Neustarten hängen nur am
   Schalter des Servers (`read_only`) und an der Rolle. Ist `refreshed_at` leer, läuft die erste
   Abfrage noch: die Liste zeigt dann „lädt“, nicht „nicht erreichbar“.
2. **Steuerung** ist abfragbar: `GET /system/status` liefert `read_only` und im `HostInfo` des Agents
   `mutations_allowed`, `unit_allowlist`, `quadlet_users`. Das Segment „Steuerung: nur lesend“ gilt,
   wenn `read_only` oder nicht `mutations_allowed`. Die Fehlercodes `read_only`, `agent_forbidden`
   und `forbidden` halten die drei Gründe aus 12.5 auseinander.
3. **Pulsband** nur dort, wo es Verlaufsdaten gibt: Container (`history`), Heartbeats (`pings`),
   TLS (`checks`), Drift (`revisions`). Units haben keinen gespeicherten Verlauf und zeigen nur den
   aktuellen Zustand. Auf der Übersicht trägt das Lagebild deshalb nur dort ein Band, wo die Daten
   dafür ohnehin geladen sind, sonst steht der Satz allein.
4. **Lücke im Strom:** Der Server meldet `lagged` mit der Zahl der verlorenen Zeilen. Die Lücke
   wird angezeigt. Das Nachladen aus dem Journal ist vorgesehen, aber noch nicht gebaut.
5. **Betroffene Routen im Dialog** kommen aus `GET /caddy/routes` (`source_container`).

---

## 19. Entscheidungen (vom Owner an das Design übertragen, 28.11.2026)

Der Owner hat die offenen Gestaltungs- und Wortfragen an das Design übergeben. Sie sind hiermit
entschieden und gelten, bis er etwas anderes sagt.

| Thema | Entscheidung | Begründung |
|---|---|---|
| Schrift | Atkinson Hyperlegible Next und Mono bleiben | Eindeutige Zeichen (`0`/`O`, `1`/`l`) sind bei Hashes und Unit-Namen wichtiger als eine neutralere Anmutung |
| Rolle `viewer` | heißt „Betrachter“ | „Nur lesend“ ist schon der Zustand der Instanz, ein zweiter Gebrauch würde verwirren |
| Begriffe | „Alert“, „Heartbeat“, „Baseline“, „Zombie“ bleiben englisch. Das Modul heißt „Config-Drift“, im Text steht „weicht ab“ | So sprechen und suchen Admins. Eine Eindeutschung fände niemand in der Dokumentation der Werkzeuge wieder |
| Rollback | Ein Klick im Verlauf plus eine Bestätigung, die zeigt, was verloren geht | Eine Proxy-Konfiguration ohne Rückfrage zurückzudrehen kann alle Dienste vom Netz nehmen |
| Formulare | Objekte mit mehreren abhängigen Feldern (Heartbeat, TLS-Endpunkt, Drift-Wache, Route, Ziel und Quelle des Relays, Alert-Regel, Benutzer, Token) werden in einem Seitenfach bearbeitet und mit einem „Speichern“ abgeschlossen. Einzelne Schalter (Alert bei Ausfall, aktiv/aus, Pausieren, Theme) wirken sofort. Die Einstellungen der Instanz haben ein gemeinsames „Speichern“, weil der Server sie als Ganzes annimmt | Der Server prüft diese Objekte als Ganzes, ein halb gespeicherter Stand wäre ungültig. Das ist die Ausnahme, die `principles.md` vorsieht |
| Editoren am Telefon | Nur lesend, kein Monaco. Vergleichen und Zurücksetzen gehen | Eine Caddyfile auf 390 px zu tippen ist fehleranfälliger als der Fehler, den man damit beheben will |
| Anmeldeseite | Zeigt Instanzname und Version | Die Instanz ist nur intern erreichbar. Die Version hilft beim Support mehr, als sie einem Angreifer nützt |
| Sprache | Die erste Fassung ist nur deutsch | Ein Katalog für Englisch folgt, wenn es jemand braucht. Die Texte liegen gebündelt, nicht verstreut |
| Container ohne Quadlet | Werden angezeigt und sind steuerbar, nur der Link zu Unit und Quadlet fehlt | Der Server steuert Container direkt über Podman (siehe 18.1) |

Die Ausnahme für Formulare mit gemeinsamem „Speichern“ gehört laut `principles.md` zusätzlich unter
„Owner decisions“ in `CLAUDE.md`. Diesen Eintrag macht der Owner.

---

## 20. Stand der Umsetzung im Frontend (28.11.2026)

`frontend/` setzt dieses Konzept um. Wo die Umsetzung bewusst abweicht oder noch etwas fehlt:

- **Klassen statt nur Utilities:** Die Komponenten-Stile aus dem Mockup liegen als eigene Klassen in
  `frontend/src/styles/components.css` (`@layer components`), Tailwind-Utilities kommen für Layout
  im Einzelfall dazu. `frontend/src/styles/tokens.css` ist eine Kopie von `design/tokens.css`, ein
  Test hält beide gleich. Die Rasterklassen heißen `span-8` statt `col-8`, weil Tailwind `col-8`
  selbst belegt.
- **Theme:** Dunkel ist der Standard, auch wenn das System hell eingestellt ist. „Wie das System“
  ist eine ausdrückliche Wahl unter „Mein Konto“.
- **Texte** stehen noch in den Komponenten, gemeinsame Begriffe (Zustände, Rollen, Fehler, Formate)
  in `lib/status.ts`, `lib/api.ts` und `lib/format.ts`. Ein i18n-Katalog fehlt, siehe Abschnitt 19.
- **Pulsband** gibt es bei Containern (Verlauf im Detail), Heartbeats, TLS-Endpunkten und
  Drift-Revisionen. Das Lagebild der Übersicht kommt ohne aus.
- **Live-Strom:** Folgen, Anhalten, Filter, Stufe und „Ältere laden“ sind da, Lücken werden
  nachgeladen (siehe „Nachgezogen“ unten). Bei Container-Logs wird die Stufe aus dem Text geschätzt,
  weil die Engine keine liefert.
- **Diagramme:** CPU, Arbeitsspeicher mit Swap und Load aus `/host/metrics/history`. Je Container
  gibt es nur den aktuellen Wert, je Mount keinen Verlauf.
- **Proxy:** Routen werden gespeichert und über „Anwenden…“ mit Vorschau aktiv, nicht über den
  Entwurf des Editors. Das entspricht der API (`/caddy/routes/preview` und `/apply`).
- **Nicht gebaut:** Sortieren der angehefteten Units per Ziehen und die OIDC-Anmeldung (die API
  hat sie nicht).
- **Steuerung in drei Stufen:** Die Statuszeile zeigt „Steuerung: an“, „Steuerung: nur Container“
  (Server erlaubt Steuerbefehle, der Agent nicht oder er antwortet nicht) oder „Steuerung: nur
  lesend“. Container starten läuft ohne Rückfrage, Stoppen und Neustarten fragen nach.
- **Monaco** ist ohne Lader-Paket eingebunden, weil dessen Voreinstellung eine CDN-Adresse im Code
  trägt. `npm run check:offline` prüft, dass der Build keine Adresse nach außen enthält, die nicht
  als nie abgerufenes Literal mit Begründung erlaubt ist.
- **Layout-Prüfung:** `npm run test:e2e` (Playwright, `frontend/e2e/`) geht alle Routen in sechs
  Breiten und beiden Themes durch: Konsole und Netz, waagerechtes Rollen, Überlappung, Hover über
  alles Bedienbare, Fokusring, gekürzter Text, Dialoge, Seitenfächer, Palette und Meldungen.

- **Nachgezogen (28.11.2026, zweite Runde):**
  - *Live-Strom:* „Ältere laden“ steht oben im Strom und hält die Leseposition. Im Journal lädt es
    die Einträge vor der ältesten gezeigten Zeile mit denselben Filtern, bei Containern einen
    größeren Rückblick (1.000, 2.000, 5.000, 10.000 Zeilen), weil die Engine nur „die letzten N“
    kennt. Nach einer Trennung und bei `lagged` holt der Strom die fehlenden Zeilen nach (Journal:
    ab dem letzten Cursor; Container: großer Rückblick) und verwirft Doppelte über Cursor
    beziehungsweise Zeit plus Text. Ein Lückenzeichen erscheint nur noch, wenn das Nachladen
    scheitert oder nicht bis zur letzten bekannten Zeile zurückreicht.
  - *Caddy-Verlauf:* Über „Vergleichen mit“ lässt sich jede Version gegen jede andere stellen,
    nicht nur gegen die aktive. Das geht auch am Telefon.
  - *Audit-Log:* Admins exportieren als CSV oder JSONL mit Zeitraum und Ergebnis als Filter. JSONL
    ist das exakte Format für die Prüfung der Hash-Kette.
  - *Pulsband auf der Übersicht:* Telemetrie (CPU und Arbeitsspeicher aus
    `/host/metrics/history`), Heartbeats (Meldungen) und TLS-Radar (Prüfungen, ein Ergebnis gilt bis
    zum nächsten). Je Modul höchstens zwölf Einzelabfragen, darüber entfällt das Band. **Container
    bekommen auf der Übersicht kein Band:** Beobachtungen gibt es nur je Container
    (`GET /containers/{id}`), bei 67 Containern wären das 67 Abfragen je Aufruf der Übersicht. Dafür
    bräuchte es eine verdichtete Abfrage im Server. Drift-Revisionen halten nur Änderungen fest und
    ergeben kein Zeitband, Units haben keinen Verlauf.
  - *Monaco:* Hover, Falten, Mehrfachcursor, Zeilenoperationen, Kontextmenü und Wort-Hervorhebung
    sind nicht mehr im Bundle. Meldungen der Prüfung stehen unter dem Editor und als Markierung an
    der Zeile. Eingebaute Sprachen und Sprach-Worker waren nie enthalten.
