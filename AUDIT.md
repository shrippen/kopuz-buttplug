# Code-Audit kopuz-buttplug, 29.11.2026, Stand 9a41ee6

## Urteil
Das Repo lässt sich gut warten und steht besser da als beim letzten Audit. Die Bestandsliste der Strukturprüfung ist leer, die größte Datei ist von 964 auf 775 Zeilen geschrumpft, und alle neun Funde von damals sind angegangen worden. Die Bausteine rufen sich weiterhin nur so auf, wie `ARCHITECTURE.md` es erlaubt. Was bleibt, ist klein. Am wichtigsten ist ein Merkfeld beim Stroker, das zwei verschiedene Dinge speichert, und eine Musikfolge, bei der eine neue Art an sechs Stellen von Hand nachgetragen werden muss.

## Kennzahlen
| | letztes Audit | jetzt |
|---|---|---|
| Quelldateien | 8 Rust-Dateien (12 misst die Strukturprüfung) | 9 Rust-Dateien (13 misst die Strukturprüfung) |
| Einträge in der Bestandsliste | 1 | 0 |
| größte Datei (Zeilen) | 964 (`src/engine.rs`) | 775 (`src/engine.rs`) |
| längste Funktion (Zeilen) | 59, ein Test; außerhalb der Tests 52 (`decode_frame`) | 57, ein Test; außerhalb der Tests 52 (`decode_frame`) |

## Funde

### 1. Beim Stroker hält ein Merkfeld zwei verschiedene Dinge: die zuletzt gesendete Position und die Hublänge
Folgt ein Stroker der Lautstärke, merkt sich das Plugin die Position, an die es ihn geschickt hat. Daran entscheidet es, ob ein neuer Befehl nötig ist. Folgt er dem Takt, schreibt es in dasselbe Feld die Hublänge, also die Stärke, und nicht die Stelle, an der das Gerät steht. Die Anzeige braucht diese Doppelbedeutung, die Sendeentscheidung nicht. Wer eine der beiden Arten ändert, muss wissen, dass die andere dasselbe Feld beschreibt. Ein Beispiel: Ein Stroker auf Takt mit Stärke 50 % steht bei 75 %, im Feld steht aber 50 %. Wechselt er auf Lautstärke und die Musik ergibt gerade 50 %, hält das Plugin ihn für schon dort und schickt keinen Befehl.

Vorschlag: Ein Feld für die zuletzt gesendete Position und ein eigenes für den Wert, den die Anzeige zeigt.

Aufwand klein. Risiko: Für den Wechsel von Takt auf Lautstärke gibt es keinen Test, er käme zuerst.

Beleg: `src/session.rs:40-42`, `src/session.rs:170-175`, `src/session.rs:199-201`, `src/session.rs:103-108`.

### 2. Eine neue Art, der Musik zu folgen, muss an sechs Stellen von Hand nachgetragen werden
Für Lautstärke, Bass und Takt hält der Musikfolger je ein eigenes, benanntes Feld, und zwar zweimal: einmal für die laufende Rechnung und einmal für das Ergebnis. Anlegen, Füttern, Zurücksetzen und Abfragen zählen alle drei einzeln auf. Wer laut `ARCHITECTURE.md` zum Beispiel Höhen ergänzt, muss neben der Liste der Arten noch sechs weitere Stellen finden. Vergisst er das Zurücksetzen, läuft nach einer Pause nur die neue Art weiter.

Vorschlag: Die Folger und ihre Ergebnisse in einer Liste halten, die nach der Liste der Arten geordnet ist, damit eine neue Art nur dort und in der Rechnung dazukommt.

Aufwand klein, Risiko gering (Tests für alle drei Arten vorhanden).

Beleg: `src/follow.rs:95-99`, `src/follow.rs:103-109`, `src/follow.rs:116-122`, `src/follow.rs:125-133`, `src/follow.rs:136-143`, `src/follow.rs:145-149`.

### 3. Dreimal wird zuerst verbunden und dann die Verbindung noch einmal geholt, mit einem Zweig, der nie läuft
Musik, „Nach Geräten suchen“ und der Test-Knopf fragen zuerst, ob eine Verbindung steht oder sich öffnen lässt. Danach holen sie dieselbe Verbindung ein zweites Mal und brauchen dafür einen Zweig für „doch keine da“, der nach der ersten Frage nicht vorkommen kann. Wer einen vierten Weg ergänzt, kopiert das Muster samt totem Zweig. Ein Leser muss erst herausfinden, dass dieser Zweig nie läuft.

Vorschlag: Das Verbinden gibt die offene Verbindung gleich zurück oder sagt, dass keine da ist.

Aufwand klein, Risiko gering (alle drei Wege getestet).

Beleg: `src/engine.rs:116-123`, `src/engine.rs:170-175`, `src/engine.rs:202-208`, `src/engine.rs:84-111`.

### 4. Die Versionsnummer steht an zwei Stellen, und nur eine wird beim Release geprüft
Die Version steht in der Bauanleitung des Rust-Pakets und im Manifest des Plugins. Beim Release prüft das Skript nur, ob das Tag zum Manifest passt. Vergisst jemand die andere Stelle, geht das Release trotzdem hinaus, und die beiden Nummern widersprechen sich. Das betrifft jedes Release, also auch 0.1.1.

Vorschlag: Das Release-Skript prüft auch die zweite Nummer, oder die Prüfung in der CI vergleicht beide bei jedem Lauf.

Aufwand klein, Risiko gering.

Beleg: `Cargo.toml:22`, `kopuz-plugin.toml:3`, `scripts/index-entry.py:61-63`.

### 5. „Intiface ist nicht erreichbar“ ist dreimal verschieden formuliert
Dieselbe Lage meldet das Plugin an drei Stellen mit drei Texten: in der Statuszeile, als Fehler eines Knopfs und beim Prüfen der Adresse. Wer den Hinweis ändert, etwa auf einen anderen Rat, muss alle drei finden, und kopuz zeigt dem Nutzer bis dahin zwei Fassungen nebeneinander.

Vorschlag: Ein gemeinsamer Grundtext, den die Prüfung der Adresse nur um die Adresse ergänzt.

Aufwand klein, Risiko gering (die Statuszeile ist getestet, die anderen nur auf die Art des Fehlers).

Beleg: `src/panel.rs:31`, `src/engine.rs:166`, `src/lib.rs:80-81`.

### 6. Es gibt zwei nachgebaute Intiface-Server, und einige Tests der Steuerlogik prüfen noch einmal, was die Sitzung schon prüft
Das gemeinsame Testmodul aus dem letzten Audit gibt es jetzt. Es enthält aber zwei Server: einen über eine echte Netzwerkverbindung und einen im Speicher. Beide wissen je für sich, wie Upgrade, Handschlag und Geräteliste aussehen. Die meisten Tests der Steuerlogik laufen weiter über das Netzwerk (14 Mal gegen 1 Mal im Speicher). Zwei davon prüfen dasselbe wie Tests der Sitzung: den Hub des Test-Knopfs und den einen Befehl für beide Motoren. Die Hilfsfunktion „warten, bis das Gerät gelistet ist“ funktioniert nur mit dem Netzwerkserver und steht deshalb für den Speicherserver ein zweites Mal von Hand da. Ein Teil der Testhilfen liegt außerdem noch in `ws.rs` statt im Testmodul. Soll der nachgebaute Server etwas Neues können, etwa ein Gerät während der Sitzung melden, muss das an zwei Stellen gebaut werden.

Vorschlag: Die Tests der Steuerlogik auf den Server im Speicher umstellen, den Netzwerkserver auf einen Test für die echte Verbindung beschränken, die doppelten Tests streichen und die Testhilfen aus `ws.rs` ins Testmodul legen.

Aufwand mittel, Risiko gering (es ändern sich nur Tests).

Beleg: `src/testkit.rs:75-113`, `src/testkit.rs:157-173`, `src/engine.rs:604-616`, `src/session.rs:612-623`, `src/engine.rs:324-328`, `src/session.rs:538-549`, `src/engine.rs:386-395`, `src/engine.rs:655-661`, `src/ws.rs:373-416`.

### 7. Einige Teile sind nach außen sichtbar, obwohl sie niemand außerhalb ihrer Datei benutzt
Im WebSocket-Teil sind die Anfrage für das Upgrade, die Prüfung der Antwort und die Base64-Umwandlung für alle anderen Dateien offen. Gebraucht werden sie nur in der eigenen Datei. Das Gleiche gilt für die Protokollversion, den einzelnen Musikfolger und die Standardstärke. Wer eines davon ändern will, muss erst im ganzen Repo suchen, ob es woanders benutzt wird, und eine neue Datei könnte sie am vorgesehenen Weg vorbei benutzen.

Vorschlag: Diese Teile auf ihre Datei beschränken. Laut den Regeln muss der Eigentümer jede Änderung der Sichtbarkeit freigeben; hier wird sie enger.

Aufwand klein, Risiko gering.

Beleg: `src/ws.rs:108`, `src/ws.rs:118`, `src/ws.rs:219`, `src/protocol.rs:6`, `src/follow.rs:52`, `src/follow.rs:58`, `src/prefs.rs:25`.

### 8. Die Grenze, ab der ein Schalter als „an“ gilt, steht zweimal als nackte Zahl
Ob „Aktiv“ und ob ein Gerät an ist, entscheidet je ein Vergleich mit 0,5. Liefert kopuz Schalter einmal anders, etwa als 0 und 100, muss man beide Stellen finden.

Vorschlag: Eine kleine Funktion „Schalterwert als an oder aus“, die beide benutzen.

Aufwand klein, Risiko gering (beide Schalter getestet).

Beleg: `src/prefs.rs:125`, `src/prefs.rs:161`.

### 9. Der Einstieg liest die Adresse zweimal, um an die Fehlermeldung zu kommen
Beim Öffnen liest der Einstieg die Adresse und verwirft dabei den Grund, falls sie nicht stimmt. Beim Prüfen liest er sie deshalb noch einmal, nur um diesen Grund zu bekommen. Ändert sich, wie eine Adresse gelesen wird, laufen beide Aufrufe durch dieselbe Funktion; trotzdem hält das Plugin denselben Zustand auf zwei Wegen fest.

Vorschlag: Beim Öffnen den Grund aufbewahren und beim Prüfen nur noch ausgeben.

Aufwand klein, Risiko gering (für diesen Weg gibt es keinen Test, ein kurzer käme zuerst).

Beleg: `src/lib.rs:56-58`, `src/lib.rs:73`.

## Bestandsliste
Die Bestandsliste ist leer. Keine Datei und keine Funktion liegt über einer Grenze. Am nächsten liegt `src/engine.rs` mit 775 von 800 Zeilen; davon sind rund 510 Tests, und Fund 6 würde sie kürzen.

## Seit dem letzten Audit
- Fund 1 (Tests der Verbindung in der Steuerlogik): im Kern behoben. Das gemeinsame Testmodul gibt es, die Sendetests liegen jetzt bei der Sitzung und laufen ohne Netzwerk, und `engine.rs` ist nicht mehr in der Bestandsliste. Offen ist der Rest, siehe Fund 6.
- Fund 2 (Regel „darf das Gerät laufen, wie stark“ doppelt): behoben, Musik und Test-Knopf nutzen jetzt eine gemeinsame Funktion.
- Fund 3 (Hub des Strokers doppelt berechnet): behoben.
- Fund 4 (Merker „verbunden“ immer wahr): behoben, der Merker und der tote Zweig sind weg.
- Fund 5 (Stärkegrenze im Musikfolger): behoben.
- Fund 6 (Sendefehler des Test-Knopfs anders behandelt): behoben, mit Test. Ein fehlgeschlagener Stopp nach einem abgelehnten Test schließt jetzt ebenfalls die Verbindung.
- Fund 7 (Namen): behoben. Der Anzeigestatus heißt jetzt `Status` und die Gerätestärke `device_cap`.
- Fund 8 (Buchführung über Gesendetes von außen beschreibbar): behoben, nur die Geräteliste ist noch offen sichtbar.
- Fund 9 (Rundung als nackte Zahl): behoben.
- Abgelehnt hat der Eigentümer keinen Fund.
