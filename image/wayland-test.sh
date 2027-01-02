#!/bin/bash
# Fremde Wayland-Programme (foot, GTK 4) gegen den kopflosen Compositor testen.
# Bildschirmfotos landen in out/wayland. Fehlschlag, wenn der Compositor abstürzt.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/out/wayland"
SHELL_BIN="$ROOT/userspace/target/x86_64-unknown-linux-musl/release/lucent-shell"
mkdir -p "$OUT"
export XDG_RUNTIME_DIR="$(mktemp -d)"
chmod 700 "$XDG_RUNTIME_DIR"
export WAYLAND_DISPLAY=wayland-0
export GDK_BACKEND=wayland GSK_RENDERER=cairo GTK_A11Y=none NO_AT_BRIDGE=1
unset DISPLAY

# Tastaturbelegung mit libxkbcommon prüfen
for l in de us; do
  "$SHELL_BIN" --keymap $l > "$OUT/$l.xkb"
  hilfe="$(xkbcli compile-keymap --help 2>&1)"
  opt=""
  echo "$hilfe" | grep -q -- --from-xkb && opt="--from-xkb"
  echo "$hilfe" | grep -q -- "--keymap" && opt="--keymap"
  if [ -n "$opt" ]; then
    xkbcli compile-keymap $opt "$OUT/$l.xkb" > /dev/null 2> "$OUT/$l.xkb.log" && echo "xkb $l: ok" || { echo "FEHLER: xkb-Belegung $l"; cat "$OUT/$l.xkb.log"; }
  else
    echo "xkbcli kann keine Datei prüfen – übersprungen"
  fi
done

FIFO="$XDG_RUNTIME_DIR/cmd"
mkfifo "$FIFO"
FOTOHEIM="$(mktemp -d)"
HOME="$FOTOHEIM" LUCENT_TEST=1 LUCENT_XWAYLAND=Xwayland LUCENT_XDEBUG=1 "$SHELL_BIN" --headless 1280x800 "$OUT" "$ROOT/work/fonts" < "$FIFO" > "$OUT/shell.log" 2>&1 &
SPID=$!
exec 3> "$FIFO"
cmd() { echo "$*" >&3; }
lebt() { kill -0 $SPID 2>/dev/null; }
# Tastencodes: e18 c46 h35 o24 a30 l38 Leer57 Enter28
tippe() { for k in "$@"; do cmd key $k; sleep 0.05; done; }
sleep 1

echo "== foot"
foot > "$OUT/foot.log" 2>&1 &
FOOT=$!
sleep 3
tippe 18 46 35 24 57 35 30 38 38 24 28
sleep 1
cmd shot fremd-foot
sleep 1
kill $FOOT 2>/dev/null

echo "== Zwischenablage (eigene Apps, beide Richtungen über den Compositor)"
CLIP_BIN="$(dirname "$SHELL_BIN")/lucent-settings"
HOME="$XDG_RUNTIME_DIR" "$CLIP_BIN" --zwischenablage setze "Grüße aus LucentOS ✓" > "$OUT/clip-setze.log" 2>&1 &
CS=$!
sleep 2
GOT="$(HOME="$XDG_RUNTIME_DIR" "$CLIP_BIN" --zwischenablage lies 2> "$OUT/clip-lies.log")"
wait $CS 2>/dev/null
if [ "$GOT" = "Grüße aus LucentOS ✓" ]; then
  echo "Zwischenablage: ok"
else
  echo "FEHLER: Zwischenablage liefert „$GOT“"; cat "$OUT/clip-setze.log" "$OUT/clip-lies.log"; clipfail=1
fi
# Die App, aus der kopiert wurde, ist jetzt beendet: Der Inhalt muss bleiben
GOT="$(HOME="$XDG_RUNTIME_DIR" "$CLIP_BIN" --zwischenablage lies 2> "$OUT/clip-lies2.log")"
if [ "$GOT" = "Grüße aus LucentOS ✓" ]; then echo "Zwischenablage nach Ende der App: ok"
else echo "FEHLER: Zwischenablage nach Ende der App liefert „$GOT“"; clipfail=1; fi
# Verlauf: zweiten Text kopieren, ersten über Super+V in foot einfügen
HOME="$XDG_RUNTIME_DIR" "$CLIP_BIN" --zwischenablage setze "zweiter" 2> /dev/null
foot sh -c 'head -1 > "$XDG_RUNTIME_DIR/eingefuegt"' > "$OUT/foot-clip.log" 2>&1 &
sleep 3
cmd down 125; cmd key 47; cmd up 125; sleep 0.5
cmd shot zwischenablage
cmd key 108; cmd key 28; sleep 1; cmd key 28; sleep 1
GOT="$(cat "$XDG_RUNTIME_DIR/eingefuegt" 2>/dev/null)"
if [ "$GOT" = "Grüße aus LucentOS ✓" ]; then echo "Verlauf mit Super+V: ok"
else echo "FEHLER: Verlauf fügt „$GOT“ ein"; cmd shot zwischenablage-fehler; clipfail=1; fi

echo "== Bildschirmfoto mit der Home-Taste"
cmd move 100 100; cmd key 102; sleep 0.5; cmd shot fotowerkzeug; cmd key 28
for _ in $(seq 50); do F="$(ls "$FOTOHEIM/Bilder/Bildschirmfotos/"*.png 2>/dev/null | head -1)"; [ -s "$F" ] && break; sleep 0.1; done
sleep 0.3
if pngtopnm "$F" 2>/dev/null | head -c 15 | grep -aq '1280 800'; then echo "Bildschirmfoto: ok ($(stat -c %s "$F") Byte)"
else echo "FEHLER: kein Bildschirmfoto"; ls -lR "$FOTOHEIM"; clipfail=1; fi

echo "== Wiedergabe im Kontrollzentrum"
dbus-daemon --session --address="unix:path=$XDG_RUNTIME_DIR/bus" --nofork --nopidfile > "$OUT/dbus.log" 2>&1 &
DB=$!
for _ in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/bus" ] && break; sleep 0.1; done
DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus" /usr/bin/python3 "$ROOT/image/player.py" "$OUT/zwischenablage.png" > "$OUT/player.log" 2>&1 &
PL=$!
warte_auf() { for _ in $(seq 80); do grep -q "$1" "$2" && return 0; sleep 0.1; done; echo "FEHLER: „$1“ fehlt"; cat "$OUT/player.log"; grep Wiedergabe "$OUT/shell.log"; clipfail=1; }
warte_auf 'Wiedergabe „Testlied 1“ von „Übung“, läuft: true, Bild: true' "$OUT/shell.log"
cmd medien PlayPause; warte_auf '„Testlied 1“ von „Übung“, läuft: false' "$OUT/shell.log"
cmd medien Next; warte_auf 'Testlied 2' "$OUT/shell.log"
cmd shot player
cmd down 125; cmd key 30; cmd up 125; sleep 0.5
cmd shot kontrollzentrum
cmd key 1
kill $PL $DB 2>/dev/null

echo "== gtk4-demo"
gtk4-demo > "$OUT/gtk4-demo.log" 2>&1 &
DEMO=$!
sleep 9
cmd shot fremd-gtk4-demo
sleep 1
# Maximieren per Super+Pfeil hoch, dann Bild
cmd down 125; cmd key 103; cmd up 125
sleep 2
cmd shot fremd-gtk4-demo-max
kill $DEMO 2>/dev/null
sleep 1

echo "== Vollbild (foot --fullscreen)"
foot --fullscreen > "$OUT/foot-voll.log" 2>&1 &
FV=$!
sleep 4
cmd shot vollbild
# Super+F: zurück zum normalen Fenster mit Leiste
cmd down 125; cmd key 33; cmd up 125
sleep 2
cmd shot vollbild-aus
kill $FV 2>/dev/null
sleep 1

echo "== gtk4-widget-factory"
WAYLAND_DEBUG=1 gtk4-widget-factory > "$OUT/gtk4-widget-factory.log" 2>&1 &
WF=$!
# GTK sucht beim Start erst eine Grafikkarte (dauert auf dem CI-Rechner ~5 s)
sleep 10
cmd shot fremd-gtk4-widgets
# Aufklappliste (Popup-Menü) über den Pfeil des ersten Eingabefelds öffnen
cmd click 409 133
sleep 2
cmd shot fremd-gtk4-menue
cmd key 1
sleep 1
kill $WF 2>/dev/null
sleep 1

# X11 ohne Kasten (rootless): Xwayland startet beim ersten X-Programm, jedes X-Fenster
# wird ein eigenes Fenster der Shell
x11fail=0
if command -v Xwayland > /dev/null; then
  echo "== X11 rootless"
  XD="$(grep -o 'X11 bereit auf :[0-9]*' "$OUT/shell.log" | grep -o ':[0-9]*' | head -1)"
  if [ -z "$XD" ]; then
    echo "FEHLER: Shell bietet kein X11 an"; x11fail=1
  else
    DISPLAY=$XD xeyes -geometry 320x220 > "$OUT/x11-xeyes.log" 2>&1 &
    XE=$!
    sleep 4
    DISPLAY=$XD xclock -geometry 200x200 > "$OUT/x11-xclock.log" 2>&1 &
    XC=$!
    sleep 3
    cmd shot x11-rootless
    kill -0 $XE 2>/dev/null || { echo "FEHLER: xeyes läuft nicht"; cat "$OUT/x11-xeyes.log"; x11fail=1; }
    kill -0 $XC 2>/dev/null || { echo "FEHLER: xclock läuft nicht"; cat "$OUT/x11-xclock.log"; x11fail=1; }
    n="$(grep -c 'X11-Fenster „' "$OUT/shell.log")"
    echo "X11-Fenster in der Shell: $n"
    [ "$n" -ge 2 ] || { echo "FEHLER: X11-Fenster erscheinen nicht als eigene Fenster"; x11fail=1; grep -E 'xwm|Xwayland|\(EE\)|\(WW\)' "$OUT/shell.log" | head -120; }
    kill $XE $XC 2>/dev/null
    sleep 1
  fi
fi

ok=0
lebt || ok=1
cmd quit
sleep 1
kill $SPID 2>/dev/null
exec 3>&-

# ---- Skalierung: 2560x1600 (automatisch 150 %), danach live auf 200 %
echo "== Skalierung"
rm -f "$FIFO"; mkfifo "$FIFO"
"$SHELL_BIN" --headless 2560x1600 "$OUT" "$ROOT/work/fonts" < "$FIFO" > "$OUT/shell-hidpi.log" 2>&1 &
SPID=$!
exec 3> "$FIFO"
sleep 1
TERM_BIN="$(dirname "$SHELL_BIN")/lucent-term"
LUCENT_FONTS="$ROOT/work/fonts" "$TERM_BIN" > "$OUT/term.log" 2>&1 &
LT=$!
sleep 2
tippe 18 46 35 24 57 35 30 38 38 24 28
sleep 1
cmd shot skala-150-terminal
kill $LT 2>/dev/null
HOME="$XDG_RUNTIME_DIR" LUCENT_FONTS="$ROOT/work/fonts" "$(dirname "$SHELL_BIN")/lucent-settings" > "$OUT/settings.log" 2>&1 &
LS=$!
sleep 2
cmd shot skala-150-einstellungen
kill $LS 2>/dev/null
# Dateimanager: muss starten und laufen bleiben
mkdir -p "$XDG_RUNTIME_DIR/Downloads/beispiel" && echo hallo > "$XDG_RUNTIME_DIR/Downloads/notiz.txt"
HOME="$XDG_RUNTIME_DIR" LUCENT_FONTS="$ROOT/work/fonts" "$(dirname "$SHELL_BIN")/lucent-files" "$XDG_RUNTIME_DIR/Downloads" > "$OUT/files.log" 2>&1 &
LF=$!
sleep 2
cmd shot skala-150-dateien
kill -0 $LF 2>/dev/null || { echo "FEHLER: lucent-files ist beendet"; cat "$OUT/files.log"; ok=1; }
kill $LF 2>/dev/null
# Eigene Apps: müssen starten und laufen bleiben; Notizen sichern Getipptes von selbst
APPS="$(dirname "$SHELL_BIN")/lucent-apps"
echo "# Hallo" > "$XDG_RUNTIME_DIR/Downloads/lies.md"
for a in notizen "text $XDG_RUNTIME_DIR/Downloads/lies.md" kalender monitor mail bilder laufwerke konsole; do
  n="${a%% *}"
  HOME="$XDG_RUNTIME_DIR" LUCENT_FONTS="$ROOT/work/fonts" "$APPS" $a > "$OUT/app-$n.log" 2>&1 &
  AP=$!
  sleep 2
  if [ "$n" = notizen ]; then
    tippe 18 46 35 24
    for i in $(seq 50); do grep -rqi echo "$XDG_RUNTIME_DIR/Dokumente/Notizen" 2>/dev/null && break; sleep 0.2; done
    grep -rqi echo "$XDG_RUNTIME_DIR/Dokumente/Notizen" 2>/dev/null && echo "Notizen sichern: ok" || { echo "FEHLER: Notiz wurde nicht gesichert"; cat "$OUT/app-$n.log"; appfail=1; }
  fi
  cmd shot "app-$n"
  sleep 0.5
  kill -0 $AP 2>/dev/null || { echo "FEHLER: lucent-apps $n ist beendet"; cat "$OUT/app-$n.log"; appfail=1; }
  kill $AP 2>/dev/null
done
# Xwayland im eigenen Fenster (so läuft Steam): X-Programm darin muss erscheinen
if command -v Xwayland > /dev/null; then
  Xwayland :47 -geometry 900x600 -shm -noreset -nolisten tcp > "$OUT/xwayland.log" 2>&1 &
  XW=$!
  for i in $(seq 50); do [ -e /tmp/.X11-unix/X47 ] && break; sleep 0.1; done
  DISPLAY=:47 xeyes -geometry 300x200+50+50 > "$OUT/xeyes.log" 2>&1 &
  XE=$!
  sleep 2
  cmd shot xwayland-fenster
  kill -0 $XW 2>/dev/null || { echo "FEHLER: Xwayland ist beendet"; cat "$OUT/xwayland.log"; ok=1; }
  kill -0 $XE 2>/dev/null || { echo "FEHLER: xeyes läuft nicht in Xwayland"; cat "$OUT/xeyes.log"; ok=1; }
  kill $XE $XW 2>/dev/null
fi
foot > "$OUT/foot-hidpi.log" 2>&1 &
FOOT=$!
sleep 3
tippe 18 46 35 24 57 35 30 38 38 24 28
sleep 1
cmd shot skala-150-foot
kill $FOOT 2>/dev/null
sleep 1
WAYLAND_DEBUG=1 gtk4-widget-factory > "$OUT/gtk-hidpi.log" 2>&1 &
WF=$!
sleep 10
cmd shot skala-150-gtk
cmd scale 2
sleep 3
cmd shot skala-200-gtk
kill $WF 2>/dev/null
sleep 1
lebt || ok=1
cmd quit
sleep 1
kill $SPID 2>/dev/null
echo "---- Skalierung: Protokoll ----"
grep -o -E 'wp_fractional_scale_v1@[0-9]+\.preferred_scale\([0-9]+\)|wl_surface@[0-9]+\.set_buffer_scale\([0-9]+\)|wp_viewport@[0-9]+\.set_destination\([-0-9, ]+\)|wl_output@[0-9]+\.scale\([0-9]+\)' "$OUT/gtk-hidpi.log" | sort | uniq -c | head -20
cat "$OUT/shell-hidpi.log" "$OUT/term.log"
echo "---- Compositor ----"
cat "$OUT/shell.log"
for f in foot gtk4-demo gtk4-widget-factory; do
  echo "---- $f ----"
  grep -v '^\[' "$OUT/$f.log" | tail -n 15
done
echo "---- Protokoll rund um den Klick (gtk4-widget-factory) ----"
grep -n -E 'wl_pointer@[0-9]+\.(enter|button)|xdg_popup|get_popup|xdg_positioner|grab' "$OUT/gtk4-widget-factory.log" | head -40
if [ $ok -ne 0 ]; then
  echo "FEHLER: Der Compositor ist abgestürzt." >&2
  exit 1
fi
if [ "${appfail:-0}" -ne 0 ]; then
  echo "FEHLER: Eine der eigenen Apps läuft nicht." >&2
  exit 1
fi
if [ "${x11fail:-0}" -ne 0 ]; then
  echo "FEHLER: X11 ohne Kasten (rootless) funktioniert nicht." >&2
  exit 1
fi
if [ "${clipfail:-0}" -ne 0 ]; then
  echo "FEHLER: Die Zwischenablage funktioniert nicht." >&2
  exit 1
fi
