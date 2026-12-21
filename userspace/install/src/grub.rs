//! Startmenü (GRUB) auf der EFI-Partition.
//!
//! GRUB lädt nur, was auch die Firmware laden würde: den Kernel als EFI-Datei, mit denselben
//! Angaben. Der alte Starteintrag „LucentOS“ bleibt gleich dahinter und \EFI\BOOT behält den
//! Kernel – lässt sich GRUB nicht laden, startet das System wie früher. Updates laufen weiter
//! über BootNext, also am Menü vorbei: schlägt eins fehl, zeigt der nächste Start wieder das
//! Menü mit der bisherigen Fassung.

use crate::efi;
use std::path::Path;

/// GRUB, Bilder und Schriften aus dem System (von image/build.sh)
const SOURCE: &str = "/usr/share/lucent/grub";
/// Name im BIOS-Startmenü
const DESC: &str = "VitreOS";
const MAIN: &str = "LucentOS";
/// Vom Benutzer abgeschaltet
const OFF: &str = "/data/system/ohne-startmenue";

/// EFI-Partition: Nummer, Start, Größe, GUID
pub struct Esp {
    pub num: u32,
    pub start: u64,
    pub size: u64,
    pub guid: [u8; 16],
}

pub fn wanted() -> bool {
    Path::new(SOURCE).join("grubx64.efi").exists() && !Path::new(OFF).exists()
}

/// Menü für diese Datenpartition
fn config(data: &str) -> String {
    let args = if data.is_empty() { String::new() } else { format!(" lucent.data={data}") };
    format!(
        r#"# VitreOS-Startmenü, wird bei jedem Update neu geschrieben
set default=0
set timeout=5
loadfont $prefix/schrift22.pf2
loadfont $prefix/schrift16.pf2
# „auto“ allein endet bei manchen BIOS in 800x600
set gfxmode=1920x1080,1280x1024,1280x800,1024x768,auto
if terminal_output gfxterm; then
  set theme=$prefix/theme.txt
fi
set sys=$root
menuentry "VitreOS" --class vitreos {{
  chainloader ($sys)/EFI/LucentOS/lucent.efi{args}
}}
if [ -f ($sys)/EFI/LucentOS/lucent-alt.efi ]; then
  menuentry "VitreOS, vorherige Version" --class vorher {{
    chainloader ($sys)/EFI/LucentOS/lucent-alt.efi{args}
  }}
fi
search --no-floppy --file --set=win /EFI/Microsoft/Boot/bootmgfw.efi
if [ -n "$win" ]; then
  menuentry "Windows" --class windows {{
    set root=$win
    chainloader /EFI/Microsoft/Boot/bootmgfw.efi
  }}
fi
if fwsetup --is-supported; then
  menuentry "BIOS-Einstellungen" --class bios {{
    fwsetup
  }}
fi
menuentry "Neu starten" --class neustart {{
  reboot
}}
menuentry "Ausschalten" --class aus {{
  halt
}}
"#
    )
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let dest = to.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else if std::fs::read(&dest).ok() != Some(std::fs::read(e.path())?) {
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

/// Dateien auf die eingehängte EFI-Partition `dir` legen
pub fn files(dir: &str, data: &str) -> Result<(), String> {
    let base = Path::new(dir).join("EFI/LucentOS");
    let put = || -> std::io::Result<()> {
        copy_tree(Path::new(SOURCE), &base.join("grub"))?;
        std::fs::write(base.join("grub/grub.cfg"), config(data))?;
        // Zuletzt, erst dann ist das Menü vollständig
        std::fs::rename(base.join("grub/grubx64.efi"), base.join("grubx64.efi"))
    };
    put().map_err(|e| format!("Startmenü: {e}"))
}

/// Eintrag der Firmware: neu direkt vor den bisherigen, ein vorhandener behält seinen Platz
pub fn entry(esp: &Esp) -> Result<u16, String> {
    let opt = efi::load_option(DESC, esp.num, esp.start, esp.size, &esp.guid, "\\EFI\\LucentOS\\grubx64.efi", "");
    efi::entry_before(&opt, DESC, MAIN)
}

/// Ist das System auf dieser Platte eingerichtet (und nicht nur vom USB-Stick gestartet)?
pub fn installed() -> bool {
    efi::has_entry(MAIN)
}

pub fn remember(on: bool) -> Result<(), String> {
    if on {
        let _ = std::fs::remove_file(OFF);
        return Ok(());
    }
    std::fs::write(OFF, "").map_err(|e| format!("{OFF}: {e}"))?;
    efi::remove_entry(DESC);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menue() {
        let c = config("12345678-9abc-def0-1122-334455667788");
        assert!(c.contains("set timeout=5\n") && c.contains("set default=0\n"));
        assert!(c.contains("lucent.efi lucent.data=12345678-9abc-def0-1122-334455667788\n"));
        assert!(c.contains("lucent-alt.efi lucent.data=12345678-9abc-def0-1122-334455667788\n"));
        assert_eq!(c.matches('{').count(), c.matches('}').count());
        assert_eq!(c.matches("\nif ").count(), c.matches("\nfi\n").count());
        assert!(config("").contains("lucent.efi\n"));
    }
}
