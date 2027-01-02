#!/bin/bash
# Browser im Arch-Container unter dem kopflosen Compositor: Einrichten, Bilder aller Ansichten,
# Wiederherstellen, Schlafen und Speicherverbrauch. Ergebnis in out/browser.
# Aufruf: browser-test.sh start|ansichten|schlafen (voneinander unabhängig, in GitHub gleichzeitig)
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/userspace/target/x86_64-unknown-linux-musl/release"
OUT="$ROOT/out/browser"
TEIL="${1:?start, ansichten oder schlafen}"
mkdir -p "$OUT"
FEHLER=0
fehler() { echo "FEHLER: $*" >&2; FEHLER=1; }
# Vor dem Einrichten: Der Container wird einmal aufgebaut und dann geteilt
sudo install -m 0755 "$ROOT/out/lucent-browser" /bin/lucent-browser
if [ ! -d /data/arch/usr ]; then
  sudo install -o root -g root -m 4755 "$BIN/lucent-box" /usr/local/bin/lucent-box
  [ -e /proc/sys/kernel/apparmor_restrict_unprivileged_userns ] && sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
  sudo cp /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs.pem
  sudo install -m 0755 "$BIN/lucent-fetch" "$BIN/lsh" /usr/bin/
  lucent-box einrichten > "$OUT/einrichten.log" 2>&1 || { fehler "einrichten"; tail -20 "$OUT/einrichten.log"; exit 1; }
fi
export XDG_RUNTIME_DIR="$(mktemp -d)" WAYLAND_DISPLAY=wayland-0
chmod 700 "$XDG_RUNTIME_DIR"
# lucent-box gibt XDG-Ordner nicht weiter: der Test nutzt die echten des CI-Rechners
H="$HOME"; mkdir -p "$H/.config/lucent" "$H/.local/share/lucent-browser"
mkfifo "$XDG_RUNTIME_DIR/cmd"
"$BIN/lucent-shell" --headless 1280x800 "$OUT" "$ROOT/work/fonts" < "$XDG_RUNTIME_DIR/cmd" > "$OUT/shell.log" 2>&1 &
SPID=$!
exec 3> "$XDG_RUNTIME_DIR/cmd"
cmd() { echo "$*" >&3; }
sleep 1
for i in 1 2 3 4; do
  echo "<!doctype html><meta charset=utf-8><title>Seite $i</title><body style='font:40px sans-serif;background:hsl($((i*80)) 45% 30%);color:#fff;padding:60px'><h1>Seite $i</h1><p>Gezeichnet von WebKit.<script>document.body.append(' JavaScript geht.')</script>" > "$H/$i.html"
done
U="file://$H"
start() { lucent-box browser "$@" >> "$OUT/browser.log" 2>&1 & }
laeuft() { pgrep -x lucent-browser > /dev/null; }
warte() { for _ in $(seq 60); do laeuft && { sleep "${1:-5}"; laeuft && return; }; sleep 0.5; done; fehler "Browser läuft nicht"; tail -30 "$OUT/browser.log"; }
ende() { pkill -TERM -x lucent-browser; sleep 2; }
seiten() { pgrep -xc WebKitWebProces ; }
speicher() { # PSS in MB (ohne doppelt gezählte Bibliotheken) aller Prozesse, auf deren Befehlszeile $1 passt
  for p in $(pgrep -f "$1"); do sudo awk -v n="$(tr " " _ < /proc/$p/comm)" '/^Pss:/ {printf "%s %d\n", n, $2/1024}' /proc/$p/smaps_rollup 2>/dev/null; done |
    awk '$2 > 1 {s+=$2; t=t" "$1"="$2} END {printf "%d MB (%s )\n", s, t}'
}
WIR='^(lucent-browser|/usr/local/bin/lucent-browser|/usr/lib/webkitgtk-6.0/|/usr/bin/bwrap|/usr/bin/xdg-dbus-proxy|bwrap|xdg-dbus-proxy)'

conf() { printf '[browser]\n%s\n[container]\nc1=Arbeit;#FF9F0A;\n' "$1" > "$H/.config/lucent/browser.conf"; }

echo "== Erster Start: Pakete einrichten"
script -qec "lucent-box browser $U/1.html" "$OUT/einrichtung.log" < /dev/null > /dev/null 2>&1 &
for _ in $(seq 240); do laeuft && break; sleep 1; done
warte 8
case "$TEIL" in
start)
cmd shot voll; sleep 1
echo "Eine Seite: $(speicher "$WIR"), Web-Prozesse: $(seiten)" | tee "$OUT/speicher.txt"
for i in 2 3 4; do start "$U/$i.html"; sleep 3; done
[ "$(pgrep -xc lucent-browser)" = 1 ] || fehler "Zweiter Aufruf öffnet einen zweiten Browser"
cmd shot vier-tabs; sleep 1
echo "Vier Seiten: $(speicher "$WIR"), Web-Prozesse: $(seiten)" | tee -a "$OUT/speicher.txt"
sleep 1
grep -c '^uri=' "$H/.local/share/lucent-browser/tabs" | grep -qx 4 || fehler "Tabs nicht gesichert"
# Strg+D anpinnen, Strg+T Adressfeld, „wort“ tippen
cmd down 29; cmd key 32; cmd up 29; sleep 1
cmd down 29; cmd key 20; cmd up 29; sleep 1
for k in 17 24 19 20; do cmd key $k; sleep 0.1; done
sleep 1; cmd shot adressfeld; sleep 1; cmd key 1; sleep 2
grep -q '^angepinnt=true' "$H/.local/share/lucent-browser/tabs" || fehler "Anpinnen nicht gesichert"
# Zeiger auf einen anderen Tab: Vorschau. Dann Container-Menü, Rechtsklick und Einstellungen
cmd move 150 265; sleep 3; cmd shot vorschau; sleep 1
cmd click 144 740; sleep 2; cmd shot container; sleep 1; cmd key 1; sleep 1
cmd click 274 740; sleep 2; cmd shot einstellungen; sleep 1
laeuft || fehler "Browser ist abgestürzt"
ende
echo "== Zum Vergleich: Firefox mit derselben Seite"
lucent-box pacman -S --noconfirm --needed firefox > "$OUT/firefox.log" 2>&1
lucent-box run firefox --no-remote --new-instance "$U/1.html" >> "$OUT/firefox.log" 2>&1 &
sleep 20
echo "Firefox, eine Seite: $(speicher '^/usr/lib/firefox/')" | tee -a "$OUT/speicher.txt"
pkill -x firefox; sleep 2
echo "== Zeichenarten im Vergleich"
for v in A=1 GSK_RENDERER=gl GSK_RENDERER=cairo "GSK_RENDERER=gl WEBKIT_SKIA_ENABLE_CPU_RENDERING=1"; do
  rm -f "$H/.local/share/lucent-browser/tabs"
  lucent-box run env $v lucent-browser "$U/1.html" >> "$OUT/browser.log" 2>&1 &
  warte 8
  echo "$v: $(speicher "$WIR")" | tee -a "$OUT/speicher.txt"
  ende
done
;;
ansichten)
ende
echo "== Wiederherstellen: nur der offene Tab lädt"
for i in 1 2 3 4; do printf '[%04d]\nuri=%s/%s.html\ntitel=Seite %s\ncontainer=%s\nangepinnt=%s\noffen=%s\n' $i "$U" $i $i "$([ $i = 4 ] && echo c1 || echo standard)" "$([ $i = 1 ] && echo true || echo false)" "$([ $i = 2 ] && echo true || echo false)"; done > "$H/vorlage"
for a in "position=rechts" "ansicht=kompakt" "position=oben" "position=unten;ansicht=kompakt" "ansicht=versteckt" "farben=light;dichte=hoch;akzent=#FF375F"; do
  conf "$(echo "$a" | tr ';' '\n')"
  cp "$H/vorlage" "$H/.local/share/lucent-browser/tabs"; start; warte 5
  n=$(seiten); [ "$n" = 1 ] || fehler "$a: $n Web-Prozesse statt 1"
  cmd shot "ansicht-$(echo "$a" | tr -c 'a-zA-Z0-9\n' '-')"; sleep 1
  ende
done

;;
schlafen)
ende
echo "== Schlafen"
conf "schlaf=1"
start "$U/1.html" ; warte 4
start "$U/2.html"; sleep 3
a=$(seiten); sleep 125; b=$(seiten)
echo "Web-Prozesse vor dem Schlafen: $a, danach: $b; Speicher danach: $(speicher "$WIR")" | tee -a "$OUT/speicher.txt"
[ "$b" -lt "$a" ] || fehler "Unbenutzte Tabs schlafen nicht ein"
# Aufwecken mit Strg+1
cmd down 29; cmd key 2; cmd up 29; sleep 4; cmd shot aufgewacht; sleep 1
laeuft || fehler "Browser ist beim Aufwecken abgestürzt"
ende
;;
esac
kill -0 $SPID 2>/dev/null || fehler "Compositor ist abgestürzt"
grep -iE 'critical|assert' "$OUT/browser.log" "$OUT/einrichtung.log" | sort | uniq -c | head -20
exit $FEHLER
