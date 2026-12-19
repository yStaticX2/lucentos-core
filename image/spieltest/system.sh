#!/bin/bash
# Ein Windows-Spiel über Heroic im echten LucentOS starten (QEMU/KVM): Befehle werden wie von
# Hand ins Terminal getippt, Ergebnisse schickt das System per HTTP an diesen Rechner.
set -u
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"; IMG="$1"
OUT="$ROOT/out/system"; W="$ROOT/work/vm"; mkdir -p "$OUT" "$W/seite"
[ -w /dev/kvm ] || { echo "kein KVM"; exit 1; }
T0=$(date +%s); zeit() { echo "[$(( $(date +%s) - T0 )) s] $*"; }
truncate -s 20G "$IMG"
url() { gh api "repos/$1/releases/latest" --jq ".assets[]|select(.name|test(\"$2\"))|.browser_download_url" | head -1; }
PURL="$(url GloriousEggroll/proton-ge-custom '^GE-Proton[0-9-]*-x86_64.tar.gz$')"
x86_64-w64-mingw32-gcc -O2 -mwindows "$ROOT/image/spieltest/d3d11.c" -o "$W/spiel.exe" -ld3d11 -ldxgi -luuid || exit 1

cat > "$W/a" <<A
ID=com.heroicgameslauncher.hgl; HC="\$HOME/.var/app/\$ID/config/heroic"; V="\$HC/tools"
mkdir -p "\$V/proton" "\$HC/sideload_apps" "\$HC/GamesConfig"; cp "\$HOME/spiel.exe" "\$V/"
curl -sfL "$PURL" | tar -xz -C "\$V/proton"; P="\$(echo "\$V"/proton/GE-*)"
echo '{"games":[{"runner":"sideload","app_name":"lucenttest","title":"Testspiel","install":{"executable":"'\$V'/spiel.exe","platform":"Windows","is_dlc":false},"folder_name":"'\$V'","is_installed":true,"art_cover":"","art_square":"","canRunOffline":true}]}' > "\$HC/sideload_apps/library.json"
echo '{"lucenttest":{"wineVersion":{"bin":"'\$P'/proton","name":"GE","type":"proton"},"winePrefix":"'\$V'/prefix"},"version":"v0","explicit":true}' > "\$HC/GamesConfig/lucenttest.json"
(uname -a; df -h /home /tmp; free -m; flatpak --user list; ls "\$V/proton") > a.txt 2>&1
curl -s -T a.txt http://10.0.2.2:8099/a.txt
A
cat > "$W/b" <<'B'
ID=com.heroicgameslauncher.hgl; E="$HOME/.var/app/$ID/config/heroic/tools/ergebnis.txt"
flatpak --user run --no-documents-portal --no-a11y-bus $ID 'heroic://launch?appName=lucenttest&runner=sideload' > zweiter.log 2>&1 &
S=$(date +%s); for i in $(seq 360); do grep -qs bilder=30 "$E" && break; sleep 0.5; done
{ echo "SPIEL: $(tr '\r\n' '  ' < "$E" 2>/dev/null) nach $(( $(date +%s) - S )) s"; } > b.txt 2>&1
curl -s -T b.txt http://10.0.2.2:8099/b.txt
{ cat zweiter.log | tail -20; dmesg 2>&1 | tail -30; } > c.txt 2>&1
curl -s -T c.txt http://10.0.2.2:8099/c.txt
B
cat > "$W/d" <<'D'
# Startzeiten von Flatpak-Apps, erst ohne, dann mit den Diensten, die auf einem echten PC dazukommen
H=com.heroicgameslauncher.hgl; K=org.gnome.Calculator; exec > d.log 2>&1
export XDG_RUNTIME_DIR=/run/user/$(id -u); export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus
weg() { pkill -f 'heroic|gnome-calculator'; pkill bwrap; sleep 2; }
start() { # Name, App, Optionen: Zeit bis zum ersten Fenster
  local n=$1 a=$2 s i; shift 2; s=$(date +%s%N)
  flatpak --user run --no-documents-portal --no-a11y-bus --env=WAYLAND_DEBUG=1 $a "$@" > "z-$n.log" 2>&1 &
  for i in $(seq 1500); do grep -aq 'get_toplevel' "z-$n.log" && break; sleep 0.1; done
  echo "ZEIT $n: $(( ($(date +%s%N) - s) / 1000000 )) ms"; }
E="--disable-gpu-compositing --use-gl=angle --use-angle=swiftshader"
weg; flatpak --user install -y --noninteractive flathub $K > /dev/null 2>&1
echo "Dienste: $(ls /usr/share/dbus-1/services /usr/share/dbus-1/system-services | tr '\n' ' ')"
start 1-rechner $K; weg; start 1-rechner-warm $K; weg; start 1-heroic $H $E; weg
sudo pacman -S --noconfirm --needed bluez bluez-utils pipewire-audio > /dev/null 2>&1
sudo mkdir -p /run/dbus; sudo dbus-uuidgen --ensure=/etc/machine-id
sudo setsid dbus-daemon --system --nofork --nopidfile > sysbus.log 2>&1 < /dev/null &
sleep 2; sudo setsid /usr/lib/bluetooth/bluetoothd -n > /dev/null 2>&1 < /dev/null &
sleep 2; sudo dbus-monitor --system > mon-sys.log 2>&1 & dbus-monitor --session > mon-ses.log 2>&1 &
sleep 1; start 2-rechner $K; weg; start 2-heroic $H $E; sleep 5; weg
sudo pacman -S --noconfirm --needed xdg-desktop-portal xdg-desktop-portal-gtk > /dev/null 2>&1
pkill -f 'xdg-desktop-portal|flatpak-portal|xdg-permission|xdg-document'; sleep 2
start 3-rechner $K; weg; start 3-heroic $H $E; sleep 5; weg
echo "== Systembus"; tail -40 sysbus.log
echo "== System-Aufrufe"; grep -a 'method call\|error' mon-sys.log | cut -c1-230 | tail -60
echo "== Sitzungs-Aufrufe"; grep -a 'method call\|error' mon-ses.log | grep -av 'GetNameOwner\|AddMatch\|RemoveMatch' | cut -c1-230 | tail -120
for f in z-*.log; do echo "== $f"; grep -av '\->\|wl_\|xdg_\|zxdg\|zwp\|wp_' $f | cut -c1-230 | head -25; done
echo "== Prozesse"; ps -eo pid,etimes,stat,args | grep -v '\]$' | cut -c1-160
D
cat > "$W/c" <<'C'
curl -s -T Bericht.txt http://10.0.2.2:8099/bericht.txt
C

echo 'curl -s -T d.log http://10.0.2.2:8099/d.txt' > "$W/e"

L=$(sudo losetup -fP --show "$IMG"); mkdir -p "$W/mnt"
sudo udevadm settle
P=""; for q in "$L"p*; do [ "$(sudo blkid -p -s TYPE -o value "$q")" = ext4 ] && P="$q"; done
[ -n "$P" ] || { echo "keine Datenpartition"; sudo sfdisk -l "$L"; exit 1; }
sudo mount "$P" "$W/mnt" || exit 1
sudo mkdir -p "$W/mnt/home/lucent"; sudo cp "$W/a" "$W/b" "$W/c" "$W/d" "$W/e" "$W/spiel.exe" "$W/mnt/home/lucent/"; sudo chown -R 1000:1000 "$W/mnt/home/lucent"
sudo umount "$W/mnt"; sudo losetup -d "$L"

cat > "$W/empfang.py" <<'PY'
import http.server,os,sys
class H(http.server.BaseHTTPRequestHandler):
    def do_PUT(s):
        d=s.rfile.read(int(s.headers.get('Content-Length',0)))
        n=os.path.join(sys.argv[1],os.path.basename(s.path)); open(n+'.neu','wb').write(d); os.rename(n+'.neu',n)
        s.send_response(201); s.end_headers()
    def log_message(s,*a): pass
http.server.HTTPServer(('127.0.0.1',8099),H).serve_forever()
PY
rm -f "$OUT"/*.txt; python3 "$W/empfang.py" "$OUT" & HP=$!
for _ in $(seq 20); do echo ok > "$W/probe"; curl -sf -T "$W/probe" http://127.0.0.1:8099/probe.txt && break; sleep 0.2; done
[ -e "$OUT/probe.txt" ] || { echo "Empfänger läuft nicht"; exit 1; }
CODE=/usr/share/OVMF/OVMF_CODE_4M.fd; cp /usr/share/OVMF/OVMF_VARS_4M.fd "$W/vars.fd"; MON="$W/mon.sock"
qemu-system-x86_64 -machine q35,accel=kvm -cpu host -m 8192 -smp "$(nproc)" \
  -drive if=pflash,format=raw,readonly=on,file=$CODE -drive if=pflash,format=raw,file="$W/vars.fd" \
  -drive file="$IMG",format=raw,if=virtio,cache=unsafe -vga std -device qemu-xhci -device usb-tablet -device usb-kbd \
  -audiodev none,id=ton -device intel-hda -device hda-duplex,audiodev=ton -nic user,model=virtio-net-pci \
  -display none -serial file:"$OUT/serial.log" -monitor unix:"$MON",server,nowait & QP=$!
mon() { printf '%s\n' "$1" | socat - UNIX-CONNECT:"$MON" > /dev/null; }
shot() { mon "screendump $W/s.ppm"; sleep 1; pnmtopng "$W/s.ppm" > "$OUT/$1.png" 2>/dev/null; }
text() { local t="$1" i c k; for (( i=0; i<${#t}; i++ )); do c="${t:i:1}"
  case "$c" in y) k=z ;; z) k=y ;; [a-x]|[0-9]) k="$c" ;; .) k=dot ;; -) k=slash ;; ' ') k=spc ;; ';') k=shift-comma ;; *) echo "Zeichen $c"; exit 1 ;; esac
  mon "sendkey $k"; sleep 0.12; done; mon "sendkey ret"; }
# Auf eine Antwort warten; alle 30 s ein Foto (kleine Mausbewegung hält den Bildschirm an)
datei() { local i; for i in $(seq "$2"); do [ -s "$OUT/$1" ] && return 0; kill -0 $QP 2>/dev/null || return 1
  [ $((i % 30)) = 0 ] && { mon "mouse_move $((i % 60 ? 9 : -9)) 0"; shot "warten-$1-$(printf %03d "$i")"; }; sleep 1; done; return 1; }
ende() { shot "$1"; mon quit; sleep 1; kill $HP 2>/dev/null; for f in a b c bericht; do echo "---- $f"; cat "$OUT/$f.txt" 2>/dev/null; done; echo "---- serielle Konsole"; tail -80 "$OUT/serial.log"; exit "$2"; }
for _ in $(seq 60); do grep -aq 'lucent-net: eth0: 10' "$OUT/serial.log" 2>/dev/null && break; sleep 1; done
sleep 6; mon "sendkey ret"; sleep 3; mon "sendkey ret"; sleep 2; mon "sendkey meta_l-ret"; sleep 5
text "lucent-box einrichten; lucent-box flathub einrichten; lucent-box flathub installieren com.heroicgameslauncher.hgl; lucent-box run bash a"
shot tippen
datei a.txt 480 || { zeit "Einrichten klappt nicht"; ende einrichten 1; }
zeit "eingerichtet"
# Neustart: erst dann bietet die Oberfläche X11 an (wie beim normalen Gebrauch)
text "reboot"; N=$(grep -ac 'lucent-net: eth0: 10' "$OUT/serial.log")
for _ in $(seq 90); do [ "$(grep -ac 'lucent-net: eth0: 10' "$OUT/serial.log")" -gt "$N" ] && break; sleep 1; done
sleep 6; mon "sendkey ret"; sleep 3
# Heroic wie ein Benutzer über die Suche im Startmenü öffnen
mon "sendkey meta_l"; sleep 2; for k in h e r o i c; do mon "sendkey $k"; sleep 0.2; done; sleep 2; shot suche; mon "sendkey ret"
sleep 15; shot heroic
mon "sendkey meta_l-ret"; sleep 4; text "lucent-box run bash b"
datei b.txt 300; zeit "$(cat "$OUT/b.txt" 2>/dev/null)"; shot spiel
datei c.txt 20; sleep 1; text "lucent-box bericht; lucent-box run bash c"; datei bericht.txt 40
[ "${MESSEN:-}" = 1 ] && { mon "sendkey alt-f4"; sleep 1; mon "sendkey meta_l-ret"; sleep 4; text "lucent-box run bash d; lucent-box run bash e"; datei d.txt 1000; cat "$OUT/d.txt"; }
grep -q 'bilder=30 present=00000000' "$OUT/b.txt" && ende ende 0
echo "FEHLER: Spiel startet im echten System nicht"; ende ende 1
