// LucentOS für den Mac – startet die ARM64-Fassung von LucentOS Core in einem Fenster.
//
// Nutzt Apples Virtualization.framework (wie UTM oder Parallels, nur ohne Zusatzsoftware).
// Die virtuelle Platte liegt in ~/Library/Application Support/LucentOS/disk.img und wird
// beim ersten Start aus dem System-Image in der App angelegt. Updates holt LucentOS danach
// selbst (Einstellungen → Über LucentOS), genau wie auf dem PC.

import Cocoa
import Virtualization

let diskSize: UInt64 = 32 << 30  // wächst nur bei Bedarf (APFS legt die Datei dünn an)
let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("LucentOS")
let diskURL = support.appendingPathComponent("disk.img")
let varsURL = support.appendingPathComponent("efi-vars.fd")
let idURL = support.appendingPathComponent("machine-id")
let macURL = support.appendingPathComponent("mac-address")
let logURL = support.appendingPathComponent("konsole.log")

/// Bildschirm der VM in Pixeln: halbe Retina-Auflösung des Fensters × 2 (scharf);
/// LucentOS skaliert bei dieser Höhe von selbst auf 175 %.
let screenPoints = NSSize(width: 1440, height: 900)
let screenPixels = (width: 2880, height: 1800)

func alert(_ title: String, _ text: String, buttons: [String] = ["OK"]) -> NSApplication.ModalResponse {
    let a = NSAlert()
    a.messageText = title
    a.informativeText = text
    for b in buttons { a.addButton(withTitle: b) }
    return a.runModal()
}

/// Das mitgelieferte System-Image (in der App oder in „Downloads“)
func sourceImage() -> URL? {
    var c: [URL] = []
    if let r = Bundle.main.resourceURL { c.append(r.appendingPathComponent("lucentos-core-arm64.img")) }
    c.append(FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Downloads/lucentos-core-arm64.img"))
    return c.first { FileManager.default.fileExists(atPath: $0.path) }
}

/// Virtuelle Platte anlegen: Image kopieren (auf APFS sofort, als Klon) und vergrößern.
/// LucentOS vergrößert seine Datenpartition beim ersten Start auf den ganzen Platz.
func createDisk() throws {
    guard let src = sourceImage() else {
        throw NSError(domain: "LucentOS", code: 1, userInfo: [NSLocalizedDescriptionKey: "Kein System-Image gefunden (lucentos-core-arm64.img)."])
    }
    try FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
    try? FileManager.default.removeItem(at: diskURL)
    try? FileManager.default.removeItem(at: varsURL)
    try FileManager.default.copyItem(at: src, to: diskURL)
    let h = try FileHandle(forWritingTo: diskURL)
    try h.truncate(atOffset: diskSize)
    try h.close()
}

func machineIdentifier() -> VZGenericMachineIdentifier {
    if let d = try? Data(contentsOf: idURL), let id = VZGenericMachineIdentifier(dataRepresentation: d) { return id }
    let id = VZGenericMachineIdentifier()
    try? id.dataRepresentation.write(to: idURL)
    return id
}

func macAddress() -> VZMACAddress {
    if let s = try? String(contentsOf: macURL, encoding: .utf8), let m = VZMACAddress(string: s.trimmingCharacters(in: .whitespacesAndNewlines)) { return m }
    let m = VZMACAddress.randomLocallyAdministered()
    try? m.string.write(to: macURL, atomically: true, encoding: .utf8)
    return m
}

func makeConfiguration() throws -> VZVirtualMachineConfiguration {
    let c = VZVirtualMachineConfiguration()
    let cores = ProcessInfo.processInfo.processorCount
    c.cpuCount = max(VZVirtualMachineConfiguration.minimumAllowedCPUCount, min(cores / 2, 6, VZVirtualMachineConfiguration.maximumAllowedCPUCount))
    let ram = ProcessInfo.processInfo.physicalMemory
    let want: UInt64 = ram >= (16 << 30) ? (6 << 30) : (4 << 30)
    c.memorySize = min(max(want, VZVirtualMachineConfiguration.minimumAllowedMemorySize), VZVirtualMachineConfiguration.maximumAllowedMemorySize)

    let platform = VZGenericPlatformConfiguration()
    platform.machineIdentifier = machineIdentifier()
    c.platform = platform

    let boot = VZEFIBootLoader()
    boot.variableStore = FileManager.default.fileExists(atPath: varsURL.path)
        ? VZEFIVariableStore(url: varsURL)
        : try VZEFIVariableStore(creatingVariableStoreAt: varsURL)
    c.bootLoader = boot

    let disk = try VZDiskImageStorageDeviceAttachment(url: diskURL, readOnly: false, cachingMode: .automatic, synchronizationMode: .fsync)
    c.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]

    let net = VZVirtioNetworkDeviceConfiguration()
    net.attachment = VZNATNetworkDeviceAttachment()
    net.macAddress = macAddress()
    c.networkDevices = [net]

    let gfx = VZVirtioGraphicsDeviceConfiguration()
    gfx.scanouts = [VZVirtioGraphicsScanoutConfiguration(widthInPixels: screenPixels.width, heightInPixels: screenPixels.height)]
    c.graphicsDevices = [gfx]
    c.keyboards = [VZUSBKeyboardConfiguration()]
    c.pointingDevices = [VZUSBScreenCoordinatePointingDeviceConfiguration()]

    let sound = VZVirtioSoundDeviceConfiguration()
    let out = VZVirtioSoundDeviceOutputStreamConfiguration()
    out.sink = VZHostAudioOutputStreamSink()
    sound.streams = [out]
    c.audioDevices = [sound]

    c.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
    c.memoryBalloonDevices = [VZVirtioTraditionalMemoryBalloonDeviceConfiguration()]

    // Konsole (hvc0) in eine Datei – hilft bei der Fehlersuche
    if let att = try? VZFileSerialPortAttachment(url: logURL, append: false) {
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration()
        serial.attachment = att
        c.serialPorts = [serial]
    }
    try c.validate()
    return c
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate, VZVirtualMachineDelegate {
    var window: NSWindow!
    var vm: VZVirtualMachine?
    var view: VZVirtualMachineView!
    var quitting = false

    func applicationDidFinishLaunching(_ n: Notification) {
        buildMenu()
        window = NSWindow(contentRect: NSRect(origin: .zero, size: screenPoints), styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        window.title = "LucentOS"
        window.contentAspectRatio = screenPoints
        window.delegate = self
        window.collectionBehavior = [.fullScreenPrimary]
        window.backgroundColor = .black
        view = VZVirtualMachineView()
        view.capturesSystemKeys = true  // Super-Taste (⌘) und Kürzel gehen an LucentOS
        window.contentView = view
        window.setFrameAutosaveName("LucentOS")
        if !window.setFrameUsingName("LucentOS") { window.center() }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        start()
    }

    func start() {
        if !FileManager.default.fileExists(atPath: diskURL.path) {
            do { try createDisk() } catch {
                _ = alert("LucentOS lässt sich nicht einrichten", error.localizedDescription)
                NSApp.terminate(nil)
                return
            }
        }
        do {
            let vm = VZVirtualMachine(configuration: try makeConfiguration())
            vm.delegate = self
            self.vm = vm
            view.virtualMachine = vm
            vm.start { r in
                if case .failure(let e) = r {
                    _ = alert("LucentOS startet nicht", e.localizedDescription)
                    NSApp.terminate(nil)
                }
            }
            window.makeFirstResponder(view)
        } catch {
            _ = alert("LucentOS startet nicht", error.localizedDescription)
            NSApp.terminate(nil)
        }
    }

    // LucentOS wurde ausgeschaltet (Energie → Ausschalten): App beenden
    // Ausgeschaltet oder neu gestartet? (VZ hält die VM in beiden Fällen an.) lucent-init
    // schreibt „starte neu“ bzw. „fahre herunter“ auf die Konsole.
    func guestDidStop(_ vm: VZVirtualMachine) {
        let log = (try? String(contentsOf: logURL, encoding: .utf8)) ?? ""
        let reboot = log.range(of: "lucent-init: starte neu", options: .backwards)
        let off = log.range(of: "lucent-init: fahre herunter", options: .backwards)
        if let r = reboot, off == nil || off!.lowerBound < r.lowerBound {
            start()
            return
        }
        quitting = true
        NSApp.terminate(nil)
    }

    func virtualMachine(_ vm: VZVirtualMachine, didStopWithError error: Error) {
        _ = alert("LucentOS wurde unerwartet beendet", error.localizedDescription)
        quitting = true
        NSApp.terminate(nil)
    }

    /// Fenster schließen / beenden: erst LucentOS sauber herunterfahren lassen
    func askStop() -> Bool {
        guard let vm = vm, vm.state == .running || vm.state == .paused else { return true }
        let r = alert("LucentOS ausschalten?",
                      "Am besten schaltest du LucentOS über die Leiste aus (Energie → Ausschalten). Sofort ausschalten kann ungespeicherte Änderungen verlieren.",
                      buttons: ["Weiterlaufen lassen", "Sofort ausschalten"])
        if r == .alertSecondButtonReturn {
            vm.stop { _ in
                self.quitting = true
                NSApp.terminate(nil)
            }
        }
        return false
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool { quitting || askStop() }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        quitting || askStop() ? .terminateNow : .terminateCancel
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    // ---- Menü

    func buildMenu() {
        let main = NSMenu()
        let appItem = NSMenuItem()
        main.addItem(appItem)
        let app = NSMenu()
        app.addItem(withTitle: "Über LucentOS", action: #selector(about), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: "Neu starten", action: #selector(restart), keyEquivalent: "")
        app.addItem(withTitle: "Auf Anfang zurücksetzen …", action: #selector(reset), keyEquivalent: "")
        app.addItem(withTitle: "Ordner mit der virtuellen Platte zeigen", action: #selector(showFolder), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: "Ausblenden", action: #selector(NSApplication.hide(_:)), keyEquivalent: "")
        app.addItem(withTitle: "LucentOS beenden", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "")
        appItem.submenu = app
        let winItem = NSMenuItem()
        main.addItem(winItem)
        let win = NSMenu(title: "Fenster")
        win.addItem(withTitle: "Vollbild", action: #selector(NSWindow.toggleFullScreen(_:)), keyEquivalent: "")
        win.addItem(withTitle: "Originalgröße", action: #selector(actualSize), keyEquivalent: "")
        win.addItem(withTitle: "Im Dock ablegen", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "")
        winItem.submenu = win
        NSApp.mainMenu = main
        NSApp.windowsMenu = win
    }

    @objc func about() {
        _ = alert("LucentOS für den Mac",
                  "LucentOS Core (ARM64) in Apples Virtualization.framework.\n\nVirtuelle Platte: ~/Library/Application Support/LucentOS\nTastenkürzel mit ⌘ gehen an LucentOS (⌘ = Super-Taste).\nUpdates: in LucentOS unter Einstellungen → Über LucentOS.")
    }

    @objc func actualSize() {
        var f = window.frame
        let c = window.frameRect(forContentRect: NSRect(origin: .zero, size: screenPoints))
        f.origin.y += f.height - c.height
        f.size = c.size
        window.setFrame(f, display: true, animate: true)
    }

    @objc func showFolder() {
        NSWorkspace.shared.activateFileViewerSelecting([diskURL])
    }

    @objc func restart() {
        guard let vm = vm else { return }
        let r = alert("LucentOS neu starten?", "Das ist wie Strom aus und wieder an – ungespeicherte Änderungen gehen verloren.", buttons: ["Abbrechen", "Neu starten"])
        guard r == .alertSecondButtonReturn else { return }
        vm.stop { _ in self.start() }
    }

    @objc func reset() {
        let r = alert("Auf Anfang zurücksetzen?",
                      "Die virtuelle Platte wird gelöscht und LucentOS neu eingerichtet. Alle Dateien und Einstellungen in LucentOS gehen verloren.",
                      buttons: ["Abbrechen", "Zurücksetzen"])
        guard r == .alertSecondButtonReturn else { return }
        let again = {
            try? FileManager.default.removeItem(at: diskURL)
            try? FileManager.default.removeItem(at: varsURL)
            self.start()
        }
        if let vm = vm, vm.state == .running || vm.state == .paused {
            vm.stop { _ in again() }
        } else {
            again()
        }
    }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
