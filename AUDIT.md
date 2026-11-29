# Code-Audit kopuz-buttplug, 29.11.2026, Stand ff8446a

## Urteil
Das Repo lässt sich gut warten. Es ist klein, jede Datei hat eine erkennbare Aufgabe, und die Bausteine rufen sich genau so auf, wie `ARCHITECTURE.md` es vorsieht. Ich habe keinen Aufruf gegen die erlaubte Richtung gefunden. Die Mängel sind klein: Zwei Rechenwege stehen doppelt, es gibt zwei tote Reste, und Namen sind uneinheitlich. Dazu liegen die Tests für den Verbindungsteil an der falschen Stelle; nur deshalb ist eine Datei über der Grenze. Das ist das erste Audit, also gibt es keinen Vergleich.

## Kennzahlen
| | letztes Audit | jetzt |
|---|---|---|
| Quelldateien | | 8 Rust-Dateien (12 Dateien misst die Strukturprüfung) |
| Einträge in der Bestandsliste | | 1 |
| größte Datei (Zeilen) | | 964 (`src/engine.rs`) |
| längste Funktion (Zeilen) | | 59, ein Test; außerhalb der Tests 52 (`ws.rs`, `decode_frame`) |

## Funde

### 1. Die Tests für die Verbindung zu Intiface stehen in der Datei der Steuerlogik und laufen über echte Netzwerkverbindungen
Etwa 700 der 964 Zeilen von `engine.rs` sind Tests. Ein Teil prüft aber, was `session.rs` entscheidet: wann ein Befehl hinausgeht, wie ein Stroker auf den Takt hin- und herfährt, den Mindestabstand zwischen zwei Befehlen. `session.rs` selbst hat nur einen Test. Diese Tests starten einen nachgebauten Intiface-Server über eine echte Netzwerkverbindung und warten mit kurzen Pausen. Derselbe Aufbau aus Server öffnen, Port holen und Server starten steht 19 Mal da. Das Testgerät „Simulated Stroker“ ist in `protocol.rs` noch einmal beschrieben. Wer an der Art ändert, wie ein Gerät bewegt wird, muss deshalb in `engine.rs` suchen statt neben dem Code. Außerdem steht die Datei nur wegen dieser Tests in der Bestandsliste.

Vorschlag: Den nachgebauten Server und die Testgeräte in ein gemeinsames Testmodul legen. Die Tests zum Senden und den nachgebauten Server nach `session.rs` bzw. ins Testmodul verschieben, wo es geht über den schon vorhandenen Ersatz-Datenstrom ohne Netzwerk (`Pipe` in `ws.rs`). Danach liegt `engine.rs` unter 800 Zeilen, und ihr Eintrag in der Bestandsliste fällt weg.

Aufwand mittel, Risiko gering (es werden nur Tests verschoben, der Programmcode bleibt gleich).

Beleg: `src/engine.rs:258`, `src/engine.rs:281-288`, `src/engine.rs:304`, `src/engine.rs:839-946`, `src/session.rs:441-466`, `src/ws.rs:373-416`, `src/protocol.rs:298`, `structure.baseline:4`.

### 2. Ob ein Gerät laufen darf und wie stark, steht zweimal: einmal für die Musik, einmal für den Test-Knopf
Die Steuerlogik prüft an zwei Stellen „Plugin aktiv und Gerät an“ und rechnet zweimal Gesamtstärke mal Gerätestärke: einmal, wenn die Musik ein Gerät antreibt, und einmal für den Test-Knopf. Kommt eine neue Regel dazu, zum Beispiel eine Obergrenze je Gerät, muss sie an beiden Stellen landen. Sonst fährt der Test-Knopf ein Gerät stärker als die Musik.

Vorschlag: Eine Funktion, die für ein Gerät „darf nicht“ oder „Stärke x“ liefert und von beiden Stellen benutzt wird.

Aufwand klein, Risiko gering (Tests für beide Wege vorhanden).

Beleg: `src/engine.rs:196-206`, `src/engine.rs:233-239`.

### 3. Der Hub eines Strokers wird zweimal gleich berechnet
Bei jedem Schlag und beim Test-Knopf wird die Position gleich berechnet: Mitte plus oder minus halbe Stärke. Daraus entsteht für jede Achse ein Fahrbefehl. Wer den Hub ändert, etwa um ihn nicht mehr um die Mitte zu legen, muss beide Stellen gleich ändern.

Vorschlag: Eine Hilfsfunktion „Fahrbefehle für alle Achsen zu dieser Position“, die beide Stellen aufrufen.

Aufwand klein, Risiko gering (Tests für Schlag und Test-Knopf vorhanden).

Beleg: `src/session.rs:199-208`, `src/session.rs:399-411`.

### 4. Der Zustand „verbunden“ ist immer wahr, und die Anzeige „Verbinde…“ für eine offene Verbindung kann nie erscheinen
Eine Sitzung entsteht erst nach dem vollständigen Handschlag mit Intiface. Danach wird der Merker „verbunden“ fest auf wahr gesetzt und nie wieder geändert. Die Steuerlogik fragt ihn trotzdem ab und hat für „Sitzung offen, aber nicht verbunden“ einen Zweig, der nie läuft. Ein Leser hält ihn für einen echten Zustand und baut womöglich darauf auf.

Vorschlag: Den Merker und den toten Zweig streichen. Ob eine Sitzung offen ist, sagt schon, dass sie verbunden ist.

Aufwand klein, Risiko gering (Tests der Statuszeile vorhanden).

Beleg: `src/session.rs:36`, `src/session.rs:243-246`, `src/engine.rs:137-138`.

### 5. Der Musikfolger hat eine Stärkegrenze, die im Programm immer auf voll steht
Die Einheit, die aus der Musik einen Wert von 0 bis 1 macht, nimmt eine eigene Obergrenze an. Im Programm wird sie überall mit 1 angelegt. Die Stärke wird erst später in der Steuerlogik verrechnet, und nur ein Test setzt einen anderen Wert. So gibt es zwei Orte für „Stärke“. Wer die Stärke ändern will, könnte an der falschen Stelle ansetzen.

Vorschlag: Die Obergrenze aus dem Musikfolger entfernen. Den Test so umschreiben, dass er die Stärke dort prüft, wo sie wirklich wirkt.

Aufwand klein, Risiko gering.

Beleg: `src/follow.rs:54`, `src/follow.rs:59-65`, `src/follow.rs:95`, `src/follow.rs:133-135`, `src/follow.rs:214-222`.

### 6. Ein Fehler beim Senden wird je nach Weg verschieden behandelt
Wenn Musik, Stopp, Ausschalten eines Geräts oder „Nach Geräten suchen“ beim Senden scheitert, schließt die Steuerlogik die Verbindung und wartet vor dem nächsten Versuch. Scheitert der Test-Knopf, meldet sie nur den Fehler und behält die kaputte Verbindung. Der nächste Musikbefehl scheitert dann erst noch einmal. Wer die Fehlerbehandlung ändert, muss jeden Weg einzeln kennen.

Vorschlag: Auch der Test-Knopf geht bei einem Sendefehler über dieselbe Fehlerbehandlung wie „Nach Geräten suchen“. Nur Sendefehler: „Gerät nicht steuerbar“ schließt die Verbindung nicht.

Aufwand klein, Risiko: Für diesen Fehlerfall fehlt ein Test, er käme zuerst.

Beleg: `src/engine.rs:215-217`, `src/engine.rs:175-178`, `src/engine.rs:189-191`, `src/engine.rs:226-228`.

### 7. Ein Name steht für zwei Dinge, und die Stärke hat vier Namen
„Link“ heißt einmal der Datenstrom, über den der WebSocket läuft, und einmal der Verbindungsstatus für die Anzeige. Die Steuerlogik muss den zweiten deshalb beim Einlesen umbenennen. Die Stärke heißt im Code je nach Stelle `master`, `cap`, `strength` und noch einmal `cap` im Musikfolger. Wer nach „Stärke“ sucht, findet nicht alles.

Vorschlag: Den Anzeigestatus z. B. `Status` nennen und die Stärken einheitlich benennen, etwa `master` und `device_cap`. Die Schlüssel der Bedienelemente (`strength`, `follow`, `follows`) bleiben, wie sie sind, weil kopuz gespeicherte Werte unter diesen Schlüsseln zurückgibt.

Aufwand klein, Risiko gering.

Beleg: `src/ws.rs:28`, `src/panel.rs:20`, `src/engine.rs:11`, `src/prefs.rs:64`, `src/prefs.rs:46`, `src/session.rs:63`, `src/follow.rs:54`.

### 8. Die Buchführung über Gesendetes ist von außen beschreibbar
Der Gerätezustand zeigt nach außen nicht nur die Geräteliste. Auch die Merklisten darüber, was zuletzt gesendet wurde, wann, und wo ein Stroker steht, sind von außen beschreibbar. Gebraucht werden sie nur in `session.rs`. Die Anzeige bekommt den Zustand nur lesend, aber die Steuerlogik kann die Merklisten von außen ändern. Eine Änderung an der Steuerlogik könnte so unbemerkt bestimmen, wann Befehle hinausgehen.

Vorschlag: Diese Merklisten nur für `session.rs` sichtbar machen. Nach den Regeln muss der Eigentümer jede Änderung der Sichtbarkeit ausdrücklich freigeben; hier wird sie enger, nicht weiter.

Aufwand klein, Risiko gering.

Beleg: `src/session.rs:35-47`, `src/session.rs:225`, `src/panel.rs:142`.

### 9. Die Rundung auf vier Stellen steht zweimal als nackte Zahl
Stärke und Position werden vor dem Senden auf vier Nachkommastellen gerundet. Die Zahl 10 000 steht dafür an zwei Stellen ohne Namen. Wer die Genauigkeit ändert, muss beide finden.

Vorschlag: Eine benannte Konstante mit einer kleinen Rundungsfunktion.

Aufwand klein, Risiko gering (beide Stellen getestet).

Beleg: `src/protocol.rs:60`, `src/protocol.rs:82`.

## Bestandsliste
Es gibt nur einen Eintrag: `src/engine.rs` mit 964 Zeilen. Die Datei lässt sich an einer natürlichen Naht trennen: Rund 260 Zeilen sind Steuerlogik, der Rest sind Tests. Fund 1 beseitigt den Eintrag. Keine Funktion liegt über einer Grenze.

## Seit dem letzten Audit
Das ist das erste Audit dieses Repos. Es gibt nichts zu vergleichen.
