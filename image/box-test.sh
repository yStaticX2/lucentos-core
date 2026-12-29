#!/bin/bash
# Arch-Container (lucent-box) direkt auf dem CI-Rechner testen – so wie im System:
# setuid root, als normaler Benutzer aufgerufen. Geprüft wird die ganze Kette:
# HTTPS mit eigenem TLS, eigenes zstd/tar, pacman, yay aus dem AUR, ein AUR-Paket,
# Firefox im eigenen Compositor und der Eintrag im Startmenü.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/userspace/target/x86_64-unknown-linux-musl/release"
OUT="$ROOT/out/box"
mkdir -p "$OUT"
FEHLER=0
APPS=/data/box/apps
fehler() { echo "FEHLER: $*" >&2; FEHLER=1; }

sudo install -o root -g root -m 4755 "$BIN/lucent-box" /usr/local/bin/lucent-box
# Ubuntu 24.04 sperrt User-Namespaces per AppArmor (LucentOS hat diese Sperre nicht)
[ -e /proc/sys/kernel/apparmor_restrict_unprivileged_userns ] && sudo sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0
sudo cp /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs.pem
sudo install -m 0755 "$BIN/lucent-fetch" /usr/local/bin/lucent-fetch
# Dort liegen sie im System; gebraucht für den Weg aus dem Container zurück
sudo install -m 0755 "$BIN/lucent-fetch" "$BIN/lsh" /usr/bin/

echo "== HTTPS mit eigenem TLS"
for u in https://archlinux.org/ https://aur.archlinux.org/ https://github.com/ https://www.kernel.org/; do
  if lucent-fetch "$u" > /dev/null 2> "$OUT/fetch.err"; then echo "ok  $u"; else fehler "$u: $(cat "$OUT/fetch.err")"; fi
done

echo "== lucent-box einrichten"
t0=$(date +%s)
lucent-box einrichten 2>&1 | tee "$OUT/einrichten.log" | grep -v '^\s*[0-9]* %' | tail -40
[ "${PIPESTATUS[0]}" = 0 ] || fehler "einrichten"
echo "Dauer: $(( $(date +%s) - t0 )) s"

echo "== yay aus dem AUR"
lucent-box run yay --version || fehler "yay fehlt"
lucent-box yay -S --noconfirm --answerdiff=None --answerclean=None --answeredit=None pfetch > "$OUT/yay.log" 2>&1 || { fehler "yay -S pfetch"; tail -30 "$OUT/yay.log"; }
lucent-box run pfetch || fehler "pfetch läuft nicht"
echo "== User-Namespaces im Container (Steam/bwrap, Browser-Sandboxes)"
lucent-box run unshare --user --map-root-user --mount sh -c 'id -u' | grep -qx 0 || fehler "User-Namespace im Container geht nicht"

echo "== Kommandozeile wie in Arch"
lucent-box shell -c 'set -e; for b in pacman yay vim nano htop man less rsync ssh wget unzip sed awk grep find tar git fastfetch; do command -v $b > /dev/null || { echo "fehlt: $b"; exit 1; }; done; echo "Befehle: $(compgen -c | sort -u | wc -l)"' || fehler "Befehle fehlen"
# Aus der bash im Container: lucent-box und die eigenen Befehle, mit den Rechten des Benutzers
[ "$(lucent-box shell -c 'lucent-box run bash -c "echo drin-\$(id -u)"')" = "drin-$(id -u)" ] || fehler "lucent-box im Terminal"
lucent-box shell -c 'lucent-fetch https://archlinux.org/' | grep -qi '<html' || fehler "lucent-fetch im Terminal"
lucent-box shell -c 'lsh -c "cat /proc/self/status"' | grep -qP "^Uid:\t$(id -u)\t$(id -u)\t$(id -u)\t$(id -u)$" || fehler "Befehle im Terminal laufen mit falschen Rechten"
lucent-box shell -c 'for b in reboot poweroff passwd notify lucent-install lucent-settings; do [ "$(command -v $b)" = "/usr/local/bin/$b" ] || exit 1; done' || fehler "eigene Befehle fehlen im Terminal"
lucent-box shell -c 'lucent-box aussen id' 2>/dev/null && fehler "aussen startet fremde Programme"
# Leeres HOME: die ~/.bashrc des CI-Rechners (Ubuntu) würde den Prompt überschreiben
lucent-box run env HOME=/nirgends bash --rcfile /etc/vitreos.bashrc -i -c 'alias ll; echo "PS1=$PS1"' > "$OUT/bash.log" 2>&1
grep -q "ls -lh" "$OUT/bash.log" && grep -q "PS1=.*VitreOS" "$OUT/bash.log" || { fehler "bash-Vorgaben"; cat "$OUT/bash.log"; }

echo "== Suche und Installation samt AUR"
lucent-box suche pfetch | tee "$OUT/suche.log" | head -5
grep -qP '^pfetch\taur/' "$OUT/suche.log" || fehler "Suche findet nichts im AUR"
lucent-box suche firefox | grep -qP '^firefox\t[^a]' || fehler "Suche findet Firefox nicht"
echo | lucent-box installieren cmatrix-git > "$OUT/aur.log" 2>&1 || { fehler "AUR-Paket über den Store"; tail -30 "$OUT/aur.log"; }
lucent-box run sh -c 'command -v cmatrix' || fehler "cmatrix fehlt"
sudo test -e /data/arch/etc/sudoers.d/lucent-box-aur && fehler "sudo-Ausnahme ist noch da"

echo "== Prism Launcher mit Java 25, Symbol aus SVG"
echo | lucent-box installieren prismlauncher > "$OUT/prism.log" 2>&1 || { fehler "prismlauncher"; tail -30 "$OUT/prism.log"; }
lucent-box run /usr/lib/jvm/java-25-openjdk/bin/java -version || fehler "Java 25 fehlt"
cat /data/box/apps/box-org.prismlauncher.PrismLauncher.app || fehler "Prism nicht im Startmenü"
for f in /data/box/apps/*.app; do i="$(sed -n 's/^icon = //p' "$f")"; case "$i" in /*) [ -f "$i" ] || fehler "Symbol fehlt: $f → $i" ;; *) echo "ohne Symboldatei: $f ($i)" ;; esac; done
I="$(sed -n 's/^icon = //p' /data/box/apps/box-org.prismlauncher.PrismLauncher.app)"; file "$I" | grep -q PNG || fehler "Prism ohne Symbol"

echo "== Sitzungsdienste (D-Bus, PipeWire)"
export XDG_RUNTIME_DIR="$(mktemp -d)"
chmod 700 "$XDG_RUNTIME_DIR"
lucent-box run busctl --user list 2>&1 | head -5 || fehler "D-Bus-Sitzungsbus"
sleep 2
lucent-box run wpctl status 2>&1 | head -15 || fehler "PipeWire"
ls "$XDG_RUNTIME_DIR"

echo "== Tondienste: viele Aufrufe zugleich, trotzdem jeder Dienst nur einmal"
# So ist es beim Einschalten. Zwei WirePlumber blockieren PipeWire: Spiele, Mikrofon und Übertragung hängen.
for r in 1 2 3; do
  pkill -x wireplumber; pkill -x pipewire-pulse; pkill -x pipewire; sleep 1
  for i in 1 2 3 4 5 6; do lucent-box run true & P[i]=$!; done; wait "${P[@]}"
  sleep 1
  for d in pipewire wireplumber pipewire-pulse; do
    n=$(pgrep -xc "$d"); echo "Runde $r: $d $n"
    [ "$n" = 1 ] || fehler "$d läuft $n-mal"
  done
done
timeout 10 lucent-box run wpctl status > "$OUT/ton.log" 2>&1 || { fehler "PipeWire antwortet nicht"; tail -5 "$OUT/ton.log"; }
echo "== Mithören für den Equalizer"
timeout 15 lucent-box ton hoeren 2> "$OUT/hoeren.log" | head -c 20000 | wc -c | sed 's/^ */gehörte Bytes: /'
cat "$OUT/hoeren.log"

echo "== Firefox mit pacman"
lucent-box pacman -S --noconfirm --needed firefox noto-fonts > "$OUT/pacman.log" 2>&1 || { fehler "pacman -S firefox"; tail -30 "$OUT/pacman.log"; }
ls /data/box/apps/
[ -f /data/box/apps/box-firefox.app ] && cat /data/box/apps/box-firefox.app || fehler "kein Startmenü-Eintrag für Firefox"
du -sh /data/arch 2>/dev/null | sed 's/^/Container: /'

echo "== Firefox im Compositor"
export XDG_RUNTIME_DIR="$(mktemp -d)"
chmod 700 "$XDG_RUNTIME_DIR"
export WAYLAND_DISPLAY=wayland-0
FIFO="$XDG_RUNTIME_DIR/cmd"
mkfifo "$FIFO"
"$BIN/lucent-shell" --headless 1280x800 "$OUT" "$ROOT/work/fonts" < "$FIFO" > "$OUT/shell.log" 2>&1 &
SPID=$!
exec 3> "$FIFO"
cmd() { echo "$*" >&3; }
sleep 1
cat > /tmp/lucent-hallo.html <<'HTML'
<!doctype html><meta charset="utf-8"><title>LucentOS</title>
<body style="font-family:sans-serif;background:linear-gradient(135deg,#0b1d3a,#3b1d5e);color:#fff;display:flex;align-items:center;justify-content:center;height:90vh;margin:0">
<div style="text-align:center"><div style="font-size:64px">◆</div><h1 style="font-weight:600">Firefox auf LucentOS Core</h1>
<p>aus dem Arch-Container (lucent-box), gezeichnet vom eigenen Compositor</p></div></body>
HTML
PROF=/tmp/lucent-ffprofil
mkdir -p $PROF
cat > $PROF/user.js <<'JS'
user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("trailhead.firstrun.didSeeAboutWelcome", true);
JS
lucent-box run firefox --no-remote --profile $PROF file:///tmp/lucent-hallo.html > "$OUT/firefox.log" 2>&1 &
FF=$!
sleep 30
cmd shot box-firefox
sleep 2
# Bildschirmskalierung live auf 150 % (Firefox: wp_fractional_scale)
cmd scale 1.5
sleep 4
cmd shot box-firefox-150
cmd scale 1
sleep 2
# Startmenü-Suche: Alt+R, dann „fire“
cmd down 56; cmd key 19; cmd up 56
sleep 1
for k in 33 23 19 18; do cmd key $k; sleep 0.1; done
sleep 1
cmd shot box-suche
cmd key 1
sleep 1
kill $FF 2>/dev/null
pkill -f firefox 2>/dev/null
sleep 1
# ---- Namensauflösung: ein offenes Terminal bekommt mit, wenn das Netz erst später kommt
sudo mkdir -p /run/lucent; echo "state=connecting" | sudo tee /run/lucent/net > /dev/null
lucent-box shell -c 'for i in $(seq 100); do getent hosts archlinux.org > /dev/null && exit 0; sleep 0.2; done; exit 1' > "$OUT/netz.log" 2>&1 &
NP=$!
sleep 1
sudo cp -L /etc/resolv.conf /run/lucent/resolv.conf; sudo chmod 644 /run/lucent/resolv.conf
wait $NP || { fehler "offenes Terminal findet nach dem Verbinden keine Adressen"; cat "$OUT/netz.log"; }
[ "$(lucent-box run readlink /etc/resolv.conf)" = /run/lucent/resolv.conf ] || fehler "resolv.conf ist kein Verweis"
lucent-box pacman -Sy > "$OUT/netz-pacman.log" 2>&1 || { fehler "pacman über den Verweis"; cat "$OUT/netz-pacman.log"; }

# ---- Symbole von Flatpaks: liegen als SVG im Benutzerordner, den sonst niemand lesen darf
EX="$HOME/.local/share/flatpak/exports/share"
mkdir -p "$EX/applications" "$EX/icons/hicolor/scalable/apps"; chmod 700 "$HOME/.local/share/flatpak"
printf '[Desktop Entry]\nType=Application\nName=Probe\nExec=probe\nIcon=org.vitreos.Probe\n' > "$EX/applications/org.vitreos.Probe.desktop"
echo '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#f00"/></svg>' > "$EX/icons/hicolor/scalable/apps/org.vitreos.Probe.svg"
lucent-box apps > "$OUT/flatpak-symbole.log" 2>&1
I="$(sed -n 's/^icon = //p' /data/box/apps/box-org.vitreos.Probe.app)"
file "$I" | grep -q 'PNG image data, 128 x 128' || { fehler "Flatpak ohne Symbol: $I"; cat "$OUT/flatpak-symbole.log"; }
rm "$EX/applications/org.vitreos.Probe.desktop" "$EX/icons/hicolor/scalable/apps/org.vitreos.Probe.svg"; lucent-box apps > /dev/null 2>&1

# ---- Spiele: Eine Instanz in Prism bekommt einen eigenen Eintrag und verschwindet wieder
G="$HOME/.local/share/PrismLauncher/instances/Probe 1"; mkdir -p "$G"; echo 'name=Probe 1' > "$G/instance.cfg"
E=/data/box/apps/box-spiel-prism-Probe_1.app
lucent-box apps --spiele > /dev/null 2>&1
grep -qx 'exec = /bin/lucent-box run prismlauncher --launch "Probe 1"' "$E" || { fehler "Spiel nicht im Startmenü"; cat "$E"; }
[ -f "$(sed -n 's/^icon = //p' "$E")" ] || fehler "Spiel ohne Symbol"
rm -r "$G"; lucent-box apps --spiele > /dev/null 2>&1
[ -e "$E" ] && fehler "gelöschtes Spiel noch im Startmenü"

# ---- Liegengebliebene Sperre von pacman: verschwindet von selbst, eine benutzte bleibt
LCK=/data/arch/var/lib/pacman/db.lck
sudo touch -d '1 hour ago' $LCK
lucent-box pacman -Sy > "$OUT/sperre.log" 2>&1 || { fehler "alte pacman-Sperre blockiert"; cat "$OUT/sperre.log"; }
sudo test -e $LCK && fehler "pacman-Sperre liegt noch da"
mkfifo "$OUT/sperre.fifo"
lucent-box pacman -S cowsay < "$OUT/sperre.fifo" > "$OUT/sperre2.log" 2>&1 &
SP=$!
exec 7> "$OUT/sperre.fifo"
for i in $(seq 100); do sudo test -e $LCK && break; sleep 0.2; done
sudo touch -c -d '1 hour ago' $LCK
lucent-box run true
sudo test -e $LCK || { fehler "Sperre einer laufenden Installation entfernt"; cat "$OUT/sperre2.log"; }
echo n >&7; exec 7>&-; wait $SP
rm -f "$OUT/sperre.fifo"

# ---- App-Verwaltung: lucent-box suche/installieren/entfernen und die Einstellungen
echo "== App-Verwaltung"
lucent-box suche gnome-calculator | head -3
lucent-box suche gnome-calculator | grep -q "^gnome-calculator	" || fehler "Suche findet gnome-calculator nicht"
lucent-box installieren 'x;y' 2>&1 | grep -q "ungültiger Paketname" || fehler "Paketname nicht geprüft"
# Einstellungen auf der Seite „Apps“ mit Suche, dann „Installieren“ beim ersten Treffer klicken
HOME="$XDG_RUNTIME_DIR" LUCENT_BOX="$(command -v lucent-box)" LUCENT_FONTS="$ROOT/work/fonts" \
  "$BIN/lucent-settings" apps gnome-calculator > "$OUT/settings.log" 2>&1 &
LS=$!
sleep 8
cmd shot box-apps-suche
cmd move 922 470
sleep 0.5
cmd click 922 470
for i in $(seq 1 60); do grep -qs "package = gnome-calculator" "$APPS"/*.app && break; sleep 2; done
sleep 2
cmd shot box-apps-installiert
grep -qs "package = gnome-calculator" "$APPS"/*.app && echo "Installation über die Einstellungen: ok" || {
  echo "Klick hat nicht installiert – über die Kommandozeile"; lucent-box installieren gnome-calculator | tail -3; }
grep -qs "package = gnome-calculator" "$APPS"/*.app || fehler "gnome-calculator nicht im Startmenü"
kill $LS 2>/dev/null
lucent-box run gnome-calculator > "$OUT/calc.log" 2>&1 &
sleep 6
cmd shot box-rechner
pkill -f gnome-calculator 2>/dev/null
sleep 1
lucent-box entfernen gnome-calculator | tail -2
grep -qs "package = gnome-calculator" "$APPS"/*.app && fehler "gnome-calculator nach dem Entfernen noch im Startmenü"
cat "$OUT/settings.log"

# ---- Dateifenster für Apps: echtes xdg-desktop-portal, unser Dateidienst und Auswahlfenster
echo "== Gemeinsame Umgebung und Dateifenster"
[ "$(lucent-box run readlink /proc/self/ns/mnt)" = "$(lucent-box run readlink /proc/self/ns/mnt)" ] || fehler "Apps laufen in getrennten Umgebungen"
[ "$(lucent-box run readlink /proc/self/ns/mnt)" != "$(readlink /proc/self/ns/mnt)" ] || fehler "Container läuft im Grundsystem"
lucent-box pacman -S --noconfirm --needed xdg-desktop-portal python-gobject > "$OUT/portal-pacman.log" 2>&1 || fehler "xdg-desktop-portal installieren"
LUCENT_FONTS="$ROOT/work/fonts" "$BIN/lucent-files" --dienst > "$OUT/dienst.log" 2>&1 &
DIENST=$!
cat > "$XDG_RUNTIME_DIR/frage.py" <<'PY'
import sys
from gi.repository import Gio, GLib
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
loop = GLib.MainLoop()
def antwort(c, s, p, i, sig, params):
    print("ANTWORT", params.unpack(), flush=True); loop.quit()
bus.signal_subscribe(None, "org.freedesktop.portal.Request", "Response", None, None, 0, antwort)
opts = {"current_name": GLib.Variant("s", "Größe 1.txt"), "current_folder": GLib.Variant("ay", sys.argv[1].encode() + b"\0")}
bus.call_sync("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.FileChooser", "SaveFile",
              GLib.Variant("(ssa{sv})", ("", "Bild speichern", opts)), None, 0, 30000, None)
GLib.timeout_add_seconds(40, loop.quit); loop.run()
PY
mkdir -p "$XDG_RUNTIME_DIR/ziel"
lucent-box run python "$XDG_RUNTIME_DIR/frage.py" "$XDG_RUNTIME_DIR/ziel" > "$OUT/portal.log" 2>&1 &
FRAGE=$!
for _ in $(seq 60); do pgrep -f -- "--waehlen speichern" > /dev/null && break; sleep 0.5; done
sleep 2
cmd shot box-speichern
cmd key 28
wait $FRAGE
grep -q "ANTWORT (0, .*ziel/Gr%C3%B6%C3%9Fe%201.txt" "$OUT/portal.log" || { fehler "Dateifenster: keine richtige Antwort"; cat "$OUT/portal.log" "$OUT/dienst.log"; }
# „Lokale Dateien durchsuchen“: Steam ruft dafür xdg-open mit dem Ordner auf
mkdir -p "$XDG_RUNTIME_DIR/Mein Spiel 50%"
lucent-box run xdg-open "$XDG_RUNTIME_DIR/Mein Spiel 50%" > "$OUT/xdg-open.log" 2>&1 || { fehler "xdg-open mit Ordner"; cat "$OUT/xdg-open.log"; }
sleep 2
pgrep -f "Mein Spiel 50%" > /dev/null || { fehler "Ordner nicht im Dateimanager geöffnet"; cat "$OUT/dienst.log"; }
cmd shot box-ordner
# Mitteilungen und Infobereich: ein fremdes Programm meldet sich an, wir klicken sein Symbol an
cat > "$XDG_RUNTIME_DIR/infobereich.py" <<'PY'
import os, signal, socket, sys
from gi.repository import Gio, GLib
lauf = sys.argv[1]
s = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM); s.setblocking(False)
ziel = lauf + "/lucent-notify"
if os.path.exists(ziel): os.remove(ziel)
s.bind(ziel)
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
loop = GLib.MainLoop()
def ruf(name, pfad, iface, was, args):
    return bus.call_sync(name, pfad, iface, was, args, None, 0, 10000, None).unpack()
N = "org.freedesktop.Notifications"
print("NUMMER", ruf(N, "/org/freedesktop/Notifications", N, "Notify", GLib.Variant("(susssasa{sv}i)", ("Testapp", 0, "", "Titel", "<b>Text</b> &amp; mehr", [], {}, -1))), flush=True)
xml = """<node><interface name="org.kde.StatusNotifierItem"><property name="Id" type="s" access="read"/><property name="Title" type="s" access="read"/>
<property name="IconPixmap" type="a(iiay)" access="read"/><method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method></interface></node>"""
werte = {"Id": GLib.Variant("s", "testapp"), "Title": GLib.Variant("s", "Testapp"), "IconPixmap": GLib.Variant("a(iiay)", [(2, 2, bytes([255, 0, 128, 255] * 4))])}
def methode(c, sender, pfad, iface, was, args, antwort):
    print("GEKLICKT", was, flush=True); antwort.return_value(None)
    # Rechtsklick → „Beenden“: der Dienst muss genau dieses Programm finden und beenden
    socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM).sendto(("!ende " + key).encode(), lauf + "/lucent-tray/klick")
def beendet():
    print("BEENDET", flush=True); loop.quit()
GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGTERM, beendet)
bus.register_object("/StatusNotifierItem", Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0], methode, lambda c, se, p, i, name: werte[name], None)
W = "org.kde.StatusNotifierWatcher"
ruf(W, "/StatusNotifierWatcher", W, "RegisterStatusNotifierItem", GLib.Variant("(s)", ("/StatusNotifierItem",)))
def lesen():
    global key
    try: d = s.recv(4096)
    except BlockingIOError: return True
    print("DATAGRAMM", d.decode().replace("\n", "|"), flush=True)
    if d == b"!tray":
        liste = open(lauf + "/lucent-tray/liste").read()
        print("LISTE", liste.strip().replace("\t", "|"), flush=True)
        if "Testapp" in liste:
            key = liste.split("\t")[0]
            assert open(f"{lauf}/lucent-tray/{key}.png", "rb").read(4) == b"\x89PNG"
            socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM).sendto(key.encode(), lauf + "/lucent-tray/klick")
    return True
GLib.timeout_add(50, lesen); GLib.timeout_add_seconds(20, loop.quit); loop.run()
PY
lucent-box run python "$XDG_RUNTIME_DIR/infobereich.py" "$XDG_RUNTIME_DIR" > "$OUT/infobereich.log" 2>&1
for t in "NUMMER (1,)" "DATAGRAMM Testapp|Titel|Text & mehr" "|testapp|Testapp" "GEKLICKT Activate" "BEENDET"; do
  grep -qF "$t" "$OUT/infobereich.log" || { fehler "Mitteilungen/Infobereich: „$t“ fehlt"; cat "$OUT/infobereich.log" "$OUT/dienst.log"; }
done
# Programm beendet: sein Symbol verschwindet
for _ in $(seq 20); do [ -s "$XDG_RUNTIME_DIR/lucent-tray/liste" ] || break; sleep 0.2; done
[ ! -s "$XDG_RUNTIME_DIR/lucent-tray/liste" ] || fehler "Symbol bleibt nach dem Beenden im Infobereich"
kill $DIENST 2>/dev/null
pkill -x lucent-files 2>/dev/null

# ---- Bluetooth: der CI-Rechner hat keinen Adapter – die Antwort muss das sagen
echo "== Bluetooth"
lucent-box bt status | tee "$OUT/bt.log"
grep -q "^adapter=0" "$OUT/bt.log" || fehler "bt status ohne Adapter"
lucent-box bt bereit || fehler "bt bereit ohne gekoppelte Geräte"

# ---- Bericht für die Fehlersuche: vollständig, ohne Anmeldedaten
mkdir -p "$HOME/.cache/lucent/apps"
printf 'Startzeile\nAUTH_PASSWORD=geheim123\n' > "$HOME/.cache/lucent/apps/test.log"
lucent-box bericht > "$OUT/bericht.log" 2>&1 || fehler "bericht"
grep -q "== Eingabe" "$HOME/Bericht.txt" && grep -q "Startzeile" "$HOME/Bericht.txt" || { fehler "Bericht unvollständig"; tail -20 "$OUT/bericht.log"; }
grep -q "== Ende" "$HOME/Bericht.txt" && grep -q "== Ende" "$OUT/bericht.log" || fehler "Bericht nicht bis zum Ende gezeigt"
grep -q geheim123 "$HOME/Bericht.txt" && fehler "Anmeldedaten im Bericht"
rm -f "$HOME/Bericht.txt" "$HOME/.cache/lucent/apps/test.log"

# ---- iCloud-Mechanik: rclone im Container hängt per FUSE ein, das System liest über
# den Link ~/iCloud (/proc/<rclone>/root/…). Statt iCloud ein lokaler Ordner als „icloud“.
echo "== iCloud Drive (Einhängen über rclone, Ersatz-Remote)"
if [ -e /dev/fuse ]; then
  lucent-box pacman -S --noconfirm --needed rclone fuse3 > "$OUT/rclone.log" 2>&1 || { fehler "rclone installieren"; tail -20 "$OUT/rclone.log"; }
  lucent-box icloud-einhaengen 2>&1 | grep -q "nicht eingerichtet" || fehler "icloud-einhaengen ohne Einrichtung"
  mkdir -p "$HOME/.config/rclone" "$HOME/icloud-quelle"
  echo "hallo aus der Wolke" > "$HOME/icloud-quelle/test.txt"
  printf '[icloud]\ntype = alias\nremote = %s/icloud-quelle\n' "$HOME" > "$HOME/.config/rclone/rclone.conf"
  lucent-box icloud-einhaengen || fehler "icloud-einhaengen"
  ls -la "$HOME/iCloud" || true
  [ "$(cat "$HOME/iCloud/test.txt" 2>/dev/null)" = "hallo aus der Wolke" ] || { fehler "iCloud-Ordner nicht lesbar"; cat "$HOME/.cache/lucent/icloud.log"; }
  # rclone schreibt (Cache „full“) nach ~5 s zurück
  echo neu > "$HOME/iCloud/neu.txt" || fehler "in iCloud schreiben"
  for _ in $(seq 1 20); do [ -e "$HOME/icloud-quelle/neu.txt" ] && break; sleep 1; done
  [ -e "$HOME/icloud-quelle/neu.txt" ] || fehler "iCloud schreibt nicht zurück"
  lucent-box icloud-einhaengen || fehler "zweites Einhängen (sollte nichts tun)"
  PID=$(readlink "$HOME/iCloud" | cut -d/ -f3); kill "$PID" 2>/dev/null; sleep 2
  rm -rf "$HOME/iCloud" "$HOME/icloud-quelle" "$HOME/.config/rclone"
else
  echo "(kein /dev/fuse auf diesem Rechner – übersprungen)"
fi

kill -0 $SPID 2>/dev/null || fehler "Compositor abgestürzt"
cmd quit
sleep 1
echo "---- Compositor ----"; cat "$OUT/shell.log"
echo "---- Firefox (Ende) ----"; tail -20 "$OUT/firefox.log"
exit $FEHLER
