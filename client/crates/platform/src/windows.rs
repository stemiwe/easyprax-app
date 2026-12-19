//! Disk encryption check on Windows (BitLocker / Geräteverschlüsselung): pure script text, parsing and decision.
//!
//! Everything here works on strings, so it compiles and is tested on every target. `lib.rs` runs the script
//! with Windows PowerShell (no admin rights, no console window) and hands its output to [`evaluate`].
//!
//! The state of a drive comes from the shell property `System.Volume.BitLockerProtection`, the same value
//! Explorer uses for the lock on a drive icon; unlike `manage-bde` it can be read without admin rights.
//! Only `1` counts as encrypted; a value this code does not know makes the whole check "not supported".

use crate::disk::{DiskReport, Finding, FindingKind};

/// What the script found, plus what the caller knows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowsInputs {
    /// stdout of [`script`].
    pub output: String,
    /// `%SystemDrive%`, e.g. `C:`.
    pub system_drive: String,
    /// Absolute path of the app data directory.
    pub data_dir: String,
}

/// BitLocker state of one drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    /// Fully encrypted, protection on.
    On,
    /// Not encrypted.
    Off,
    /// Encrypting, decrypting or suspended: data (or the key) is still readable on the disk.
    Partial,
    /// No value, or one this code does not know.
    Unknown,
}

/// Meaning of `System.Volume.BitLockerProtection`.
pub fn protection(value: &str) -> Protection {
    match value.trim() {
        "1" => Protection::On,
        "2" => Protection::Off,
        "3" | "4" | "5" => Protection::Partial, // encrypting, decrypting, suspended
        _ => Protection::Unknown,               // 0, 6 (locked), 7+, empty, anything else
    }
}

/// Drive of a Windows path as `X:` (upper case): `C:\Users\…`, `\\?\C:\…`, `\??\D:\pagefile.sys`.
/// `None` for UNC paths and anything else without a drive letter.
pub fn drive_of(path: &str) -> Option<String> {
    let p = path.trim();
    let p = p.strip_prefix(r"\\?\").or_else(|| p.strip_prefix(r"\??\")).unwrap_or(p);
    let mut chars = p.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    if chars.next() != Some(':') {
        return None;
    }
    match chars.next() {
        None | Some('\\') | Some('/') => Some(format!("{}:", letter.to_ascii_uppercase())),
        Some(_) => None,
    }
}

/// The PowerShell script, one line, without double quotes (so it survives being passed as one argument).
/// `drives` are checked in any case; the drives of the page files are added by the script itself.
/// Returns `None` when a drive is not of the form `X:` (nothing else may reach the script text).
///
/// Output, one item per line: `drive|C:|1`, `pagefile|\??\C:\pagefile.sys`, `hibernate|1`, at the end `done`.
pub fn script(drives: &[String]) -> Option<String> {
    let mut list = Vec::new();
    for d in drives {
        let b = d.as_bytes();
        if b.len() != 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
            return None;
        }
        list.push(format!("'{}'", d.to_ascii_uppercase()));
    }
    if list.is_empty() {
        return None;
    }
    Some(
        [
            "$ErrorActionPreference = 'Stop'",
            r"$mm = Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management'",
            "$pf = @($mm.ExistingPageFiles | Where-Object { $_ })",
            r"$pw = Get-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Control\Power'",
            "$sh = New-Object -ComObject Shell.Application",
            &format!("$drives = @({})", list.join(",")),
            "foreach ($p in $pf) { if ($p -match '([A-Za-z]:)') { $drives += $Matches[1].ToUpper() } }",
            r"foreach ($d in ($drives | Select-Object -Unique)) { $v = $sh.NameSpace($d + '\').Self.ExtendedProperty('System.Volume.BitLockerProtection'); 'drive|' + $d + '|' + $v }",
            "foreach ($p in $pf) { 'pagefile|' + $p }",
            "'hibernate|' + $pw.HibernateEnabled",
            "'done'",
        ]
        .join("; "),
    )
}

/// Parsed script output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    /// (`X:`, raw property value)
    pub drives: Vec<(String, String)>,
    pub pagefiles: Vec<String>,
    /// `HibernateEnabled` as printed (`1`, `0` or empty when the value is missing).
    pub hibernate: String,
}

/// `None` unless the script ran to its end (`done` as last line).
pub fn parse(output: &str) -> Option<Parsed> {
    let lines: Vec<&str> = output.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.last() != Some(&"done") {
        return None;
    }
    let mut parsed = Parsed::default();
    for line in &lines[..lines.len() - 1] {
        let (key, rest) = line.split_once('|')?;
        match key {
            "drive" => {
                let (drive, value) = rest.split_once('|')?;
                parsed.drives.push((drive_of(drive)?, value.trim().to_string()));
            }
            "pagefile" => parsed.pagefiles.push(rest.trim().to_string()),
            "hibernate" => parsed.hibernate = rest.trim().to_string(),
            _ => return None,
        }
    }
    Some(parsed)
}

/// The whole check on given inputs. Never panics. `supported` is only true when every state was determined.
pub fn evaluate(inputs: &WindowsInputs) -> DiskReport {
    let Some(parsed) = parse(&inputs.output) else { return DiskReport::default() };
    let state = |drive: &str| {
        parsed.drives.iter().find(|(d, _)| d == drive).map(|(_, v)| protection(v)).unwrap_or(Protection::Unknown)
    };
    let mut supported = true;
    let mut findings: Vec<Finding> = Vec::new();

    // System drive: Windows, the user profile, by default also page file and hibernation file.
    let system = drive_of(&inputs.system_drive);
    let system_state = system.as_deref().map(state).unwrap_or(Protection::Unknown);
    match (&system, system_state) {
        (Some(drive), Protection::Off) => findings.push(Finding {
            kind: FindingKind::Root,
            device: drive.clone(),
            detail: format!("Das Systemlaufwerk ({drive}) ist nicht mit BitLocker bzw. der Geräteverschlüsselung verschlüsselt."),
        }),
        (Some(drive), Protection::Partial) => findings.push(Finding {
            kind: FindingKind::Root,
            device: drive.clone(),
            detail: format!("Die BitLocker-Verschlüsselung des Systemlaufwerks ({drive}) ist nicht aktiv: angehalten oder noch nicht abgeschlossen."),
        }),
        (Some(_), Protection::On) => {}
        _ => supported = false,
    }

    // The drive with the app data, when it is another one.
    match drive_of(&inputs.data_dir) {
        None => supported = false, // network share or a path we cannot place
        Some(drive) if Some(&drive) == system.as_ref() => {}
        Some(drive) => match state(&drive) {
            Protection::On => {}
            Protection::Unknown => supported = false,
            Protection::Off => findings.push(Finding {
                kind: FindingKind::Data,
                detail: format!("Das Laufwerk mit den easyPrax-Daten ({drive}) ist nicht mit BitLocker verschlüsselt."),
                device: drive,
            }),
            Protection::Partial => findings.push(Finding {
                kind: FindingKind::Data,
                detail: format!("Die BitLocker-Verschlüsselung des Laufwerks mit den easyPrax-Daten ({drive}) ist nicht aktiv: angehalten oder noch nicht abgeschlossen."),
                device: drive,
            }),
        },
    }

    // Page files: parts of the memory end up there. One finding at most (the UI lists one per kind).
    let mut plain_pagefile: Option<String> = None;
    for pagefile in &parsed.pagefiles {
        match drive_of(pagefile).as_deref().map(state) {
            Some(Protection::On) => {}
            Some(Protection::Off) | Some(Protection::Partial) => {
                plain_pagefile.get_or_insert_with(|| pagefile.trim_start_matches(r"\??\").to_string());
            }
            _ => supported = false,
        }
    }
    if let Some(path) = plain_pagefile {
        findings.push(Finding {
            kind: FindingKind::Swap,
            detail: format!("Die Auslagerungsdatei ({path}) liegt auf einem Laufwerk, das nicht mit BitLocker verschlüsselt ist."),
            device: path,
        });
    }

    // Hibernation (also behind "Schnellstart") writes the memory to hiberfil.sys on the system drive.
    match (parsed.hibernate.as_str(), &system, system_state) {
        ("0", _, _) | (_, _, Protection::On) => {}
        ("1", Some(drive), Protection::Off | Protection::Partial) => findings.push(Finding {
            kind: FindingKind::Hibernation,
            device: format!(r"{drive}\hiberfil.sys"),
            detail: format!("Der Ruhezustand würde den Arbeitsspeicher unverschlüsselt auf das Systemlaufwerk ({drive}) schreiben."),
        }),
        _ => supported = false,
    }

    DiskReport { supported, findings }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = r"C:\Users\Anna\AppData\Roaming\at.easyprax.app";

    fn inputs(output: &str, data_dir: &str) -> WindowsInputs {
        WindowsInputs { output: output.into(), system_drive: "C:".into(), data_dir: data_dir.into() }
    }

    fn kinds(r: &DiskReport) -> Vec<FindingKind> {
        r.findings.iter().map(|f| f.kind).collect()
    }

    #[test]
    fn everything_encrypted() {
        let r = evaluate(&inputs("drive|C:|1\r\npagefile|\\??\\C:\\pagefile.sys\r\nhibernate|1\r\ndone\r\n", DATA));
        assert_eq!(r, DiskReport { supported: true, findings: vec![] });
    }

    #[test]
    fn plain_system_drive_flags_root_pagefile_and_hibernation() {
        let r = evaluate(&inputs("drive|C:|2\npagefile|\\??\\C:\\pagefile.sys\nhibernate|1\ndone\n", DATA));
        assert!(r.supported);
        assert_eq!(kinds(&r), vec![FindingKind::Root, FindingKind::Swap, FindingKind::Hibernation]);
        assert_eq!(r.findings[0].device, "C:");
        assert!(r.findings[0].detail.contains("BitLocker"));
        assert_eq!(r.findings[1].device, r"C:\pagefile.sys");
        assert_eq!(r.findings[2].device, r"C:\hiberfil.sys");
    }

    #[test]
    fn hibernation_off_and_no_pagefile() {
        let r = evaluate(&inputs("drive|C:|2\nhibernate|0\ndone\n", DATA));
        assert!(r.supported);
        assert_eq!(kinds(&r), vec![FindingKind::Root]);
    }

    #[test]
    fn suspended_or_unfinished_encryption_is_a_finding() {
        for value in ["3", "4", "5"] {
            let r = evaluate(&inputs(&format!("drive|C:|{value}\nhibernate|0\ndone\n"), DATA));
            assert!(r.supported);
            assert_eq!(kinds(&r), vec![FindingKind::Root], "value {value}");
            assert!(r.findings[0].detail.contains("nicht aktiv"));
        }
    }

    #[test]
    fn data_and_pagefile_on_other_drives() {
        let out = "drive|C:|1\ndrive|D:|2\ndrive|E:|2\npagefile|\\??\\E:\\pagefile.sys\npagefile|\\??\\C:\\pagefile.sys\nhibernate|1\ndone\n";
        let r = evaluate(&inputs(out, r"D:\Praxis\easyprax"));
        assert!(r.supported);
        assert_eq!(kinds(&r), vec![FindingKind::Data, FindingKind::Swap]);
        assert_eq!(r.findings[0].device, "D:");
        assert_eq!(r.findings[1].device, r"E:\pagefile.sys");
        // encrypted data drive: nothing
        let r = evaluate(&inputs(&out.replace("D:|2", "D:|1").replace("E:|2", "E:|1"), r"\\?\D:\Praxis"));
        assert_eq!(r, DiskReport { supported: true, findings: vec![] });
    }

    #[test]
    fn two_plain_pagefiles_give_one_finding() {
        let out = "drive|C:|2\ndrive|D:|2\npagefile|\\??\\C:\\pagefile.sys\npagefile|\\??\\D:\\pagefile.sys\nhibernate|0\ndone\n";
        let r = evaluate(&inputs(out, DATA));
        assert_eq!(kinds(&r), vec![FindingKind::Root, FindingKind::Swap]);
    }

    #[test]
    fn doubt_is_never_encrypted() {
        // unknown values, missing value, missing drive line, script cut short, garbage, error text
        for out in [
            "drive|C:|0\nhibernate|0\ndone\n",
            "drive|C:|6\nhibernate|0\ndone\n",
            "drive|C:|8\nhibernate|0\ndone\n",
            "drive|C:|\nhibernate|0\ndone\n",
            "drive|C:|On\nhibernate|0\ndone\n",
            "drive|D:|1\nhibernate|0\ndone\n",
            "hibernate|0\ndone\n",
            "drive|C:|1\nhibernate|0\n",
            "drive|C:|1\nwhatever\ndone\n",
            "drive|C:|1\nfoo|bar\ndone\n",
            "drive|1\ndone\n",
            "",
            "done",
            "New-Object : Retrieving the COM class factory failed\n",
        ] {
            let r = evaluate(&inputs(out, DATA));
            assert!(!r.supported, "{out:?}");
            assert!(r.findings.is_empty(), "{out:?}");
        }
        // hibernation state missing, pagefile on a drive without state, data dir on a share or relative
        assert!(evaluate(&inputs("drive|C:|1\nhibernate|\ndone\n", DATA)).supported); // encrypted drive: state irrelevant
        assert!(!evaluate(&inputs("drive|C:|2\nhibernate|\ndone\n", DATA)).supported);
        assert!(!evaluate(&inputs("drive|C:|1\npagefile|\\??\\E:\\pagefile.sys\nhibernate|0\ndone\n", DATA)).supported);
        assert!(!evaluate(&inputs("drive|C:|1\npagefile|?\nhibernate|0\ndone\n", DATA)).supported);
        assert!(!evaluate(&inputs("drive|C:|1\nhibernate|0\ndone\n", r"\\server\share\easyprax")).supported);
        assert!(!evaluate(&inputs("drive|C:|1\nhibernate|0\ndone\n", "easyprax")).supported);
        assert!(!evaluate(&inputs("drive|C:|1\nhibernate|0\ndone\n", r"D:\x")).supported);
        // no system drive known
        let mut i = inputs("drive|C:|1\nhibernate|0\ndone\n", DATA);
        i.system_drive = String::new();
        assert!(!evaluate(&i).supported);
    }

    #[test]
    fn what_was_found_stays_when_something_else_is_unknown() {
        let r = evaluate(&inputs("drive|C:|2\ndrive|D:|7\nhibernate|0\ndone\n", r"D:\x"));
        assert!(!r.supported);
        assert_eq!(kinds(&r), vec![FindingKind::Root]);
    }

    #[test]
    fn drives() {
        assert_eq!(drive_of(r"c:\Users").as_deref(), Some("C:"));
        assert_eq!(drive_of("D:").as_deref(), Some("D:"));
        assert_eq!(drive_of("d:/x").as_deref(), Some("D:"));
        assert_eq!(drive_of(r"\\?\E:\x").as_deref(), Some("E:"));
        assert_eq!(drive_of(r"\??\C:\pagefile.sys").as_deref(), Some("C:"));
        for bad in ["", "C", ":", r"\\server\share", r"\\?\UNC\server\share", "/home/anna", "1:\\x", "C:x", "ä:\\"] {
            assert_eq!(drive_of(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn script_takes_only_drive_letters() {
        let s = script(&["c:".into(), "D:".into()]).unwrap();
        assert!(s.contains("$drives = @('C:','D:')"));
        assert!(!s.contains('"') && !s.contains('\n'));
        assert!(s.ends_with("'done'"));
        assert_eq!(script(&[]), None);
        for bad in ["C:'; calc; '", "C", "C:\\", "", "1:"] {
            assert_eq!(script(&[bad.to_string()]), None, "{bad:?}");
        }
    }
}
