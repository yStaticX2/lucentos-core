# Kleiner Media-Player für den Test: meldet einen Titel per MPRIS und schreibt Befehle mit
import sys, dbus, dbus.service, dbus.mainloop.glib
from gi.repository import GLib
dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
BUS = dbus.SessionBus(); NAME = dbus.service.BusName("org.mpris.MediaPlayer2.testplayer", BUS)
P = "org.mpris.MediaPlayer2.Player"
class Player(dbus.service.Object):
    playing = True; nr = 1
    def props(self):
        return dbus.Dictionary({"PlaybackStatus": "Playing" if self.playing else "Paused", "Rate": 1.0, "Volume": 0.5,
            "CanGoNext": True, "CanGoPrevious": False, "CanPlay": True, "Position": dbus.Int64(30000000),
            "Metadata": dbus.Dictionary({"mpris:trackid": dbus.ObjectPath("/track/%d" % self.nr), "mpris:length": dbus.Int64(180000000),
                "mpris:artUrl": "file://" + sys.argv[1], "xesam:title": "Testlied %d" % self.nr,
                "xesam:artist": dbus.Array(["Übung"], signature="s"), "xesam:userRating": 0.7}, signature="sv")}, signature="sv")
    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="s", out_signature="a{sv}")
    def GetAll(self, iface): return self.props()
    @dbus.service.signal("org.freedesktop.DBus.Properties", signature="sa{sv}as")
    def PropertiesChanged(self, iface, changed, invalid): pass
    @dbus.service.method(P)
    def PlayPause(self): self.playing = not self.playing; print("PlayPause", flush=True); self.PropertiesChanged(P, self.props(), [])
    @dbus.service.method(P)
    def Next(self): self.nr += 1; print("Next", flush=True); self.PropertiesChanged(P, self.props(), [])
Player(BUS, "/org/mpris/MediaPlayer2")
GLib.MainLoop().run()
