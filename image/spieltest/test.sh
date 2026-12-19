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

FIFO="$XDG_RUNTIME_DIR/cmd"; mkfifo "$FIFO"
LUCENT_XDEBUG=1 LUCENT_XWAYLAND="/usr/local/bin/lucent-box run Xwayland" "$BIN/lucent-shell" --headless 1280x800 "$OUT" "$ROOT/work/fonts" < "$FIFO" > "$OUT/shell.log" 2>&1 &
exec 3> "$FIFO"; cmd() { echo "$*" >&3; }
sleep 2
export DISPLAY="$(grep -o 'X11 bereit auf :[0-9]*' "$OUT/shell.log" | grep -o ':[0-9]*' | head -1)"
echo "DISPLAY=$DISPLAY"

zeit "Heroic starten"
lucent-box flathub starten com.heroicgameslauncher.hgl > "$OUT/heroic.log" 2>&1 &
S=$(date +%s); for i in $(seq 90); do grep -aq 'App is ready\|Frontend Ready' "$OUT/heroic.log" && break; sleep 1; done
zeit "Heroic bereit nach $(( $(date +%s) - S )) s"
sleep 8; cmd shot heroic; sleep 2
echo "---- Heroic ----"; tail -40 "$OUT/heroic.log"
pkill -f heroic; sleep 2

echo "== umu + Proton"
V="$HOME/.var/app/com.heroicgameslauncher.hgl/config/heroic/tools"; mkdir -p "$V/proton" "$V/umu"
url() { gh api "repos/$1/releases/latest" --jq ".assets[]|select(.name|test(\"$2\"))|.browser_download_url" | head -1; }
curl -sfL "$(url Open-Wine-Components/umu-launcher 'zipapp.tar$')" | tar -x -C "$V/umu" || fehler "umu laden"
curl -sfL "$(url GloriousEggroll/proton-ge-custom '^GE-Proton[0-9-]*.tar.gz$')" | tar -xz -C "$V/proton" || fehler "Proton laden"
UMU="$(find "$V/umu" -name umu-run | head -1)"; PROTON="$(find "$V/proton" -maxdepth 1 -name 'GE-*' | head -1)"
zeit "umu=$UMU proton=$PROTON"
x86_64-w64-mingw32-gcc -O2 -mwindows "$ROOT/image/spieltest/d3d11.c" -o "$V/spiel.exe" -ld3d11 -ldxgi -luuid || fehler "Testspiel bauen"
spiel() { # Name, Argument
  rm -f /tmp/lucent-d3d11.txt; S=$(date +%s)
  timeout 400 lucent-box run flatpak --user run --no-documents-portal --no-a11y-bus --filesystem=/tmp \
    --env=UMU_LOG=debug --env=PROTON_LOG=1 --env=PROTON_LOG_DIR="$V" --env=GAMEID=umu-default --env=PROTONPATH="$PROTON" --env=WINEPREFIX="$V/prefix" \
    --command="$UMU" com.heroicgameslauncher.hgl "$V/spiel.exe" $2 > "$OUT/$1.log" 2>&1 &
  for i in $(seq 330); do grep -qs 'bilder=30' /tmp/lucent-d3d11.txt && break; kill -0 $! 2>/dev/null || break; sleep 1; done
  zeit "$1: nach $(( $(date +%s) - S )) s: $(cat /tmp/lucent-d3d11.txt 2>/dev/null | tr '\n' ' ')"
  sleep 3; cmd shot "$1"; sleep 2
  grep -qs 'bilder=30 present=00000000' /tmp/lucent-d3d11.txt || { fehler "$1: zeigt kein Bild"; echo "---- $1 ----"; tail -70 "$OUT/$1.log"; ps axfo pid,etimes,stat,wchan:24,args | grep -v '\]$' | cut -c1-190 | tail -70; tail -50 "$V"/steam-*.log 2>/dev/null; }
  pkill -f spiel.exe; pkill wineserver; sleep 4
}
spiel fenster ""
spiel vollbild "voll"
cp "$V"/steam-*.log "$OUT/" 2>/dev/null
echo "---- Shell ----"; grep -v 'xwm: Ereignis\|commit' "$OUT/shell.log" | tail -40
exit $FEHLER
