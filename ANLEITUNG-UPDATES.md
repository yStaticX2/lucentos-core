# Updates einrichten

Ab jetzt kommen neue Fassungen von LucentOS als Update – wie bei Arch mit `pacman -Syu`,
nur mit Knopf: **Einstellungen → Über LucentOS → Updates → Aktualisieren**. Das aktualisiert
das System und (falls eingerichtet) die Apps aus dem Arch-Container. Danach einmal neu starten.

- LucentOS sieht 3 Minuten nach dem Start und dann alle 6 Stunden nach, ob es etwas Neues
  gibt, und meldet sich dann mit „Update verfügbar“.
- Jedes Update ist signiert; ohne passende Signatur wird nichts installiert.
- Startet ein Update nicht sauber, kommt beim nächsten Einschalten automatisch die alte
  Fassung. „Zurück“ holt die vorherige Fassung auch von Hand.

Die Updates liegen im **privaten** Repo `yStaticX2/lucentos-core`. Damit dein PC sie laden
darf, braucht er einmalig einen **Lesezugang** (GitHub-Token mit nur Leserechten).

## 1. Lesezugang (Token) auf GitHub anlegen

1. github.com → oben rechts dein Bild → **Settings** → ganz unten **Developer settings**
   → **Personal access tokens** → **Fine-grained tokens** → **Generate new token**
2. Name: `LucentOS-Updates`, Ablauf: z. B. 1 Jahr
3. **Repository access**: *Only select repositories* → `lucentos-core`
4. **Permissions → Repository permissions → Contents: Read-only**
   (sonst nichts anhaken; „Metadata: Read-only“ setzt GitHub selbst)
5. **Generate token** → Token kopieren (beginnt mit `github_pat_`). GitHub zeigt ihn nur
   einmal an.

Der Token kann nur lesen – nichts ändern, nichts löschen. Läuft er ab, einfach einen neuen
anlegen und wie unten eintragen.

## 2. USB-Stick vorbereiten (am Mac)

1. Stick anstecken → **Festplattendienstprogramm** → Stick wählen → **Löschen**
   → Format **MS-DOS (FAT)**, Schema **Master Boot Record**
2. Darauf kopieren:
   - `lucentos-zugang.txt` – eine Textdatei, in der nur der Token steht
     (TextEdit: *Format → In reinen Text umwandeln*, dann speichern)
   - `lucentos-update.efi` und `lucentos-update.efi.sig` aus der Vorabversion „test“
     (https://github.com/yStaticX2/lucentos-core/releases/tag/test)

## 3. Einmalig: erstes Update vom Stick

Deine jetzige Installation kennt die Online-Updates noch nicht. Deshalb kommt das erste
Update vom Stick:

1. Stick in den PC → **Einstellungen → Über LucentOS → Updates → Von USB-Stick → Suchen**
2. **Jetzt neu starten**. Nach etwa 40 Sekunden ist das Update übernommen.
3. Wieder **Einstellungen → Über LucentOS → Updates → Lesezugang → Vom USB-Stick lesen**
   (oder den Token von Hand ins Feld tippen und **Speichern**)
4. LucentOS prüft sofort und zeigt „LucentOS ist aktuell“ bzw. „Update verfügbar“.

Danach braucht es den Stick nicht mehr – künftige Updates kommen übers Internet.
Die Datei `lucentos-zugang.txt` am besten vom Stick löschen.

## Im Terminal

```
lucent-install pruefen                 # gibt es etwas Neues?
lucent-install aktualisieren online    # System aktualisieren (Passwort als erste Zeile)
lucent-box aktualisieren               # Apps aus dem Arch-Container (pacman -Syu)
lucent-install zurueck                 # vorherige Fassung
```
