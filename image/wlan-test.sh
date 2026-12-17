#!/bin/bash
# WLAN-Test auf dem CI-Rechner: drei simulierte Funkkarten (mac80211_hwsim).
#   wlan0: hostapd, WPA2-Personal „LucentTest“, dazu dnsmasq als DHCP-Server
#   wlan1: hostapd, offenes Netz „LucentOffen“
#   wlan2: in einem eigenen Netzwerk-Namensraum, dort läuft lucent-net als Client
# So gehen alle Pakete wirklich „durch die Luft“ des Simulators.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/out/wlan"
mkdir -p "$OUT"
T=/tmp/lucent-wlan
rm -rf $T; mkdir -p $T/run
FEHLER=0
fehler() { echo "FEHLER: $*" >&2; FEHLER=1; }

NET="$ROOT/userspace/target/x86_64-unknown-linux-musl/release/lucent-net"
[ -x "$NET" ] || { echo "lucent-net fehlt (zuerst bauen)"; exit 1; }

modprobe -r mac80211_hwsim 2>/dev/null
modprobe mac80211_hwsim radios=3 || { echo "kein mac80211_hwsim"; exit 1; }
sleep 1
iw dev | grep Interface
ip netns add sta
PHY=$(cat /sys/class/net/wlan2/phy80211/name)
iw phy "$PHY" set netns name sta
ip netns exec sta ip link set lo up

cat > $T/ap-wpa2.conf <<EOF
interface=wlan0
driver=nl80211
ssid=LucentTest
hw_mode=g
channel=6
wpa=2
wpa_passphrase=lucent-geheim-123
wpa_key_mgmt=WPA-PSK
rsn_pairwise=CCMP
EOF
cat > $T/ap-offen.conf <<EOF
interface=wlan1
driver=nl80211
ssid=LucentOffen
hw_mode=g
channel=11
EOF
hostapd -B -f $OUT/hostapd-wpa2.log $T/ap-wpa2.conf
hostapd -B -f $OUT/hostapd-offen.log $T/ap-offen.conf
ip addr add 192.168.77.1/24 dev wlan0
dnsmasq --interface=wlan0 --bind-interfaces --port=0 --dhcp-range=192.168.77.50,192.168.77.99,1h \
  --dhcp-option=6,192.168.77.1 --pid-file=$T/dnsmasq.pid --log-dhcp --log-facility=$OUT/dnsmasq.log
sleep 2

in_ns() { ip netns exec sta env LUCENT_RUN=$T/run LUCENT_RESOLV=$T/run/resolv.conf LUCENT_WIFI_CONF=$T/wifi.conf LUCENT_NET_ONLY=wlan2 "$@"; }
starte() {
  ip netns exec sta env LUCENT_RUN=$T/run LUCENT_RESOLV=$T/run/resolv.conf LUCENT_WIFI_CONF=$T/wifi.conf LUCENT_NET_ONLY=wlan2 \
    "$NET" >> $OUT/lucent-net.log 2>&1 &
  NPID=$!
}
stoppe() { pkill -x lucent-net; sleep 1; pgrep -x lucent-net && fehler "lucent-net läuft noch"; }
warte() { # warte BEDINGUNG SEKUNDEN
  for i in $(seq 1 "$2"); do eval "$1" && return 0; sleep 1; done; return 1; }

echo "== Suchen"
starte
warte 'grep -q LucentOffen $T/run/wifi 2>/dev/null && grep -q LucentTest $T/run/wifi' 20 || fehler "Netze nicht gefunden"
cat $T/run/wifi
grep -q $'wpa2\t0\tLucentTest' $T/run/wifi || fehler "LucentTest nicht als WPA2 erkannt"
grep -q $'offen\t0\tLucentOffen' $T/run/wifi || fehler "LucentOffen nicht als offen erkannt"

echo "== Falsches Passwort"
in_ns "$NET" wlan verbinden LucentTest falsches-passwort
warte 'grep -q "^error=" $T/run/wifi' 25 || fehler "falsches Passwort nicht erkannt"
grep '^error=\|^state=' $T/run/wifi
[ -s $T/wifi.conf ] && fehler "falsches Passwort wurde gespeichert"

echo "== Richtiges Passwort"
in_ns "$NET" wlan verbinden LucentTest lucent-geheim-123
warte 'grep -q "^state=up" $T/run/net 2>/dev/null' 30 || fehler "keine Verbindung mit LucentTest"
cat $T/run/net
grep -q '^kind=wifi' $T/run/net || fehler "Status nennt kein WLAN"
grep -q '^ip=192.168.77.' $T/run/net || fehler "keine Adresse per DHCP"
in_ns ping -c 3 -W 2 192.168.77.1 && echo "Ping über WLAN: ok" || fehler "Ping zum Zugangspunkt geht nicht"
stat -c '%a %n' $T/wifi.conf
[ "$(stat -c %a $T/wifi.conf)" = 600 ] || fehler "wifi.conf ist nicht nur für root lesbar"
grep -q "$(printf LucentTest | xxd -p)" $T/wifi.conf || fehler "Netz nicht gespeichert"
grep -c . $T/wifi.conf

echo "== Neustart: gespeichertes Netz automatisch"
stoppe
echo "-- Neustart --" >> $OUT/lucent-net.log
in_ns ip addr flush dev wlan2
rm -f $T/run/net $T/run/wifi
starte
warte 'grep -q "^state=up" $T/run/net 2>/dev/null' 30 && echo "automatisch verbunden: ok" || fehler "nach Neustart nicht automatisch verbunden"
in_ns ping -c 2 -W 2 192.168.77.1 > /dev/null || fehler "Ping nach Neustart"

# Einstellungen (Seite Netzwerk) mit dem echten Zustand zeichnen
if [ -x "$ROOT/userspace/target/release/lucent-settings" ] && [ -d "$ROOT/work/fonts" ]; then
  LUCENT_RUN=$T/run HOME=$T "$ROOT/userspace/target/release/lucent-settings" --preview $OUT/einstellungen-wlan.png network "$ROOT/work/fonts" \
    && echo "Bild: einstellungen-wlan.png"
fi

echo "== Offenes Netz"
in_ns "$NET" wlan verbinden LucentOffen
warte 'grep -q "^ssid=LucentOffen" $T/run/wifi && grep -q "^state=connected" $T/run/wifi' 20 && echo "offenes Netz: ok" || fehler "offenes Netz nicht verbunden"
grep '^state=\|^ssid=' $T/run/wifi

echo "== Trennen und Vergessen"
in_ns "$NET" wlan trennen
warte 'grep -q "^state=disconnected" $T/run/wifi' 10 || fehler "Trennen geht nicht"
in_ns "$NET" wlan vergessen LucentTest
sleep 1
grep -q "$(printf LucentTest | xxd -p)" $T/wifi.conf && fehler "Vergessen geht nicht"

stoppe
echo "---- lucent-net ----"; cat $OUT/lucent-net.log
echo "---- hostapd (WPA2) ----"; tail -25 $OUT/hostapd-wpa2.log
echo "---- dnsmasq ----"; tail -8 $OUT/dnsmasq.log
pkill hostapd; kill "$(cat $T/dnsmasq.pid)" 2>/dev/null
exit $FEHLER
