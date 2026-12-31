//! "Als Mail öffnen": hands a mail with its attachment to the user's own mail program (Stefan 2026-12-08: the
//! attachment must be attached by itself, and no copy may be left in Downloads or any other normal folder).
//!
//! The core hands over the *encrypted* file (PDF with the client's password, or the AES ZIP); a clear PDF never
//! gets here. A mail program can only attach a file, so the file has to exist for a while; where and how long:
//!
//! - **Linux**: Thunderbird is started directly with `-compose` (to, subject, body, `from` = the practice's
//!   sender address, which picks the matching Thunderbird identity, and `attachment`). KMail and Evolution get
//!   the mail through `xdg-email --attach` (they choose the sender themselves). The file lives in a fresh
//!   0700 folder under `$XDG_RUNTIME_DIR` (tmpfs, i.e. RAM, owned by the user, gone at logout): for the snap
//!   Thunderbird (Kubuntu's default) in its own runtime folder `snap.thunderbird/`, for the Flatpak in
//!   `app/org.mozilla.Thunderbird/`, the only places those sandboxes can read. Thunderbird reads the file only
//!   when the mail is sent, so it is kept: removed 1 hour after the hand-over, when the app quits, and at the
//!   next start (leftovers after a crash). Not on vault lock: that would break a mail still being written; the
//!   file is encrypted and in RAM anyway. Any other default mail program is refused before the invoice is final.
//! - **Windows**: Simple MAPI (`MAPISendMailW` in `mapi32.dll`, with the compose dialog), which Outlook (classic)
//!   and Thunderbird support. Both copy the attachment into their draft when the call starts (Outlook reads it
//!   into the item, Thunderbird copies it to its own temp folder), so the file sits in a private folder under
//!   the user's `%TEMP%` (`easyPrax-mail-*`) only for the hand-over: removed 30 s after `MAPISendMailW` returned,
//!   and at the next start. MAPI ignores a sender (`lpOriginator`): the program's default account sends. No
//!   MAPI mail program registered (`Software\Clients\Mail`) = refused before the invoice is final.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use easyprax_core::MailDraft;

/// Name of the hand-over folders (one fresh subfolder per mail; Linux, Windows uses `easyPrax-mail-<pid>` in %TEMP%).
#[cfg(not(windows))]
const FOLDER: &str = "easyprax-mail";

/// Files handed over and when; [`sweep`] removes them once their time is up.
static HANDED: Mutex<Vec<(PathBuf, Instant)>> = Mutex::new(Vec::new());

/// Linux: how long Thunderbird may take until the user sends the mail.
#[cfg(not(windows))]
const KEEP: Duration = Duration::from_secs(60 * 60);
/// Windows: the programs have copied the file when MAPISendMailW returns; a little grace on top.
#[cfg(windows)]
const KEEP: Duration = Duration::from_secs(30);

fn remember(dir: PathBuf, from: Instant) {
    let mut handed = HANDED.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = handed.iter_mut().find(|(d, _)| *d == dir) {
        entry.1 = from;
    } else {
        handed.push((dir, from));
    }
}

fn has_attachment(mail: &MailDraft) -> bool {
    !(mail.attachment.is_empty() && mail.attachment_name.is_empty())
}

/// Removes the hand-over folders whose time is up (called by the shell's tick); `all` = every one (app quits).
pub(crate) fn sweep(all: bool) {
    let mut handed = HANDED.lock().unwrap_or_else(|p| p.into_inner());
    handed.retain(|(dir, at)| {
        if all || at.elapsed() >= KEEP {
            let _ = std::fs::remove_dir_all(dir);
            false
        } else {
            true
        }
    });
}

/// File names as the mail shows them: letters, digits, `-`, `_`, `.` only (the core already sends such names).
fn safe_name(name: &str) -> String {
    let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    let name = name.trim_start_matches('.').to_string();
    if name.is_empty() { "Anhang.pdf".into() } else { name }
}

/// A fresh folder only the user can enter, inside `base`; the attachment written into it.
fn write_private(base: &Path, mail: &MailDraft) -> Result<PathBuf, String> {
    std::fs::create_dir_all(base).map_err(|e| format!("Ordner {}: {e}", base.display()))?;
    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default()
    );
    let dir = base.join(unique);
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&dir).map_err(|e| format!("Ordner {}: {e}", dir.display()))?;
    let file = dir.join(safe_name(&mail.attachment_name));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&file).and_then(|mut f| {
        use std::io::Write;
        f.write_all(&mail.attachment)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!("Anhang: {e}"));
    }
    Ok(file)
}

/// One Thunderbird `-compose` value: single quotes delimit it, so one inside becomes a typographic apostrophe.
fn tb_value(text: &str) -> String {
    format!("'{}'", text.replace('\'', "’"))
}

fn tb_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let prefix = if raw.starts_with('/') { "file://" } else { "file:///" };
    let mut url = String::from(prefix);
    for b in raw.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => url.push(b as char),
            _ => url.push_str(&format!("%{b:02X}")),
        }
    }
    url
}

fn build_tb_compose(mail: &MailDraft, attached: Option<&Path>, profile_roots: &[PathBuf]) -> String {
    let mut fields = vec![format!("subject={}", tb_value(&mail.subject)), format!("body={}", tb_value(&mail.body))];
    if !mail.to.is_empty() {
        fields.insert(0, format!("to={}", tb_value(&mail.to)));
    }
    if !mail.from.is_empty() {
        // `preselectid` picks the matching Thunderbird identity AND its configured SMTP server.
        if let Some(id) = find_thunderbird_identity(profile_roots, &mail.from) {
            fields.push(format!("preselectid={}", tb_value(&id)));
        } else {
            fields.push(format!("from={}", tb_value(&mail.from)));
        }
    }
    if let Some(file) = attached {
        fields.push(format!("attachment={}", tb_value(&tb_file_url(file))));
    }
    fields.join(",")
}

#[cfg(not(windows))]
pub(crate) use linux::{check, open, start};
#[cfg(windows)]
pub(crate) use windows::{check, open, start};

#[cfg(not(windows))]
mod linux {
    use super::*;
    use std::process::Command;

    const UNSUPPORTED: &str = "„Als Mail öffnen“ geht mit Thunderbird, KMail oder Evolution als Standard-Mailprogramm. \
         Bitte eines davon als Standard festlegen oder „Direkt senden“ verwenden.";

    enum Program {
        /// The command that starts Thunderbird, and the folder its sandbox (if any) can read.
        Thunderbird { cmd: Vec<String>, base: PathBuf },
        /// KMail, Evolution: through xdg-email.
        XdgEmail { base: PathBuf },
    }

    fn runtime_dir() -> Result<PathBuf, String> {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_absolute() && d.is_dir());
        dir.ok_or_else(|| "Es gibt keinen privaten Ordner im Arbeitsspeicher (XDG_RUNTIME_DIR); das PDF wird deshalb nicht übergeben. Bitte „Direkt senden“ verwenden.".into())
    }

    fn in_path(name: &str) -> Option<PathBuf> {
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
    }

    fn home_dir() -> Option<PathBuf> {
        std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
    }

    fn is_flatpak_thunderbird_installed() -> bool {
        if Path::new("/var/lib/flatpak/app/org.mozilla.Thunderbird").is_dir() {
            return true;
        }
        home_dir().is_some_and(|h| h.join(".local/share/flatpak/app/org.mozilla.Thunderbird").is_dir())
    }

    fn handler_is_flatpak_desktop(handler: &str) -> bool {
        if handler.is_empty() {
            return false;
        }
        let mut dirs = vec![PathBuf::from("/var/lib/flatpak/exports/share/applications")];
        if let Some(h) = home_dir() {
            dirs.push(h.join(".local/share/flatpak/exports/share/applications"));
        }
        for dir in dirs {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if entry.file_name().to_string_lossy().to_lowercase() == handler {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// The desktop file of the default mailto handler, lower case ("" = none set).
    fn default_handler() -> String {
        Command::new("xdg-mime")
            .args(["query", "default", "x-scheme-handler/mailto"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_lowercase())
            .unwrap_or_default()
    }

    fn thunderbird(handler: &str, runtime: &Path) -> Option<Program> {
        let base = |sub: &str| runtime.join(sub).join(FOLDER);
        let has_flatpak = in_path("flatpak").is_some() && is_flatpak_thunderbird_installed();
        // Reverse-DNS `org.mozilla.thunderbird.desktop` is also used by native/Mozilla-APT packages on Debian/Ubuntu/KDE,
        // so only pick Flatpak if flatpak is installed AND either the handler desktop file actually comes from Flatpak
        // or no native/snap Thunderbird binary exists.
        if has_flatpak && handler_is_flatpak_desktop(handler) {
            return Some(Program::Thunderbird {
                cmd: vec!["flatpak".into(), "run".into(), "org.mozilla.Thunderbird".into()],
                base: base("app/org.mozilla.Thunderbird"),
            });
        }
        let found = in_path("thunderbird").or_else(|| {
            ["/usr/bin/thunderbird", "/usr/local/bin/thunderbird"]
                .into_iter()
                .map(PathBuf::from)
                .find(|p| p.is_file())
        });
        let snap = handler.starts_with("thunderbird_")
            || found.as_ref().is_some_and(|p| p.starts_with("/snap/") || p.canonicalize().is_ok_and(|c| c.ends_with("snap")));
        if snap && Path::new("/snap/bin/thunderbird").exists() {
            return Some(Program::Thunderbird { cmd: vec!["/snap/bin/thunderbird".into()], base: base("snap.thunderbird") });
        }
        if let Some(p) = found {
            return Some(Program::Thunderbird { cmd: vec![p.to_string_lossy().into_owned()], base: runtime.join(FOLDER) });
        }
        if has_flatpak {
            return Some(Program::Thunderbird {
                cmd: vec!["flatpak".into(), "run".into(), "org.mozilla.Thunderbird".into()],
                base: base("app/org.mozilla.Thunderbird"),
            });
        }
        None
    }

    fn thunderbird_profile_roots(cmd: &[String]) -> Vec<PathBuf> {
        let Some(home) = home_dir() else { return Vec::new() };
        let native = home.join(".thunderbird");
        let snap = home.join("snap/thunderbird/common/.thunderbird");
        let flatpak = home.join(".var/app/org.mozilla.Thunderbird/.thunderbird");
        let first = cmd.first().map(String::as_str).unwrap_or("");
        if first == "flatpak" {
            vec![flatpak, native, snap]
        } else if first.starts_with("/snap/") {
            vec![snap, native, flatpak]
        } else {
            vec![native, snap, flatpak]
        }
    }

    fn program() -> Result<Program, String> {
        let runtime = runtime_dir()?;
        let handler = default_handler();
        if handler.contains("thunderbird") || handler.is_empty() {
            if let Some(tb) = thunderbird(&handler, &runtime) {
                return Ok(tb);
            }
        }
        if (handler.contains("kmail") || handler.contains("evolution")) && in_path("xdg-email").is_some() {
            return Ok(Program::XdgEmail { base: runtime.join(FOLDER) });
        }
        Err(UNSUPPORTED.into())
    }

    pub(crate) fn check() -> Result<(), String> {
        program().map(|_| ())
    }

    /// Leftovers of an earlier run (crash, power cut) go at the start.
    pub(crate) fn start() {
        if let Ok(runtime) = runtime_dir() {
            for sub in ["", "snap.thunderbird", "app/org.mozilla.Thunderbird"] {
                let _ = std::fs::remove_dir_all(runtime.join(sub).join(FOLDER));
            }
        }
    }

    /// Runs a launcher. Some stay until the mail program closes (Thunderbird's first start): still running after a
    /// few seconds counts as opened, and the process is left to finish in the background.
    fn run(cmd: &mut Command) -> Result<(), String> {
        let program = format!("{:?}", cmd.get_program());
        let mut child = cmd.spawn().map_err(|e| format!("{program}: {e}"))?;
        for _ in 0..50 {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(format!("{program} endete mit {status}")),
                Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                Err(e) => return Err(format!("{program}: {e}")),
            }
        }
        std::thread::spawn(move || child.wait());
        Ok(())
    }

    pub(crate) fn open(mail: &MailDraft) -> Result<(), String> {
        let program = program()?;
        let base = match &program {
            Program::Thunderbird { base, .. } | Program::XdgEmail { base } => base.clone(),
        };
        let attached = if has_attachment(mail) {
            let file = write_private(&base, mail)?;
            let dir = file.parent().map(Path::to_path_buf).unwrap_or_else(|| base.clone());
            Some((file, dir))
        } else {
            None
        };
        let started = match program {
            Program::Thunderbird { cmd, .. } => {
                let compose = super::build_tb_compose(mail, attached.as_ref().map(|(f, _)| f.as_path()), &thunderbird_profile_roots(&cmd));
                let mut command = Command::new(&cmd[0]);
                command.args(&cmd[1..]).arg("-compose").arg(compose);
                run(&mut command)
            }
            Program::XdgEmail { .. } => {
                let mut email = Command::new("xdg-email");
                email.arg("--utf8").arg("--subject").arg(&mail.subject).arg("--body").arg(&mail.body);
                if let Some((file, _)) = &attached {
                    email.arg("--attach").arg(file);
                }
                if !mail.to.is_empty() {
                    email.arg("--").arg(&mail.to);
                }
                run(&mut email)
            }
        };
        match started {
            Ok(()) => {
                if let Some((_, dir)) = attached {
                    remember(dir, Instant::now());
                }
                Ok(())
            }
            Err(e) => {
                if let Some((_, dir)) = attached {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                Err(e)
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn compose_values_and_urls_are_quoted() {
            assert_eq!(super::tb_value("Rechnung 2026-1, Nina's"), "'Rechnung 2026-1, Nina’s'");
            assert_eq!(super::tb_file_url(Path::new("/run/user/1000/snap.thunderbird/easyprax-mail/1-2/2026-17.pdf")), "file:///run/user/1000/snap.thunderbird/easyprax-mail/1-2/2026-17.pdf");
            assert_eq!(super::tb_file_url(Path::new("/tmp/a b/ü.pdf")), "file:///tmp/a%20b/%C3%BC.pdf");
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    const UNSUPPORTED: &str = "„Als Mail öffnen“ geht unter Windows mit Outlook oder Thunderbird als Standard-Mailprogramm. \
         Bitte eines davon als Standard festlegen oder „Direkt senden“ verwenden.";

    #[repr(C)]
    struct MapiRecipDescW {
        ul_reserved: u32,
        ul_recip_class: u32,
        lpsz_name: *const u16,
        lpsz_address: *const u16,
        ul_eid_size: u32,
        lp_entry_id: *mut c_void,
    }

    #[repr(C)]
    struct MapiFileDescW {
        ul_reserved: u32,
        fl_flags: u32,
        n_position: u32,
        lpsz_path_name: *const u16,
        lpsz_file_name: *const u16,
        lp_file_type: *mut c_void,
    }

    #[repr(C)]
    struct MapiMessageW {
        ul_reserved: u32,
        lpsz_subject: *const u16,
        lpsz_note_text: *const u16,
        lpsz_message_type: *const u16,
        lpsz_date_received: *const u16,
        lpsz_conversation_id: *const u16,
        fl_flags: u32,
        lp_originator: *mut MapiRecipDescW,
        n_recip_count: u32,
        lp_recips: *mut MapiRecipDescW,
        n_file_count: u32,
        lp_files: *mut MapiFileDescW,
    }

    type SendMailW = unsafe extern "system" fn(usize, usize, *mut MapiMessageW, u32, u32) -> u32;

    const MAPI_TO: u32 = 1;
    const MAPI_LOGON_UI: u32 = 0x1;
    const MAPI_DIALOG: u32 = 0x8;
    const SUCCESS_SUCCESS: u32 = 0;
    const MAPI_USER_ABORT: u32 = 1;
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
    const RRF_RT_REG_SZ: u32 = 0x2;
    const COINIT_APARTMENTTHREADED: u32 = 0x2;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, size: *mut u32) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        fn CoUninitialize();
    }

    fn wide(text: &str) -> Vec<u16> {
        std::ffi::OsStr::new(text).encode_wide().chain(Some(0)).collect()
    }

    /// The registered default mail program (`Software\Clients\Mail`, user before machine); "" = none.
    fn default_client() -> String {
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let sub = wide("Software\\Clients\\Mail");
            let mut buf = vec![0u16; 512];
            let mut size = (buf.len() * 2) as u32;
            // SAFETY: buffer and size match; a null value name reads the default value.
            let status = unsafe { RegGetValueW(root, sub.as_ptr(), null(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut size) };
            if status == 0 {
                let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
                let name = String::from_utf16_lossy(&buf[..len]);
                if !name.trim().is_empty() {
                    return name;
                }
            }
        }
        String::new()
    }

    fn send_mail_w() -> Option<SendMailW> {
        let dll = wide("mapi32.dll");
        // SAFETY: plain Win32 calls; the symbol has the documented MAPISendMailW signature.
        unsafe {
            let module = LoadLibraryW(dll.as_ptr());
            if module.is_null() {
                return None;
            }
            let f = GetProcAddress(module, b"MAPISendMailW\0".as_ptr());
            (!f.is_null()).then(|| std::mem::transmute::<*mut c_void, SendMailW>(f))
        }
    }

    pub(crate) fn check() -> Result<(), String> {
        let client = default_client().to_lowercase();
        // "Hotmail" and the like are no MAPI programs; only Outlook (classic) and Thunderbird are known to work.
        if !(client.contains("outlook") || client.contains("thunderbird")) || send_mail_w().is_none() {
            return Err(UNSUPPORTED.into());
        }
        Ok(())
    }

    pub(crate) fn start() {
        if let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with("easyPrax-mail-") {
                    let _ = std::fs::remove_dir_all(entry.path());
                }
            }
        }
    }

    fn thunderbird_exe() -> Option<PathBuf> {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var) {
                let p = PathBuf::from(base).join("Mozilla Thunderbird").join("thunderbird.exe");
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    fn thunderbird_profile_roots() -> Vec<PathBuf> {
        std::env::var_os("APPDATA").map(|a| vec![PathBuf::from(a).join("Thunderbird")]).unwrap_or_default()
    }

    pub(crate) fn open(mail: &MailDraft) -> Result<(), String> {
        check()?;
        // %TEMP% is the user's own (its ACL lets only the user and the system in); a fresh folder per mail.
        let attached = if has_attachment(mail) {
            let base = std::env::temp_dir().join(format!("easyPrax-mail-{}", std::process::id()));
            let file = write_private(&base, mail)?;
            let dir = file.parent().map(Path::to_path_buf).unwrap_or(base);
            remember(dir.clone(), Instant::now());
            Some((file, dir))
        } else {
            None
        };
        // If Thunderbird is the default mail program and we find its binary, launch `-compose` with `preselectid`
        // so the right sender identity and SMTP server are preselected (Simple MAPI ignores the sender).
        if default_client().to_lowercase().contains("thunderbird") {
            if let Some(exe) = thunderbird_exe() {
                let compose = super::build_tb_compose(mail, attached.as_ref().map(|(f, _)| f.as_path()), &thunderbird_profile_roots());
                let spawned = std::process::Command::new(exe).arg("-compose").arg(compose).spawn();
                if let Ok(mut child) = spawned {
                    // Keep the temp attachment around for 1 hour (Thunderbird reads it on send).
                    if let Some((_, dir)) = &attached {
                        remember(dir.clone(), Instant::now() + Duration::from_secs(60 * 60));
                    }
                    std::thread::spawn(move || { let _ = child.wait(); });
                    return Ok(());
                }
            }
        }
        let send = send_mail_w().ok_or_else(|| UNSUPPORTED.to_string())?;
        let (to, subject, body, name) = (mail.to.clone(), mail.subject.clone(), mail.body.replace("\r\n", "\n").replace('\n', "\r\n"), safe_name(&mail.attachment_name));
        let (tx, rx) = std::sync::mpsc::channel::<u32>();
        let thread_attached = attached.clone();
        std::thread::spawn(move || {
            let (w_subject, w_body) = (wide(&subject), wide(&body));
            let w_addr = wide(&format!("SMTP:{to}"));
            let w_to = wide(&to);
            let mut recip = MapiRecipDescW { ul_reserved: 0, ul_recip_class: MAPI_TO, lpsz_name: w_to.as_ptr(), lpsz_address: w_addr.as_ptr(), ul_eid_size: 0, lp_entry_id: null_mut() };
            let w_file = thread_attached.as_ref().map(|(path, _)| (wide(&path.to_string_lossy()), wide(&name)));
            let mut file = w_file.as_ref().map(|(w_path, w_name)| MapiFileDescW {
                ul_reserved: 0,
                fl_flags: 0,
                n_position: u32::MAX,
                lpsz_path_name: w_path.as_ptr(),
                lpsz_file_name: w_name.as_ptr(),
                lp_file_type: null_mut(),
            });
            let mut message = MapiMessageW {
                ul_reserved: 0,
                lpsz_subject: w_subject.as_ptr(),
                lpsz_note_text: w_body.as_ptr(),
                lpsz_message_type: null(),
                lpsz_date_received: null(),
                lpsz_conversation_id: null(),
                fl_flags: 0,
                lp_originator: null_mut(),
                n_recip_count: u32::from(!to.is_empty()),
                lp_recips: if to.is_empty() { null_mut() } else { &mut recip },
                n_file_count: u32::from(file.is_some()),
                lp_files: file.as_mut().map_or(null_mut(), |f| f as *mut MapiFileDescW),
            };
            // SAFETY: every pointer refers to a buffer that lives until the call returns. Outlook wants an STA.
            let status = unsafe {
                let co = CoInitializeEx(null_mut(), COINIT_APARTMENTTHREADED);
                let status = send(0, 0, &mut message, MAPI_LOGON_UI | MAPI_DIALOG, 0);
                if co >= 0 {
                    CoUninitialize();
                }
                status
            };
            let _ = tx.send(status);
            // The program has its own copy now; update the grace timestamp so ours goes after KEEP.
            if let Some((_, folder)) = thread_attached {
                remember(folder, Instant::now());
            }
        });
        // With the dialog the call returns only when the user closes the mail (Outlook): still running after a
        // few seconds = the mail is open. A quick answer is either success or a refusal.
        match rx.recv_timeout(Duration::from_secs(6)) {
            Ok(SUCCESS_SUCCESS) | Ok(MAPI_USER_ABORT) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(()),
            Ok(code) => {
                if let Some((_, dir)) = &attached {
                    let _ = std::fs::remove_dir_all(dir);
                }
                Err(format!("Das Mailprogramm hat die Mail abgelehnt (MAPI-Fehler {code}). {UNSUPPORTED}"))
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Looks up the Thunderbird identity key (`id1`, `id2`, ...) whose `mail.identity.<id>.useremail` matches
/// `from_email` (case-insensitive), so `-compose preselectid='<id>'` picks both the right sender and SMTP server.
pub(crate) fn find_thunderbird_identity(profile_roots: &[PathBuf], from_email: &str) -> Option<String> {
    let target = from_email.trim().to_lowercase();
    if target.is_empty() {
        return None;
    }
    for root in profile_roots {
        if !root.is_dir() {
            continue;
        }
        let mut profiles = parse_profiles_ini(root);
        // Also scan direct subdirectories containing prefs.js as fallback.
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() && p.join("prefs.js").is_file() && !profiles.contains(&p) {
                    profiles.push(p);
                }
            }
        }
        for profile in profiles {
            let prefs = profile.join("prefs.js");
            let Ok(meta) = std::fs::metadata(&prefs) else { continue };
            if meta.len() > 8 * 1024 * 1024 {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&prefs) else { continue };
            if let Some(id) = find_identity_in_prefs(&text, &target) {
                return Some(id);
            }
        }
    }
    None
}

fn parse_profiles_ini(root: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(root.join("profiles.ini")) else { return Vec::new() };
    let mut install_defaults: Vec<PathBuf> = Vec::new();
    let mut default_profiles: Vec<PathBuf> = Vec::new();
    let mut other_profiles: Vec<PathBuf> = Vec::new();

    let mut section = String::new();
    let mut path_val: Option<String> = None;
    let mut is_relative = true;
    let mut is_default = false;

    let flush = |section: &str,
                 path_val: &mut Option<String>,
                 is_relative: &mut bool,
                 is_default: &mut bool,
                 default_profiles: &mut Vec<PathBuf>,
                 other_profiles: &mut Vec<PathBuf>| {
        if section.starts_with("Profile") {
            if let Some(raw) = path_val.take() {
                let p = if *is_relative { root.join(raw) } else { PathBuf::from(raw) };
                if *is_default {
                    default_profiles.push(p);
                } else {
                    other_profiles.push(p);
                }
            }
        }
        *path_val = None;
        *is_relative = true;
        *is_default = false;
    };

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            flush(&section, &mut path_val, &mut is_relative, &mut is_default, &mut default_profiles, &mut other_profiles);
            section = inner.to_string();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if section.starts_with("Install") && k == "Default" && !v.is_empty() {
            install_defaults.push(root.join(v));
        } else if section.starts_with("Profile") {
            match k {
                "Path" => path_val = Some(v.to_string()),
                "IsRelative" => is_relative = v != "0",
                "Default" => is_default = v == "1",
                _ => {}
            }
        }
    }
    flush(&section, &mut path_val, &mut is_relative, &mut is_default, &mut default_profiles, &mut other_profiles);

    let mut out = Vec::new();
    for p in install_defaults.into_iter().chain(default_profiles).chain(other_profiles) {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

fn find_identity_in_prefs(prefs: &str, target_lower: &str) -> Option<String> {
    for line in prefs.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("user_pref(\"mail.identity.") else { continue };
        let Some((id, after_id)) = rest.split_once(".useremail\"") else { continue };
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            continue;
        }
        let Some((_, after_comma)) = after_id.split_once(',') else { continue };
        let after_comma = after_comma.trim_start();
        let Some(inner) = after_comma.strip_prefix('"') else { continue };
        let Some((email, _)) = inner.split_once('"') else { continue };
        if email.trim().to_lowercase() == target_lower {
            return Some(id.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_matching_thunderbird_identity() {
        let prefs = r#"
user_pref("mail.identity.id1.useremail", "privat@example.at");
user_pref("mail.identity.id2.useremail", "Rechnungen@Praxis-Muster.at");
user_pref("mail.identity.id3.useremail", "other@example.at");
"#;
        assert_eq!(find_identity_in_prefs(prefs, "rechnungen@praxis-muster.at").as_deref(), Some("id2"));
        assert_eq!(find_identity_in_prefs(prefs, "missing@example.at"), None);
    }

    #[test]
    fn reads_profiles_ini_and_prefs() {
        let base = std::env::temp_dir().join(format!("easyprax-tb-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let prof1 = base.join("abc.default-release");
        std::fs::create_dir_all(&prof1).unwrap();
        std::fs::write(
            base.join("profiles.ini"),
            "[Install123]\nDefault=abc.default-release\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=abc.default-release\nDefault=1\n",
        )
        .unwrap();
        std::fs::write(
            prof1.join("prefs.js"),
            "user_pref(\"mail.identity.id1.useremail\", \"first@example.at\");\nuser_pref(\"mail.identity.id4.useremail\", \"praxis@example.at\");\n",
        )
        .unwrap();
        assert_eq!(find_thunderbird_identity(&[base.clone()], "praxis@example.at").as_deref(), Some("id4"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn names_are_plain() {
        assert_eq!(safe_name("2026-17.pdf"), "2026-17.pdf");
        assert_eq!(safe_name("../Informationen ü.zip"), "_Informationen__.zip");
        assert_eq!(safe_name(""), "Anhang.pdf");
    }

    #[test]
    fn attachment_is_private_and_swept() {
        let base = std::env::temp_dir().join(format!("easyprax-mail-test-{}", std::process::id()));
        let mail = MailDraft { from: String::new(), to: "a@b.at".into(), subject: "s".into(), body: "b".into(), attachment_name: "1.pdf".into(), attachment: b"x".to_vec() };
        let file = write_private(&base, &mail).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(file.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        remember(file.parent().unwrap().to_path_buf(), Instant::now());
        sweep(false);
        assert!(file.exists(), "kept while its time runs");
        sweep(true);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
