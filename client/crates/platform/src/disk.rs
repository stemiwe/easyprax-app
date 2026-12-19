//! Disk encryption check: pure parsing and decision functions.
//!
//! Everything here works on strings (command output, file contents), so it compiles and is tested on every
//! target. The Linux-only code that collects the real inputs is in `lib.rs`.

use serde::{Deserialize, Serialize};

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    /// The filesystem mounted at `/` is not encrypted.
    Root,
    /// `/home` is its own filesystem and not encrypted.
    Home,
    /// The app's data directory is on a further filesystem that is not encrypted.
    Data,
    /// An active swap partition or swap file is not encrypted.
    Swap,
    /// Hibernation is possible and would write the memory image to unencrypted storage.
    Hibernation,
}

/// One thing that is not encrypted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: FindingKind,
    /// Device as `lsblk` names it (`nvme0n1p2`, `vg-root`), a ZFS dataset, or a swap file path.
    pub device: String,
    /// One German sentence for the user.
    pub detail: String,
}

/// Result of the check.
///
/// `supported == false` means the check could not be completed (no `lsblk`, unknown layout, overlay/tmpfs
/// root, not Linux): show no alarm then. `findings` only ever holds what was positively found unencrypted,
/// also when `supported` is false.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiskReport {
    pub supported: bool,
    pub findings: Vec<Finding>,
}

/// Raw inputs of the check, gathered by `disk_check` on Linux (or written by hand in tests).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiskInputs {
    /// Output of `lsblk -J -o NAME,TYPE,FSTYPE,MOUNTPOINTS,PKNAME,KNAME` (tree form; KNAME optional).
    pub lsblk_json: String,
    /// Contents of `/proc/self/mountinfo`.
    pub mountinfo: String,
    /// Contents of `/proc/swaps`.
    pub swaps: String,
    /// Contents of `/sys/power/state` (empty when missing).
    pub power_state: String,
    /// Contents of `/sys/power/disk` (empty when missing).
    pub power_disk: String,
    /// Contents of `/proc/cmdline`.
    pub cmdline: String,
    /// `/dev/…` path that `resume=UUID=…` / `PARTUUID=` / `LABEL=` resolves to, if the gatherer could resolve it.
    pub resume_device: Option<String>,
    /// Output of `zfs get -H -o name,value encryption`; only needed when a checked path is on ZFS.
    pub zfs_encryption: Option<String>,
    /// Absolute, symlink-free path of the app data directory.
    pub data_dir: String,
}

// --- lsblk ----------------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct LsblkOutput {
    #[serde(default)]
    blockdevices: Vec<LsblkNode>,
}

#[derive(Debug, Deserialize)]
struct LsblkNode {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    kname: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    fstype: Option<String>,
    /// util-linux >= 2.37
    #[serde(default)]
    mountpoints: Vec<Option<String>>,
    /// older util-linux
    #[serde(default)]
    mountpoint: Option<String>,
    #[serde(default)]
    children: Vec<LsblkNode>,
}

/// One occurrence of a device in the lsblk tree. A device with several parents (RAID, LVM over several
/// disks) occurs once per parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockDev {
    pub name: String,
    pub kname: String,
    pub kind: String,
    pub fstype: String,
    pub mountpoints: Vec<String>,
    /// This device or one of its ancestors is a dm-crypt mapping.
    pub under_crypt: bool,
}

/// Parses the lsblk tree into one entry per occurrence; `None` when the JSON is not lsblk output.
pub fn parse_lsblk(json: &str) -> Option<Vec<BlockDev>> {
    let parsed: LsblkOutput = serde_json::from_str(json).ok()?;
    if parsed.blockdevices.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for node in &parsed.blockdevices {
        flatten(node, false, 0, &mut out);
    }
    Some(out)
}

fn flatten(node: &LsblkNode, parent_crypt: bool, depth: usize, out: &mut Vec<BlockDev>) {
    if depth > 32 {
        return;
    }
    let kind = node.kind.clone().unwrap_or_default();
    let under_crypt = parent_crypt || kind == "crypt";
    let mut mountpoints: Vec<String> = node.mountpoints.iter().flatten().cloned().collect();
    if let Some(m) = &node.mountpoint {
        mountpoints.push(m.clone());
    }
    let name = node.name.clone().unwrap_or_default();
    out.push(BlockDev {
        kname: node.kname.clone().unwrap_or_default(),
        name,
        kind,
        fstype: node.fstype.clone().unwrap_or_default(),
        mountpoints,
        under_crypt,
    });
    for child in &node.children {
        flatten(child, under_crypt, depth + 1, out);
    }
}

/// Is the device (all of its occurrences) below a dm-crypt mapping? `None` when no occurrence matches.
fn encrypted<F: Fn(&BlockDev) -> bool>(devs: &[BlockDev], pred: F) -> Option<(String, bool)> {
    let mut hit: Option<(String, bool)> = None;
    for d in devs.iter().filter(|d| pred(d)) {
        match &mut hit {
            None => hit = Some((d.name.clone(), d.under_crypt)),
            Some((_, enc)) => *enc = *enc && d.under_crypt,
        }
    }
    hit
}

fn by_dev_path(devs: &[BlockDev], path: &str) -> Option<(String, bool)> {
    let base = path.rsplit('/').next().unwrap_or(path);
    if base.is_empty() {
        return None;
    }
    encrypted(devs, |d| d.name == base || (!d.kname.is_empty() && d.kname == base))
}

// --- mounts ---------------------------------------------------------------------------------------------------

/// One line of `/proc/self/mountinfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub mount_point: String,
    pub fstype: String,
    pub source: String,
}

/// `\040`-style octal escapes of /proc files.
fn unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 3 < bytes.len() && bytes[i + 1..i + 4].iter().all(|b| (b'0'..=b'7').contains(b)) {
            let v = (bytes[i + 1] - b'0') as u32 * 64 + (bytes[i + 2] - b'0') as u32 * 8 + (bytes[i + 3] - b'0') as u32;
            out.push(v as u8);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_mountinfo(text: &str) -> Vec<Mount> {
    let mut out = Vec::new();
    for line in text.lines() {
        // 36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue
        let Some((left, right)) = line.split_once(" - ") else { continue };
        let left: Vec<&str> = left.split(' ').collect();
        let right: Vec<&str> = right.split(' ').collect();
        if left.len() < 5 || right.len() < 2 {
            continue;
        }
        out.push(Mount { mount_point: unescape(left[4]), fstype: right[0].to_string(), source: unescape(right[1]) });
    }
    out
}

/// The mount a path lives on: longest mount point that is a path prefix; the last such line wins (it is the
/// one on top).
pub fn mount_of<'a>(mounts: &'a [Mount], path: &str) -> Option<&'a Mount> {
    let mut best: Option<&Mount> = None;
    for m in mounts {
        let mp = m.mount_point.as_str();
        let covers = mp == "/" || path == mp || (path.starts_with(mp) && path.as_bytes().get(mp.len()) == Some(&b'/'));
        if covers && best.is_none_or(|b| mp.len() >= b.mount_point.len()) {
            best = Some(m);
        }
    }
    best
}

/// Encryption state of what backs a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backing {
    Encrypted { device: String },
    Plain { device: String },
    /// Could not be determined (overlay, tmpfs, network filesystem, unknown device, ZFS without `zfs`).
    Unknown,
}

fn parse_zfs(text: &str, dataset: &str) -> Option<bool> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() == Some(dataset) {
            return parts.next().map(|v| v != "off" && v != "-");
        }
    }
    None
}

pub fn backing_of(devs: &[BlockDev], mounts: &[Mount], zfs: Option<&str>, path: &str) -> Backing {
    let Some(mount) = mount_of(mounts, path) else { return Backing::Unknown };
    match mount.fstype.as_str() {
        "zfs" => {
            return match zfs.and_then(|z| parse_zfs(z, &mount.source)) {
                Some(true) => Backing::Encrypted { device: mount.source.clone() },
                Some(false) => Backing::Plain { device: mount.source.clone() },
                None => Backing::Unknown,
            };
        }
        // Stacked file encryption: the files are encrypted whatever lies below.
        "ecryptfs" | "fuse.gocryptfs" | "fuse.cryfs" => return Backing::Encrypted { device: mount.source.clone() },
        _ => {}
    }
    if !mount.source.starts_with("/dev/") {
        return Backing::Unknown; // overlay, tmpfs, nfs, …: no block device to judge
    }
    // The mount point as lsblk lists it is the best key (covers btrfs subvolumes and by-uuid sources);
    // the source's device name is the fallback (bind mounts, chroots).
    let hit = encrypted(devs, |d| d.mountpoints.contains(&mount.mount_point))
        .or_else(|| by_dev_path(devs, &mount.source));
    match hit {
        Some((device, true)) => Backing::Encrypted { device },
        Some((device, false)) => Backing::Plain { device },
        None => Backing::Unknown,
    }
}

// --- swap and hibernation -------------------------------------------------------------------------------------

/// One active swap area from `/proc/swaps`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swap {
    pub path: String,
    pub is_file: bool,
}

pub fn parse_swaps(text: &str) -> Vec<Swap> {
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let path = unescape(parts.next()?);
            let kind = parts.next()?;
            Some(Swap { path, is_file: kind == "file" })
        })
        .collect()
}

fn is_zram(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|b| b.starts_with("zram"))
}

/// Can the kernel hibernate at all? (`disk` in /sys/power/state and /sys/power/disk not `[disabled]`.)
pub fn hibernation_possible(power_state: &str, power_disk: &str) -> bool {
    let has_disk = power_state.split_whitespace().any(|w| w == "disk");
    let disk = power_disk.trim();
    has_disk && !disk.is_empty() && !disk.contains("[disabled]")
}

/// Value of `resume=` on the kernel command line.
pub fn resume_param(cmdline: &str) -> Option<&str> {
    cmdline.split_whitespace().rev().find_map(|w| w.strip_prefix("resume=")).filter(|v| !v.is_empty())
}

// --- decision -------------------------------------------------------------------------------------------------

/// The whole check on given inputs. Never panics.
pub fn evaluate(inputs: &DiskInputs) -> DiskReport {
    let Some(devs) = parse_lsblk(&inputs.lsblk_json) else { return DiskReport::default() };
    let mounts = parse_mountinfo(&inputs.mountinfo);
    if mounts.is_empty() {
        return DiskReport::default();
    }
    let zfs = inputs.zfs_encryption.as_deref();
    let mut supported = true;
    let mut findings: Vec<Finding> = Vec::new();
    let mut seen: Vec<String> = Vec::new(); // devices already judged for a path

    let targets = [
        (FindingKind::Root, "/".to_string(), "Die Systempartition (/) ist nicht verschlüsselt."),
        (FindingKind::Home, "/home".to_string(), "Die Partition mit den Benutzerdaten (/home) ist nicht verschlüsselt."),
        (
            FindingKind::Data,
            inputs.data_dir.clone(),
            "Der Datenträger mit den easyPrax-Daten ist nicht verschlüsselt.",
        ),
    ];
    for (kind, path, text) in targets {
        if path.is_empty() || !path.starts_with('/') {
            supported = false;
            continue;
        }
        match backing_of(&devs, &mounts, zfs, &path) {
            Backing::Unknown => supported = false,
            Backing::Encrypted { .. } => {}
            Backing::Plain { device } => {
                if !seen.contains(&device) {
                    seen.push(device.clone());
                    findings.push(Finding { kind, device, detail: text.to_string() });
                }
            }
        }
    }

    // Swap: zram lives in memory; a partition must sit below dm-crypt; a file is as safe as its filesystem.
    let mut plain_swaps: Vec<String> = Vec::new();
    for swap in parse_swaps(&inputs.swaps) {
        if is_zram(&swap.path) {
            continue;
        }
        let state = if swap.is_file {
            match backing_of(&devs, &mounts, zfs, &swap.path) {
                Backing::Encrypted { .. } => Some(true),
                Backing::Plain { .. } => Some(false),
                Backing::Unknown => None,
            }
        } else {
            by_dev_path(&devs, &swap.path).map(|(_, enc)| enc).or_else(|| {
                // Without KNAME a /dev/dm-N path cannot be matched: fall back to what lsblk marks as swap.
                encrypted(&devs, |d| d.mountpoints.iter().any(|m| m == "[SWAP]")).map(|(_, enc)| enc).filter(|enc| *enc)
            })
        };
        match state {
            Some(true) => {}
            None => supported = false,
            Some(false) => {
                let detail = if swap.is_file {
                    "Die Auslagerungsdatei (Swap) liegt auf einem unverschlüsselten Datenträger."
                } else {
                    "Die Auslagerungspartition (Swap) ist nicht verschlüsselt."
                };
                plain_swaps.push(swap.path.clone());
                findings.push(Finding { kind: FindingKind::Swap, device: swap.path, detail: detail.to_string() });
            }
        }
    }

    // Hibernation writes all memory, keys included, to the resume device (or, without `resume=`, to a swap
    // area systemd picks).
    if hibernation_possible(&inputs.power_state, &inputs.power_disk) {
        let detail = "Der Ruhezustand (Hibernate) würde den Arbeitsspeicher unverschlüsselt auf die Festplatte schreiben.";
        let resume = resume_param(&inputs.cmdline);
        let target = match resume {
            Some(v) if v.starts_with("/dev/") => Some(v.to_string()),
            Some(_) => inputs.resume_device.clone(),
            None => None,
        };
        let resolved = target.as_deref().and_then(|t| by_dev_path(&devs, t));
        match (resume, resolved) {
            (_, Some((_, true))) => {}
            (_, Some((device, false))) => {
                findings.push(Finding { kind: FindingKind::Hibernation, device, detail: detail.to_string() })
            }
            (_, None) => {
                if let Some(path) = plain_swaps.first() {
                    findings.push(Finding {
                        kind: FindingKind::Hibernation,
                        device: path.clone(),
                        detail: detail.to_string(),
                    });
                } else if resume.is_some() && !target.as_deref().is_some_and(is_zram) {
                    supported = false; // a resume device we cannot place
                }
            }
        }
    }

    DiskReport { supported, findings }
}
