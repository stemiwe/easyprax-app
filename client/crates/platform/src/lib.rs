//! OS-specific checks of easyPrax 2, behind a small portable API.
//!
//! Only one check so far: is the storage the app writes to encrypted (design section 8)? The decision logic
//! is pure and lives in [`disk`] (Linux: LUKS) and [`windows`] (BitLocker); this file gathers the real inputs.
//! Other targets compile and report `supported: false` (Android and iOS always encrypt their storage).

pub mod disk;
pub mod windows;

use std::path::Path;

pub use disk::{DiskInputs, DiskReport, Finding, FindingKind};

/// Checks whether `/`, `/home`, the app data directory, swap and the hibernation target are encrypted.
///
/// Linux: runs `lsblk` and reads a few files under `/proc` and `/sys`; takes a few milliseconds.
/// Windows: asks Windows PowerShell for the BitLocker state of the system drive, the data drive and the
/// drives of the page files (no admin rights, no console window); about a second, kept for a minute.
/// Never panics. `data_dir` need not exist yet. See [`DiskReport`] for how to read the result.
pub fn disk_check(data_dir: &Path) -> DiskReport {
    #[cfg(windows)]
    {
        windows_check(data_dir)
    }
    #[cfg(not(windows))]
    match gather(data_dir) {
        Some(inputs) => disk::evaluate(&inputs),
        None => DiskReport::default(),
    }
}

/// The BitLocker check. A result that could be determined is kept for a minute (the dashboard asks on every
/// visit and PowerShell takes about a second to start); an undetermined one is tried again next time.
#[cfg(windows)]
fn windows_check(data_dir: &Path) -> DiskReport {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    static CACHE: Mutex<Option<(Instant, std::path::PathBuf, DiskReport)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, dir, report)) = cache.as_ref() {
        if at.elapsed() < Duration::from_secs(60) && dir == data_dir {
            return report.clone();
        }
    }
    let report = match gather_windows(data_dir) {
        Some(inputs) => windows::evaluate(&inputs),
        None => DiskReport::default(),
    };
    *cache = report.supported.then(|| (Instant::now(), data_dir.to_path_buf(), report.clone()));
    report
}

/// Runs the script of [`windows::script`]; `None` when PowerShell is missing or fails.
#[cfg(windows)]
pub fn gather_windows(data_dir: &Path) -> Option<windows::WindowsInputs> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let system_drive = std::env::var("SystemDrive").ok()?;
    let data_dir = std::path::absolute(data_dir).unwrap_or_else(|_| data_dir.to_path_buf()).to_string_lossy().into_owned();
    let mut drives = vec![windows::drive_of(&system_drive)?];
    if let Some(drive) = windows::drive_of(&data_dir) {
        if !drives.contains(&drive) {
            drives.push(drive);
        }
    }
    let script = windows::script(&drives)?;
    // Full path: never a powershell.exe that merely comes first in PATH or the working directory.
    let root = std::env::var_os("SystemRoot")?;
    let powershell = Path::new(&root).join("System32").join("WindowsPowerShell").join("v1.0").join("powershell.exe");
    let out = Command::new(powershell)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(windows::WindowsInputs { output: String::from_utf8_lossy(&out.stdout).into_owned(), system_drive, data_dir })
}

/// Collects the inputs of the check; `None` when this is not Linux or `lsblk` cannot be run.
#[cfg(target_os = "linux")]
pub fn gather(data_dir: &Path) -> Option<DiskInputs> {
    use std::fs::read_to_string;

    let read = |p: &str| read_to_string(p).unwrap_or_default();
    let lsblk_json = run("lsblk", &["-J", "-o", "NAME,TYPE,FSTYPE,MOUNTPOINTS,PKNAME,KNAME"])
        // util-linux before 2.37 has no MOUNTPOINTS column
        .or_else(|| run("lsblk", &["-J", "-o", "NAME,TYPE,FSTYPE,MOUNTPOINT,PKNAME,KNAME"]))?;
    let mountinfo = read("/proc/self/mountinfo");
    let cmdline = read("/proc/cmdline");

    // resume=UUID=… and friends: udev keeps a symlink per identifier.
    let resume_device = disk::resume_param(&cmdline).and_then(|v| {
        let (dir, id) = if let Some(id) = v.strip_prefix("UUID=") {
            ("by-uuid", id)
        } else if let Some(id) = v.strip_prefix("PARTUUID=") {
            ("by-partuuid", id)
        } else if let Some(id) = v.strip_prefix("LABEL=") {
            ("by-label", id)
        } else {
            ("by-partlabel", v.strip_prefix("PARTLABEL=")?)
        };
        let link = Path::new("/dev/disk").join(dir).join(id.trim_matches('"'));
        std::fs::canonicalize(link).ok().map(|p| p.to_string_lossy().into_owned())
    });

    let data_dir = resolve(data_dir);
    let on_zfs = disk::parse_mountinfo(&mountinfo).iter().any(|m| m.fstype == "zfs");
    let zfs_encryption = if on_zfs { run("zfs", &["get", "-H", "-o", "name,value", "encryption"]) } else { None };

    Some(DiskInputs {
        lsblk_json,
        mountinfo,
        swaps: read("/proc/swaps"),
        power_state: read("/sys/power/state"),
        power_disk: read("/sys/power/disk"),
        cmdline,
        resume_device,
        zfs_encryption,
        data_dir,
    })
}

#[cfg(not(target_os = "linux"))]
pub fn gather(_data_dir: &Path) -> Option<DiskInputs> {
    None
}

/// stdout of a command, `None` when it is missing or fails. Fixed arguments only, no shell.
#[cfg(target_os = "linux")]
fn run(program: &str, args: &[&str]) -> Option<String> {
    use std::process::{Command, Stdio};

    let out = Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

/// Absolute path without symlinks; the part that does not exist yet is appended as given.
#[cfg(target_os = "linux")]
fn resolve(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
    };
    let mut existing = absolute.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            let mut out = real;
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out.to_string_lossy().into_owned();
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                existing = parent;
            }
            _ => return absolute.to_string_lossy().into_owned(),
        }
    }
}

#[cfg(test)]
mod tests;
