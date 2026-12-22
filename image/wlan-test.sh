#!/bin/bash
# WLAN-Test auf dem CI-Rechner: drei simulierte Funkkarten (mac80211_hwsim).
#   wlan0: hostapd, WPA2-Personal „LucentTest“, dazu dnsmasq als DHCP-Server
#   wlan1: hostapd, offenes Netz „LucentOffen“
#   wlan3: hostapd, WPA3-Personal (SAE, PMF verlangt) „LucentWPA3“, eigener DHCP-Server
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
modprobe mac80211_hwsim radios=5 || { echo "kein mac80211_hwsim"; exit 1; }
# Land setzen, bevor jemand funkt: ohne Land erlaubt Linux auf 5 GHz keinen Zugangspunkt
iw reg reload; iw reg set DE
for i in $(seq 1 50); do iw reg get | grep -q 'country DE' && break; sleep 0.2; done
iw reg get | head -12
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
cat > $T/ap-wpa3.conf <<EOF
interface=wlan3
driver=nl80211
ssid=LucentWPA3
hw_mode=g
channel=1
wpa=2
wpa_key_mgmt=SAE
sae_password=lucent-wpa3-geheim
sae_pwe=0
ieee80211w=2
rsn_pairwise=CCMP
EOF
hostapd -B -f $OUT/hostapd-wpa3.log $T/ap-wpa3.conf
ip addr add 192.168.78.1/24 dev wlan3
dnsmasq --interface=wlan3 --bind-interfaces --port=0 --dhcp-range=192.168.78.50,192.168.78.99,1h \
  --pid-file=$T/dnsmasq3.pid --log-dhcp --log-facility=$OUT/dnsmasq3.log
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
warte 'grep -q LucentWPA3 $T/run/wifi' 15
grep -q $'wpa3\t0\tLucentWPA3' $T/run/wifi || fehler "LucentWPA3 nicht als WPA3 erkannt"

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

echo "== WPA3: falsches Passwort"
in_ns "$NET" wlan verbinden LucentWPA3 auch-falsch-123
warte 'grep -q "^error=" $T/run/wifi' 25 && grep '^error=' $T/run/wifi || fehler "WPA3: falsches Passwort nicht erkannt"
grep -q "$(printf LucentWPA3 | xxd -p)" $T/wifi.conf && fehler "WPA3: falsches Passwort gespeichert"

echo "== WPA3: richtiges Passwort"
in_ns "$NET" wlan verbinden LucentWPA3 lucent-wpa3-geheim
warte 'grep -q "^ip=192.168.78." $T/run/net 2>/dev/null' 40 && echo "WPA3 verbunden: ok" || fehler "keine Verbindung mit LucentWPA3"
grep '^state=\|^ssid=\|^error=' $T/run/wifi
in_ns ping -c 3 -W 2 192.168.78.1 && echo "Ping über WPA3: ok" || fehler "Ping über WPA3 geht nicht"
grep -q "$(printf LucentWPA3 | xxd -p)" $T/wifi.conf || fehler "WPA3-Netz nicht gespeichert"

echo "== Trennen und Vergessen"
in_ns "$NET" wlan trennen
warte 'grep -q "^state=disconnected" $T/run/wifi' 10 || fehler "Trennen geht nicht"
in_ns "$NET" wlan vergessen LucentTest
sleep 1
grep -q "$(printf LucentTest | xxd -p)" $T/wifi.conf && fehler "Vergessen geht nicht"

echo "== Zwei Bänder: 5 GHz geht vor, 2,4 GHz springt ein"
cat > $T/ap-5ghz.conf <<EOF
interface=wlan4
ctrl_interface=$T/hostapd5
driver=nl80211
ssid=LucentTest
hw_mode=a
channel=36
ieee80211n=1
wpa=2
wpa_passphrase=lucent-geheim-123
wpa_key_mgmt=WPA-PSK
rsn_pairwise=CCMP
EOF
ip addr add 192.168.79.1/24 dev wlan4
hostapd -B -P $T/hostapd5.pid -f $OUT/hostapd-5ghz.log $T/ap-5ghz.conf || fehler "5-GHz-Zugangspunkt startet nicht"
dnsmasq --interface=wlan4 --bind-interfaces --port=0 --dhcp-range=192.168.79.50,192.168.79.99,1h --pid-file=$T/dnsmasq5.pid
warte 'iw dev wlan4 info | grep -q "channel 36"' 70 || { fehler "5 GHz funkt nicht"; cat $OUT/hostapd-5ghz.log; iw reg get; iw phy "$(cat /sys/class/net/wlan4/phy80211/name)" info | grep "MHz \["; }
# Wie nach dem Einschalten: nur dieses Netz ist gespeichert, LucentOS sucht frisch
in_ns "$NET" wlan verbinden LucentTest lucent-geheim-123
warte 'grep -q "^ssid=LucentTest" $T/run/wifi && grep -q "^state=connected" $T/run/wifi' 30 || fehler "LucentTest lässt sich nicht speichern"
in_ns "$NET" wlan vergessen LucentOffen; in_ns "$NET" wlan vergessen LucentWPA3
# Der Dienst holt gerade noch Adresse und Uhrzeit und liest die Befehle erst danach
warte '! grep -q "$(printf LucentOffen | xxd -p)\|$(printf LucentWPA3 | xxd -p)" $T/wifi.conf' 60 || fehler "andere Netze nicht vergessen"
grep -q "$(printf LucentTest | xxd -p)" $T/wifi.conf || fehler "LucentTest nicht gespeichert"
stoppe; echo "-- Neustart mit 5 GHz --" >> $OUT/lucent-net.log
in_ns ip addr flush dev wlan2; rm -f $T/run/net $T/run/wifi; starte
warte 'grep -q "^freq=5180" $T/run/wifi && grep -q "^state=connected" $T/run/wifi' 40 && echo "5 GHz gewählt: ok" || fehler "5 GHz nicht bevorzugt"
warte 'grep -q "^ip=192.168.79." $T/run/net 2>/dev/null' 20 || fehler "keine Adresse über 5 GHz"
in_ns ping -c 2 -W 2 -I wlan2 192.168.79.1 > /dev/null && grep -q "^freq=5180" $T/run/wifi && echo "Ping über 5 GHz: ok" || fehler "Ping über 5 GHz"
echo "== Ein einzelner Abbruch: auf 5 GHz bleiben"
grep -q "^drops=0" $T/run/wifi || fehler "Abbrüche stehen nicht auf 0"
hostapd_cli -p $T/hostapd5 -i wlan4 deauthenticate ff:ff:ff:ff:ff:ff || fehler "Abbruch lässt sich nicht auslösen"
warte 'grep -q "^drops=1" $T/run/wifi && grep -q "^state=connected" $T/run/wifi' 30 || fehler "nach einem Abbruch nicht wieder verbunden"
grep -q "^freq=5180" $T/run/wifi && echo "bleibt auf 5 GHz: ok" || { fehler "nach einem Abbruch nicht mehr auf 5 GHz"; cat $T/run/wifi; }
in_ns iw dev wlan2 get power_save | tee $OUT/stromsparen.txt
grep -q "off" $OUT/stromsparen.txt || fehler "Stromsparen ist an"
in_ns "$NET" wlan info | tee $OUT/info.txt
grep -q "^Land: DE" $OUT/info.txt && grep -q "^Senden: .*Mbit/s" $OUT/info.txt && echo "Funkdaten: ok" || fehler "Funkdaten fehlen"
grep -q "Land setzen" $OUT/lucent-net.log && fehler "Land lässt sich nicht setzen"

echo "== Zugangspunkt fällt aus"
kill "$(cat $T/hostapd5.pid)"
warte 'grep -q "^freq=2437" $T/run/wifi && grep -q "^state=connected" $T/run/wifi' 60 && echo "Rückfall auf 2,4 GHz: ok" || fehler "kein Rückfall auf 2,4 GHz"
warte 'grep -q "^ip=192.168.77." $T/run/net' 30 || fehler "keine Adresse nach dem Rückfall"
cat $T/run/wifi

echo "== 5 GHz ist wieder da: zurück auf das schnelle Band"
hostapd -B -P $T/hostapd5.pid -f $OUT/hostapd-5ghz.log $T/ap-5ghz.conf || fehler "5-GHz-Zugangspunkt startet nicht wieder"
warte 'grep -q "^freq=5180" $T/run/wifi && grep -q "^state=connected" $T/run/wifi' 170 && echo "zurück auf 5 GHz: ok" || fehler "bleibt auf 2,4 GHz hängen"
warte 'grep -q "^ip=192.168.79." $T/run/net' 30 || fehler "keine Adresse nach der Rückkehr"
in_ns ping -c 2 -W 2 -I wlan2 192.168.79.1 > /dev/null || fehler "Ping nach der Rückkehr"

echo "== 5 GHz weist uns ab (anderes Passwort): 2,4 GHz muss trotzdem gleich stehen"
stoppe; echo "-- 5 GHz mit anderem Passwort --" >> $OUT/lucent-net.log
kill "$(cat $T/hostapd5.pid)"; sleep 1
sed 's/^wpa_passphrase=.*/wpa_passphrase=ganz-anderes-5g/' $T/ap-5ghz.conf > $T/ap-5ghz-anders.conf
grep -q ganz-anderes $T/ap-5ghz-anders.conf || fehler "5-GHz-Passwort nicht geändert"
hostapd -B -P $T/hostapd5.pid -f $OUT/hostapd-5ghz.log $T/ap-5ghz-anders.conf || fehler "5-GHz-Zugangspunkt startet nicht mit anderem Passwort"
warte 'iw dev wlan4 info | grep -q "channel 36"' 70 || fehler "5 GHz funkt nicht (anderes Passwort)"
in_ns ip addr flush dev wlan2; rm -f $T/run/net $T/run/wifi; starte
warte 'grep -q "^freq=2437" $T/run/wifi 2>/dev/null && grep -q "^state=connected" $T/run/wifi' 40 && echo "2,4 GHz trotz Absage: ok" || fehler "ohne 5 GHz gar keine Verbindung"
warte 'grep -q "^hint=.*lehnt das Passwort auf 5 GHz ab" $T/run/wifi' 60 && echo "Grund genannt: ok" || fehler "Grund für 2,4 GHz fehlt"
warte 'grep -q "^state=connected" $T/run/wifi && grep -q "^ip=192.168.77." $T/run/net' 40 || fehler "keine Adresse über 2,4 GHz"
cat $T/run/wifi
kill "$(cat $T/dnsmasq5.pid)" 2>/dev/null

stoppe
echo "---- lucent-net ----"; cat $OUT/lucent-net.log
echo "---- hostapd (WPA2) ----"; tail -25 $OUT/hostapd-wpa2.log
echo "---- hostapd (WPA3) ----"; tail -40 $OUT/hostapd-wpa3.log
echo "---- dnsmasq ----"; tail -8 $OUT/dnsmasq.log
pkill hostapd; kill "$(cat $T/dnsmasq.pid)" "$(cat $T/dnsmasq3.pid)" 2>/dev/null
exit $FEHLER
