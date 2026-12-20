#!/bin/bash
# Heroic (Flatpak) und ein Windows-Spiel über umu/Proton im Arch-Container starten –
# derselbe Weg wie auf dem PC, nur mit Software-Vulkan (lavapipe).
set -u
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN="$ROOT/userspace/target/x86_64-unknown-linux-musl/release"
OUT="$ROOT/out/spiele"; mkdir -p "$OUT"
FEHLER=0
fehler() { echo "FEHLER: $*"; FEHLER=1; }
T0=$(date +%s); zeit() { echo "[$(( $(date +%s) - T0 )) s] $*"; }
sudo install -o root -g root -m 4755 "$BIN/lucent-box" /usr/local/bin/lucent-box
sudo install -m 0755 "$BIN/lucent-fetch" /usr/local/bin/lucent-fetch
[ -e /proc/sys/kernel/apparmor_restrict_unprivileged_userns ] && sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
sudo cp /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs.pem
export XDG_RUNTIME_DIR="$(mktemp -d)"; chmod 700 "$XDG_RUNTIME_DIR"
export WAYLAND_DISPLAY=wayland-0
unset DBUS_SESSION_BUS_ADDRESS
lucent-box einrichten > "$OUT/einrichten.log" 2>&1 || { tail -20 "$OUT/einrichten.log"; exit 1; }
zeit "Container fertig"
lucent-box flathub einrichten > "$OUT/flathub.log" 2>&1 || { tail -20 "$OUT/flathub.log"; exit 1; }
lucent-box flathub installieren com.heroicgameslauncher.hgl > "$OUT/heroic-inst.log" 2>&1 || { tail -20 "$OUT/heroic-inst.log"; exit 1; }
zeit "Heroic installiert"
lucent-box run flatpak --user list

# Nur Symbole prüfen
for i in com.discordapp.Discord com.spotify.Client com.valvesoftware.Steam org.vinegarhq.Sober org.mozilla.firefox; do lucent-box flathub installieren $i > "$OUT/$i.log" 2>&1 || { echo "nicht installiert: $i"; tail -5 "$OUT/$i.log"; }; done
for f in /data/box/apps/*.app; do echo "== $f"; cat "$f"; I="$(sed -n 's/^icon = //p' "$f")"; file -L "$I"; ls -l "$I"; done
echo "---- Ausgelieferte Symbole"; find -L "$HOME/.local/share/flatpak/exports/share/icons" -type f | xargs file | sed "s|$HOME||"
ls -ld "$HOME" "$HOME/.local" "$HOME/.local/share" "$HOME/.local/share/flatpak"; namei -l "$(find "$HOME/.local/share/flatpak/exports/share/icons" -name '*heroic*' | head -1)"
tail -5 "$OUT"/heroic-inst.log
FIFO="$XDG_RUNTIME_DIR/cmd"; mkfifo "$FIFO"
LUCENT_XDEBUG=1 LUCENT_XWAYLAND="/usr/local/bin/lucent-box run Xwayland" "$BIN/lucent-shell" --headless 1280x800 "$OUT" "$ROOT/work/fonts" < "$FIFO" > "$OUT/shell.log" 2>&1 &
exec 3> "$FIFO"; cmd() { echo "$*" >&3; }
sleep 2
export DISPLAY="$(grep -o 'X11 bereit auf :[0-9]*' "$OUT/shell.log" | grep -o ':[0-9]*' | head -1)"
echo "DISPLAY=$DISPLAY"

mkdir -p "$OUT/conf/lucent"; P="$(cd /data/box/apps; ls *.app | sed 's/\.app$//' | paste -sd,)"; echo "bar.pinned = $P" > "$OUT/conf/lucent/settings.conf"; cat "$OUT/conf/lucent/settings.conf"
XDG_CONFIG_HOME="$OUT/conf" "$BIN/lucent-shell" --preview "$OUT/dock.png" 1280x800 desktop "$ROOT/work/fonts"; exit $FEHLER
ID=com.heroicgameslauncher.hgl
HC="$HOME/.var/app/$ID/config/heroic"; V="$HC/tools"; E="$V/ergebnis.txt"
mkdir -p "$V/proton" "$V/umu" "$HC/sideload_apps" "$HC/GamesConfig"
url() { gh api "repos/$1/releases/latest" --jq ".assets[]|select(.name|test(\"$2\"))|.browser_download_url" | head -1; }
curl -sfL "$(url Open-Wine-Components/umu-launcher 'zipapp.tar$')" | tar -x -C "$V/umu" || fehler "umu laden"
curl -sfL "$(url GloriousEggroll/proton-ge-custom '^GE-Proton[0-9-]*-x86_64.tar.gz$')" | tar -xz -C "$V/proton" || fehler "Proton laden"
UMU="$(find "$V/umu" -name umu-run -type f | head -1)"; PROTON="$(find "$V/proton" -maxdepth 1 -name 'GE-*' | head -1)"
zeit "umu=$UMU proton=$PROTON"
x86_64-w64-mingw32-gcc -O2 -mwindows "$ROOT/image/spieltest/d3d11.c" -o "$V/spiel.exe" -ld3d11 -ldxgi -luuid || fehler "Testspiel bauen"
gut() { grep -qs 'bilder=30 present=00000000' "$E"; }
warten() { local t=$(( $(date +%s) + $1 )); while [ "$(date +%s)" -lt "$t" ]; do grep -qs "$2" "$3" && return 0; [ -n "${4:-}" ] && ! kill -0 "$4" 2>/dev/null && return 1; sleep 0.2; done; return 1; }
prozesse() { ps -eo pid,ppid,etimes,stat,wchan:22,args | grep -iE 'heroic|umu|wine|proton|pv-|pressure|bwrap|portal|spiel|xwayland|reaper' | grep -v grep | cut -c1-200 | tail -50; }
stopp() { pkill -f spiel.exe; pkill wineserver; pkill -f 'heroic|umu-run'; pkill bwrap; sleep 3; }

# 1. umu + Proton direkt
spiel() {
  rm -f "$E"; S=$(date +%s)
  timeout 400 lucent-box run flatpak --user run --no-documents-portal --no-a11y-bus \
    --env=UMU_LOG=debug --env=PROTON_LOG=1 --env=PROTON_LOG_DIR="$V" --env=GAMEID=umu-default --env=PROTONPATH="$PROTON" --env=WINEPREFIX="$V/prefix" \
    --command="$UMU" $ID "$V/spiel.exe" $2 > "$OUT/$1.log" 2>&1 &
  warten 330 bilder=30 "$E" $!
  zeit "$1: nach $(( $(date +%s) - S )) s: $(tr '\r\n' '  ' < "$E" 2>/dev/null)"
  sleep 2; cmd shot "$1"; sleep 2
  gut || { fehler "$1: zeigt kein Bild"; echo "---- $1 ----"; grep -v 'DEBUG: [A-Za-z_]*=' "$OUT/$1.log" | tail -60; prozesse; tail -40 "$V"/steam-*.log 2>/dev/null; }
  stopp
}
spiel fenster ""
spiel vollbild "voll"

# 2. Der ganze Weg: Heroic startet das Spiel (wie der Knopf „Spielen“)
cat > "$HC/sideload_apps/library.json" <<J
{"games":[{"runner":"sideload","app_name":"lucenttest","title":"Testspiel","install":{"executable":"$V/spiel.exe","platform":"Windows","is_dlc":false},"folder_name":"$V","is_installed":true,"art_cover":"","art_square":"","canRunOffline":true}]}
J
cat > "$HC/GamesConfig/lucenttest.json" <<J
{"lucenttest":{"wineVersion":{"bin":"$PROTON/proton","name":"GE","type":"proton"},"winePrefix":"$V/prefix"},"version":"v0","explicit":true}
J
LOGS="$HOME/.var/app/$ID/.local/state/Heroic/logs"
heroic() { # Name, Startart (box = wie das Startmenü), Optionen
  n=$1; art=$2; shift 2; rm -f "$E"; rm -rf "$LOGS/games"; S=$(date +%s%N)
  if [ "$art" = box ]; then # schreibt wie auf dem PC nach ~/.cache/lucent/apps
    rm -f "$HOME/.cache/lucent/apps/$ID.log"; mkdir -p "$HOME/.cache/lucent/apps"
    ln -sf "$HOME/.cache/lucent/apps/$ID.log" "$OUT/$n.log"; lucent-box flathub starten $ID > /dev/null 2>&1 &
  else lucent-box run flatpak --user run --no-documents-portal --no-a11y-bus $ID "$@" > "$OUT/$n.log" 2>&1 & fi
  warten 60 'Frontend Ready' "$OUT/$n.log"; zeit "$n: Heroic bereit nach $(( ($(date +%s%N) - S) / 1000000 )) ms"
  lucent-box run flatpak --user run --no-documents-portal --no-a11y-bus $ID "$@" 'heroic://launch?appName=lucenttest&runner=sideload' > "$OUT/$n-2.log" 2>&1 &
  warten 100 bilder=30 "$E"
  zeit "$n: $(gut && echo SPIEL LAEUFT || echo SPIEL STARTET NICHT) ($(tr '\r\n' '  ' < "$E" 2>/dev/null))"
  sleep 1; cmd shot "$n"; sleep 2
  gut || { echo "-- Startprotokoll"; tail -30 "$LOGS"/games/*/launch.log 2>/dev/null; echo "-- Heroic"; grep -v '^    at' "$OUT/$n.log" | cut -c1-260 | tail -25; prozesse; }
  grep -c 'GPU access not allowed' "$OUT/$n.log"
  stopp
}
heroic h-box box; gut || fehler "Heroic startet das Spiel nicht"
cp "$V"/steam-*.log "$OUT/" 2>/dev/null
lucent-box bericht > "$OUT/bericht.txt" 2>&1; head -30 "$OUT/bericht.txt"
echo "---- Shell ----"; grep -v 'xwm: Ereignis\|commit' "$OUT/shell.log" | tail -40
exit $FEHLER
