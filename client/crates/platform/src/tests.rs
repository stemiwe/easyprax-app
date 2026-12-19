use crate::disk::*;
use crate::disk_check;
use std::path::Path;

const DATA: &str = "/home/anna/.local/share/at.easyprax.app";
const HIBERNATE: (&str, &str) = ("freeze mem disk\n", "[platform] shutdown reboot suspend test_resume\n");
const NO_HIBERNATE: (&str, &str) = ("freeze mem\n", "[disabled]\n");
const SWAPS_HEAD: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

fn mi(mounts: &[(&str, &str, &str)]) -> String {
    let mut out = String::from("28 33 0:25 / /sys rw,nosuid shared:6 - sysfs sysfs rw\n29 33 0:26 / /proc rw shared:12 - proc proc rw\n");
    for (i, (mp, fstype, source)) in mounts.iter().enumerate() {
        out += &format!("{} 1 8:{} / {} rw,relatime shared:1 - {} {} rw\n", 40 + i, i, mp, fstype, source);
    }
    out
}

fn inputs(lsblk: &str, mounts: &[(&str, &str, &str)], swaps: &str, power: (&str, &str), cmdline: &str) -> DiskInputs {
    DiskInputs {
        lsblk_json: lsblk.to_string(),
        mountinfo: mi(mounts),
        swaps: format!("{SWAPS_HEAD}{swaps}"),
        power_state: power.0.to_string(),
        power_disk: power.1.to_string(),
        cmdline: cmdline.to_string(),
        resume_device: None,
        zfs_encryption: None,
        data_dir: DATA.to_string(),
    }
}

fn kinds(report: &DiskReport) -> Vec<FindingKind> {
    report.findings.iter().map(|f| f.kind).collect()
}

/// Laptop as the Ubuntu/Kubuntu installer makes it: LVM on LUKS, swap as a logical volume.
const LUKS_LVM: &str = r#"{"blockdevices":[
 {"name":"loop0","type":"loop","fstype":"squashfs","mountpoints":["/snap/core24/2124"],"pkname":null},
 {"name":"nvme0n1","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
   {"name":"nvme0n1p1","type":"part","fstype":"vfat","mountpoints":["/boot/efi"],"pkname":"nvme0n1"},
   {"name":"nvme0n1p2","type":"part","fstype":"ext4","mountpoints":["/boot"],"pkname":"nvme0n1"},
   {"name":"nvme0n1p3","type":"part","fstype":"crypto_LUKS","mountpoints":[null],"pkname":"nvme0n1","children":[
     {"name":"dm_crypt-0","type":"crypt","fstype":"LVM2_member","mountpoints":[null],"pkname":"nvme0n1p3","children":[
       {"name":"ubuntu--vg-root","type":"lvm","fstype":"ext4","mountpoints":["/"],"pkname":"dm-0"},
       {"name":"ubuntu--vg-swap_1","type":"lvm","fstype":"swap","mountpoints":["[SWAP]"],"pkname":"dm-0"}
     ]}
   ]}
 ]}
]}"#;

#[test]
fn luks_lvm_laptop_is_clean() {
    let i = inputs(
        LUKS_LVM,
        &[("/", "ext4", "/dev/mapper/ubuntu--vg-root"), ("/boot", "ext4", "/dev/nvme0n1p2")],
        "/dev/dm-2                               partition\t999420\t\t0\t\t-2\n",
        HIBERNATE,
        "BOOT_IMAGE=/vmlinuz root=/dev/mapper/ubuntu--vg-root ro quiet resume=/dev/mapper/ubuntu--vg-swap_1",
    );
    assert_eq!(evaluate(&i), DiskReport { supported: true, findings: vec![] });
}

#[test]
fn luks_lvm_with_kname_and_resume_uuid() {
    let lsblk = LUKS_LVM.replace(
        r#""name":"ubuntu--vg-swap_1","#,
        r#""name":"ubuntu--vg-swap_1","kname":"dm-2","#,
    );
    let mut i = inputs(
        &lsblk,
        &[("/", "ext4", "/dev/mapper/ubuntu--vg-root")],
        "/dev/dm-2                               partition\t999420\t\t0\t\t-2\n",
        HIBERNATE,
        "root=/dev/mapper/ubuntu--vg-root resume=UUID=0f3c-11",
    );
    i.resume_device = Some("/dev/dm-2".into());
    assert_eq!(evaluate(&i), DiskReport { supported: true, findings: vec![] });
}

const PLAIN_EXT4: &str = r#"{"blockdevices":[
 {"name":"zram0","type":"disk","fstype":"swap","mountpoints":["[SWAP]"],"pkname":null,"kname":"zram0"},
 {"name":"nvme0n1","type":"disk","fstype":null,"mountpoints":[],"pkname":null,"kname":"nvme0n1","children":[
   {"name":"nvme0n1p1","type":"part","fstype":"vfat","mountpoints":["/boot/efi"],"pkname":"nvme0n1","kname":"nvme0n1p1"},
   {"name":"nvme0n1p2","type":"part","fstype":"ext4","mountpoints":["/"],"pkname":"nvme0n1","kname":"nvme0n1p2"}
 ]}
]}"#;

#[test]
fn plain_ext4_root_is_reported_once() {
    let i = inputs(PLAIN_EXT4, &[("/", "ext4", "/dev/nvme0n1p2")], "", NO_HIBERNATE, "root=UUID=1d43 ro quiet");
    let r = evaluate(&i);
    assert!(r.supported);
    assert_eq!(kinds(&r), vec![FindingKind::Root]); // /home and the data dir are the same device
    assert_eq!(r.findings[0].device, "nvme0n1p2");
    assert!(r.findings[0].detail.contains("nicht verschlüsselt"));
}

#[test]
fn plain_root_with_swapfile_zram_and_hibernation() {
    // this is what the development machine looks like
    let i = inputs(
        PLAIN_EXT4,
        &[("/", "ext4", "/dev/nvme0n1p2"), ("/tmp", "tmpfs", "tmpfs")],
        "/swapfile                               file\t\t524284\t\t339216\t\t-1\n/dev/zram0                              partition\t6605308\t\t3742964\t\t100\n",
        HIBERNATE,
        "BOOT_IMAGE=/boot/vmlinuz root=UUID=1d43 ro quiet splash",
    );
    let r = evaluate(&i);
    assert!(r.supported);
    assert_eq!(kinds(&r), vec![FindingKind::Root, FindingKind::Swap, FindingKind::Hibernation]);
    assert_eq!(r.findings[1].device, "/swapfile");
    assert!(r.findings[1].detail.contains("Auslagerungsdatei"));
}

/// LUKS root without LVM, swap on its own plain partition.
const LUKS_ROOT_PLAIN_SWAP: &str = r#"{"blockdevices":[
 {"name":"sda","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
   {"name":"sda1","type":"part","fstype":"vfat","mountpoints":["/boot/efi"],"pkname":"sda"},
   {"name":"sda2","type":"part","fstype":"crypto_LUKS","mountpoints":[null],"pkname":"sda","children":[
     {"name":"luks-7c1e","type":"crypt","fstype":"ext4","mountpoints":["/"],"pkname":"sda2"}
   ]},
   {"name":"sda3","type":"part","fstype":"swap","mountpoints":["[SWAP]"],"pkname":"sda"}
 ]}
]}"#;

#[test]
fn encrypted_root_but_plain_swap_partition() {
    let swaps = "/dev/sda3                               partition\t8388604\t\t0\t\t-2\n";
    let mounts = [("/", "ext4", "/dev/mapper/luks-7c1e")];
    let r = evaluate(&inputs(LUKS_ROOT_PLAIN_SWAP, &mounts, swaps, NO_HIBERNATE, "root=/dev/mapper/luks-7c1e"));
    assert!(r.supported);
    assert_eq!(kinds(&r), vec![FindingKind::Swap]);
    assert_eq!(r.findings[0].device, "/dev/sda3");

    // hibernation possible, resume= names the plain partition
    let r = evaluate(&inputs(LUKS_ROOT_PLAIN_SWAP, &mounts, swaps, HIBERNATE, "root=x resume=/dev/sda3"));
    assert_eq!(kinds(&r), vec![FindingKind::Swap, FindingKind::Hibernation]);
    assert_eq!(r.findings[1].device, "sda3");

    // hibernation possible, no resume=: systemd would still pick the swap partition
    let r = evaluate(&inputs(LUKS_ROOT_PLAIN_SWAP, &mounts, swaps, HIBERNATE, "root=x"));
    assert_eq!(kinds(&r), vec![FindingKind::Swap, FindingKind::Hibernation]);
}

#[test]
fn swapfile_on_encrypted_root_is_fine() {
    let r = evaluate(&inputs(
        LUKS_ROOT_PLAIN_SWAP.replace(r#""mountpoints":["[SWAP]"]"#, r#""mountpoints":[null]"#).as_str(),
        &[("/", "ext4", "/dev/mapper/luks-7c1e")],
        "/swap.img                               file\t\t4194300\t\t0\t\t-2\n",
        HIBERNATE,
        "root=/dev/mapper/luks-7c1e",
    ));
    assert_eq!(r, DiskReport { supported: true, findings: vec![] });
}

#[test]
fn zram_only_is_fine() {
    let lsblk = r#"{"blockdevices":[
     {"name":"zram0","type":"disk","fstype":"swap","mountpoints":["[SWAP]"],"pkname":null},
     {"name":"sda","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
       {"name":"sda2","type":"part","fstype":"crypto_LUKS","mountpoints":[null],"pkname":"sda","children":[
         {"name":"luks-7c1e","type":"crypt","fstype":"ext4","mountpoints":["/"],"pkname":"sda2"}]}]}]}"#;
    let r = evaluate(&inputs(
        lsblk,
        &[("/", "ext4", "/dev/mapper/luks-7c1e")],
        "/dev/zram0                              partition\t6605308\t\t0\t\t100\n",
        HIBERNATE,
        "root=/dev/mapper/luks-7c1e",
    ));
    assert_eq!(r, DiskReport { supported: true, findings: vec![] });
}

#[test]
fn encrypted_home_on_plain_root() {
    let lsblk = r#"{"blockdevices":[
     {"name":"sda","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
       {"name":"sda1","type":"part","fstype":"ext4","mountpoints":["/"],"pkname":"sda"},
       {"name":"sda2","type":"part","fstype":"crypto_LUKS","mountpoints":[null],"pkname":"sda","children":[
         {"name":"home_crypt","type":"crypt","fstype":"ext4","mountpoints":["/home"],"pkname":"sda2"}]}]}]}"#;
    let r = evaluate(&inputs(
        lsblk,
        &[("/", "ext4", "/dev/sda1"), ("/home", "ext4", "/dev/mapper/home_crypt")],
        "",
        NO_HIBERNATE,
        "root=/dev/sda1",
    ));
    assert!(r.supported);
    assert_eq!(kinds(&r), vec![FindingKind::Root]); // root is plain; /home and the data dir are fine
}

#[test]
fn plain_home_on_encrypted_root_and_data_elsewhere() {
    let lsblk = r#"{"blockdevices":[
     {"name":"sda","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
       {"name":"sda1","type":"part","fstype":"ext4","mountpoints":["/home"],"pkname":"sda"},
       {"name":"sda2","type":"part","fstype":"crypto_LUKS","mountpoints":[null],"pkname":"sda","children":[
         {"name":"root_crypt","type":"crypt","fstype":"ext4","mountpoints":["/"],"pkname":"sda2"}]}]},
     {"name":"sdb","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
       {"name":"sdb1","type":"part","fstype":"ext4","mountpoints":["/mnt/praxis data"],"pkname":"sdb"}]}]}"#;
    let mut i = inputs(
        lsblk,
        &[("/", "ext4", "/dev/mapper/root_crypt"), ("/home", "ext4", "/dev/sda1"), ("/mnt/praxis\\040data", "ext4", "/dev/sdb1")],
        "",
        NO_HIBERNATE,
        "",
    );
    i.data_dir = "/mnt/praxis data/easyprax".into();
    let r = evaluate(&i);
    assert!(r.supported);
    assert_eq!(kinds(&r), vec![FindingKind::Home, FindingKind::Data]);
    assert_eq!(r.findings[1].device, "sdb1");
}

/// Fedora-style: btrfs on LUKS, subvolumes `root` and `home`; mountinfo names the mapper device for both.
const BTRFS_LUKS: &str = r#"{"blockdevices":[
 {"name":"zram0","type":"disk","fstype":"swap","mountpoints":["[SWAP]"],"pkname":null},
 {"name":"nvme0n1","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
   {"name":"nvme0n1p1","type":"part","fstype":"vfat","mountpoints":["/boot/efi"],"pkname":"nvme0n1"},
   {"name":"nvme0n1p2","type":"part","fstype":"ext4","mountpoints":["/boot"],"pkname":"nvme0n1"},
   {"name":"nvme0n1p3","type":"part","fstype":"crypto_LUKS","mountpoints":[null],"pkname":"nvme0n1","children":[
     {"name":"luks-3f2a","type":"crypt","fstype":"btrfs","mountpoints":["/home","/"],"pkname":"nvme0n1p3"}
   ]}
 ]}
]}"#;

#[test]
fn btrfs_on_luks_is_clean() {
    let i = inputs(
        BTRFS_LUKS,
        &[("/", "btrfs", "/dev/mapper/luks-3f2a"), ("/home", "btrfs", "/dev/mapper/luks-3f2a"), ("/boot", "ext4", "/dev/nvme0n1p2")],
        "/dev/zram0                              partition\t8388604\t\t0\t\t100\n",
        HIBERNATE,
        "root=UUID=aa rootflags=subvol=root rd.luks.uuid=luks-3f2a",
    );
    assert_eq!(evaluate(&i), DiskReport { supported: true, findings: vec![] });
}

#[test]
fn plain_btrfs_subvolumes_give_one_finding() {
    let lsblk = BTRFS_LUKS
        .replace(r#""fstype":"crypto_LUKS","mountpoints":[null]"#, r#""fstype":"btrfs","mountpoints":["/home","/"]"#)
        .replace(r#","children":[
     {"name":"luks-3f2a","type":"crypt","fstype":"btrfs","mountpoints":["/home","/"],"pkname":"nvme0n1p3"}
   ]}"#, "}");
    assert!(parse_lsblk(&lsblk).is_some(), "fixture must stay valid JSON");
    let i = inputs(&lsblk, &[("/", "btrfs", "/dev/nvme0n1p3"), ("/home", "btrfs", "/dev/nvme0n1p3")], "", NO_HIBERNATE, "");
    let r = evaluate(&i);
    assert!(r.supported);
    assert_eq!(kinds(&r), vec![FindingKind::Root]);
}

#[test]
fn luks_on_lvm_is_clean() {
    let lsblk = r#"{"blockdevices":[
     {"name":"sda","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
       {"name":"sda1","type":"part","fstype":"LVM2_member","mountpoints":[null],"pkname":"sda","children":[
         {"name":"vg-root","type":"lvm","fstype":"crypto_LUKS","mountpoints":[null],"pkname":"sda1","children":[
           {"name":"root","type":"crypt","fstype":"ext4","mountpoints":["/"],"pkname":"dm-0"}]},
         {"name":"vg-boot","type":"lvm","fstype":"ext4","mountpoints":["/boot"],"pkname":"sda1"}]}]}]}"#;
    let r = evaluate(&inputs(lsblk, &[("/", "ext4", "/dev/mapper/root"), ("/boot", "ext4", "/dev/mapper/vg-boot")], "", NO_HIBERNATE, ""));
    assert_eq!(r, DiskReport { supported: true, findings: vec![] });
}

#[test]
fn volume_spanning_an_unencrypted_disk_counts_as_plain() {
    // LV over two PVs, only one of them below dm-crypt: lsblk lists the LV under both parents.
    let lsblk = r#"{"blockdevices":[
     {"name":"sda","type":"disk","fstype":"crypto_LUKS","mountpoints":[null],"pkname":null,"children":[
       {"name":"pv_crypt","type":"crypt","fstype":"LVM2_member","mountpoints":[null],"pkname":"sda","children":[
         {"name":"vg-root","type":"lvm","fstype":"ext4","mountpoints":["/"],"pkname":"dm-0"}]}]},
     {"name":"sdb","type":"disk","fstype":"LVM2_member","mountpoints":[null],"pkname":null,"children":[
       {"name":"vg-root","type":"lvm","fstype":"ext4","mountpoints":["/"],"pkname":"sdb"}]}]}"#;
    let r = evaluate(&inputs(lsblk, &[("/", "ext4", "/dev/mapper/vg-root")], "", NO_HIBERNATE, ""));
    assert_eq!(kinds(&r), vec![FindingKind::Root]);
}

#[test]
fn overlay_or_tmpfs_root_is_unsupported_not_an_alarm() {
    for (fstype, source) in [("overlay", "overlay"), ("tmpfs", "tmpfs"), ("nfs4", "server:/export")] {
        let r = evaluate(&inputs(PLAIN_EXT4, &[("/", fstype, source)], "", NO_HIBERNATE, ""));
        assert_eq!(r, DiskReport { supported: false, findings: vec![] }, "{fstype}");
    }
}

#[test]
fn zfs_native_encryption() {
    let lsblk = r#"{"blockdevices":[{"name":"sda","type":"disk","fstype":null,"mountpoints":[null],"pkname":null,"children":[
       {"name":"sda1","type":"part","fstype":"zfs_member","mountpoints":[null],"pkname":"sda"}]}]}"#;
    let mounts = [("/", "zfs", "rpool/ROOT/ubuntu"), ("/home", "zfs", "rpool/home")];
    let mut i = inputs(lsblk, &mounts, "", NO_HIBERNATE, "");
    // without `zfs` we cannot tell
    assert_eq!(evaluate(&i), DiskReport { supported: false, findings: vec![] });
    i.zfs_encryption = Some("rpool\toff\nrpool/ROOT/ubuntu\taes-256-gcm\nrpool/home\taes-256-gcm\n".into());
    assert_eq!(evaluate(&i), DiskReport { supported: true, findings: vec![] });
    i.zfs_encryption = Some("rpool\toff\nrpool/ROOT/ubuntu\taes-256-gcm\nrpool/home\toff\n".into());
    let r = evaluate(&i);
    assert_eq!(kinds(&r), vec![FindingKind::Home]);
    assert_eq!(r.findings[0].device, "rpool/home");
}

#[test]
fn garbage_inputs_never_panic() {
    for lsblk in ["", "not json", "{}", r#"{"blockdevices":[]}"#, r#"{"blockdevices":"x"}"#, "[1,2,3]", r#"{"blockdevices":[{"children":[{}]}]}"#] {
        let mut i = inputs(lsblk, &[("/", "ext4", "/dev/sda1")], "x\ny z\n\\777 partition\n", ("disk", "\\"), "resume= resume=UUID=");
        let r = evaluate(&i);
        assert!(!r.supported, "{lsblk}");
        assert!(r.findings.is_empty());
        i.mountinfo = "garbage - \n - - -\n\\04".into();
        i.data_dir = String::new();
        assert!(!evaluate(&i).supported);
    }
    let i = inputs(PLAIN_EXT4, &[], "", NO_HIBERNATE, "");
    let mut i2 = i.clone();
    i2.mountinfo = String::new();
    assert!(!evaluate(&i2).supported);
}

#[test]
fn old_lsblk_with_single_mountpoint_column() {
    let lsblk = r#"{"blockdevices":[{"name":"sda","type":"disk","fstype":null,"mountpoint":null,"pkname":null,"children":[
       {"name":"sda1","type":"part","fstype":"ext4","mountpoint":"/","pkname":"sda"}]}]}"#;
    let r = evaluate(&inputs(lsblk, &[("/", "ext4", "/dev/disk/by-uuid/1d43")], "", NO_HIBERNATE, ""));
    assert_eq!(kinds(&r), vec![FindingKind::Root]);
}

#[test]
fn parsing_helpers() {
    let mounts = parse_mountinfo(&mi(&[("/", "ext4", "/dev/a"), ("/home", "ext4", "/dev/b"), ("/home/x\\040y", "ext4", "/dev/c")]));
    assert_eq!(mount_of(&mounts, "/homework").unwrap().source, "/dev/a");
    assert_eq!(mount_of(&mounts, "/home").unwrap().source, "/dev/b");
    assert_eq!(mount_of(&mounts, "/home/anna/.local").unwrap().source, "/dev/b");
    assert_eq!(mount_of(&mounts, "/home/x y/z").unwrap().source, "/dev/c");
    assert!(hibernation_possible("freeze mem disk", "[platform] shutdown"));
    assert!(!hibernation_possible("freeze mem disk", "[disabled]"));
    assert!(!hibernation_possible("freeze mem", "[platform] shutdown"));
    assert!(!hibernation_possible("", ""));
    assert_eq!(resume_param("quiet resume=UUID=ab-cd splash"), Some("UUID=ab-cd"));
    assert_eq!(resume_param("quiet noresume"), None);
    let swaps = parse_swaps(&format!("{SWAPS_HEAD}/swap\\040file file 1 0 -2\n/dev/zram0 partition 1 0 100\n"));
    assert_eq!(swaps[0], Swap { path: "/swap file".into(), is_file: true });
    assert!(!swaps[1].is_file);
}

#[test]
fn report_serialises_for_the_ui() {
    let r = DiskReport {
        supported: true,
        findings: vec![Finding { kind: FindingKind::Hibernation, device: "sda3".into(), detail: "x".into() }],
    };
    let json = serde_json::to_string(&r).unwrap();
    assert_eq!(json, r#"{"supported":true,"findings":[{"kind":"hibernation","device":"sda3","detail":"x"}]}"#);
    assert_eq!(serde_json::from_str::<DiskReport>(&json).unwrap(), r);
}

/// The real machine: must not panic, and the report must be consistent with itself.
#[test]
fn real_machine_does_not_panic() {
    let report = disk_check(Path::new("/nonexistent-dir/easyprax/data"));
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    if cfg!(not(target_os = "linux")) {
        assert_eq!(report, DiskReport::default());
    }
}
