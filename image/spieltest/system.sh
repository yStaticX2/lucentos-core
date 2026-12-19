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
cat > "$W/c" <<'C'
curl -s -T Bericht.txt http://10.0.2.2:8099/bericht.txt
C

L=$(sudo losetup -fP --show "$IMG"); mkdir -p "$W/mnt"
sudo udevadm settle
P=""; for q in "$L"p*; do [ "$(sudo blkid -p -s TYPE -o value "$q")" = ext4 ] && P="$q"; done
[ -n "$P" ] || { echo "keine Datenpartition"; sudo sfdisk -l "$L"; exit 1; }
sudo mount "$P" "$W/mnt" || exit 1
sudo mkdir -p "$W/mnt/home/lucent"; sudo cp "$W/a" "$W/b" "$W/c" "$W/spiel.exe" "$W/mnt/home/lucent/"; sudo chown -R 1000:1000 "$W/mnt/home/lucent"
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
grep -q 'bilder=30 present=00000000' "$OUT/b.txt" && ende ende 0
echo "FEHLER: Spiel startet im echten System nicht"; ende ende 1
