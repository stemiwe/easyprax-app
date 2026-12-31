//! The Tauri shell: a window around the Svelte UI and one command that hands everything to the core.
//! Nothing practice-specific lives here; OS glue only (clipboard, data dir, the background tick, self-update,
//! dictation via crate easyprax-speech).

mod mail;
mod update;

use std::sync::Arc;
use std::time::Duration;

use easyprax_core::{Core, CoreError, Host, MailDraft};
use easyprax_speech::Dictation;
use serde_json::Value;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;

struct DesktopHost {
    app: AppHandle,
}

impl Host for DesktopHost {
    fn clipboard_set(&self, text: &str) -> Result<(), String> {
        self.app.clipboard().write_text(text.to_string()).map_err(|e| e.to_string())
    }

    fn clipboard_get(&self) -> Option<String> {
        self.app.clipboard().read_text().ok()
    }

    /// "Als Mail öffnen": see the module `mail` (Thunderbird / KMail / Evolution on Linux, Simple MAPI on Windows).
    fn mail_program(&self) -> Result<(), String> {
        mail::check()
    }

    fn open_mail(&self, mail: &MailDraft) -> Result<(), String> {
        mail::open(mail)
    }
}

/// Where an exported PDF goes is asked here, never taken from the webview: a compromised page must not be able
/// to write files wherever it likes. `filename` from the UI is only a suggestion and loses any path part.
fn export_target(app: &AppHandle, mut args: Value) -> Result<Value, CoreError> {
    let suggestion = args.get("filename").and_then(Value::as_str).unwrap_or("Rechnung.pdf");
    let name: String = suggestion.chars().filter(|c| !matches!(c, '/' | '\\' | '\0')).collect();
    let chosen = app
        .dialog()
        .file()
        .set_title("PDF speichern unter")
        .set_file_name(if name.is_empty() { "Rechnung.pdf" } else { name.as_str() })
        .add_filter("PDF", &["pdf"])
        .blocking_save_file()
        .and_then(|file| file.into_path().ok())
        .ok_or_else(|| CoreError { code: "cancelled".into(), message: "Speichern abgebrochen.".into() })?;
    args["path"] = Value::String(chosen.to_string_lossy().into_owned());
    Ok(args)
}

/// The same for an attached file (any type): the user picks where it goes.
fn file_target(app: &AppHandle, mut args: Value) -> Result<Value, CoreError> {
    let suggestion = args.get("filename").and_then(Value::as_str).unwrap_or("Datei");
    let name: String = suggestion.chars().filter(|c| !matches!(c, '/' | '\\' | '\0')).collect();
    let chosen = app
        .dialog()
        .file()
        .set_title("Datei speichern unter")
        .set_file_name(if name.is_empty() { "Datei" } else { name.as_str() })
        .blocking_save_file()
        .and_then(|file| file.into_path().ok())
        .ok_or_else(|| CoreError { code: "cancelled".into(), message: "Speichern abgebrochen.".into() })?;
    args["path"] = Value::String(chosen.to_string_lossy().into_owned());
    Ok(args)
}

/// The folder for the Word import is chosen here, for the same reason: the page never names a path.
fn word_folder(app: &AppHandle, mut args: Value) -> Result<Value, CoreError> {
    let chosen = app
        .dialog()
        .file()
        .set_title("Ordner mit den Word-Dateien wählen")
        .blocking_pick_folder()
        .and_then(|dir| dir.into_path().ok())
        .ok_or_else(|| CoreError { code: "cancelled".into(), message: "Keinen Ordner gewählt.".into() })?;
    args["path"] = Value::String(chosen.to_string_lossy().into_owned());
    Ok(args)
}

fn unlocked(core: &Core) -> bool {
    core.dispatch("app_state", serde_json::json!({})).map(|s| s["stage"] == "unlocked").unwrap_or(false)
}

/// Dictation (speech to text, on the device): microphone and model download only while the vault is unlocked.
fn dictation(core: &Core, dictation: &Arc<Dictation>, cmd: &str, args: &Value) -> Result<Value, CoreError> {
    if matches!(cmd, "dictation_start" | "dictation_download") && !unlocked(core) {
        return Err(CoreError { code: "locked".into(), message: "Die Anwendung ist gesperrt.".into() });
    }
    dictation.dispatch(cmd, args).map_err(|e| CoreError { code: e.code, message: e.message })
}

/// Generic save dialog helper for ZIP / `.easyprax` / `.ics` exports (the UI never names a path).
fn save_dialog(app: &AppHandle, mut args: Value, title: &str, default_name: &str, filter_label: &str, exts: &[&str]) -> Result<Value, CoreError> {
    let suggestion = args.get("filename").and_then(Value::as_str).unwrap_or(default_name);
    let name: String = suggestion.chars().filter(|c| !matches!(c, '/' | '\\' | '\0')).collect();
    let chosen = app
        .dialog()
        .file()
        .set_title(title)
        .set_file_name(if name.is_empty() { default_name } else { name.as_str() })
        .add_filter(filter_label, exts)
        .blocking_save_file()
        .and_then(|file| file.into_path().ok())
        .ok_or_else(|| CoreError { code: "cancelled".into(), message: "Speichern abgebrochen.".into() })?;
    args["path"] = Value::String(chosen.to_string_lossy().into_owned());
    Ok(args)
}

/// Open dialog for restoring an encrypted `.easyprax` backup file.
fn backup_open_target(app: &AppHandle, mut args: Value) -> Result<Value, CoreError> {
    if args.get("data").and_then(Value::as_str).is_some_and(|d| !d.is_empty()) {
        if let Some(map) = args.as_object_mut() {
            map.remove("path");
        }
        return Ok(args);
    }
    let chosen = app
        .dialog()
        .file()
        .set_title("Sicherungsdatei (.easyprax) wählen")
        .add_filter("easyPrax-Sicherung", &["easyprax"])
        .blocking_pick_file()
        .and_then(|file| file.into_path().ok())
        .ok_or_else(|| CoreError { code: "cancelled".into(), message: "Keine Datei gewählt.".into() })?;
    if let Some(map) = args.as_object_mut() {
        map.remove("data");
    }
    args["path"] = Value::String(chosen.to_string_lossy().into_owned());
    Ok(args)
}

const WEBSITE: &str = "https://www.easyprax.at";
const SUPPORT: &str = "mailto:support@easyprax.at";
const MEET_PREFIX: &str = "https://meet.easyprax.at/#";
const RELEASES_PREFIX: &str = "https://github.com/stemiwe/easyprax-releases/releases/tag/v";

/// Hands a verified address to the system browser or mail program.
fn open_url(target: &str, what: &str) -> Result<Value, CoreError> {
    let result = if cfg!(windows) {
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", target]).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(target).spawn()
    };
    match result {
        Ok(_) => Ok(serde_json::json!({})),
        Err(_) => Err(CoreError { code: "unsupported".into(), message: format!("{what} konnte nicht geöffnet werden. Adresse: {}", target.trim_start_matches("mailto:")) }),
    }
}

fn open_fixed(target: &'static str, what: &str) -> Result<Value, CoreError> {
    open_url(target, what)
}

/// Opens a signed `https://meet.easyprax.at/#…` link in the system browser (strict prefix check).
fn open_meet(args: &Value) -> Result<Value, CoreError> {
    let url = args.get("url").and_then(Value::as_str).unwrap_or("");
    let ok = url.starts_with(MEET_PREFIX)
        && url.len() < 400
        && url[MEET_PREFIX.len()..].bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !ok {
        return Err(CoreError { code: "invalid".into(), message: "Ungültiger Videolink.".into() });
    }
    open_url(url, "Der Browser")
}

/// Opens the GitHub release notes page for a version tag (strict semver characters only).
fn open_release_notes(args: &Value) -> Result<Value, CoreError> {
    let ver = args.get("version").and_then(Value::as_str).unwrap_or("").trim().trim_start_matches('v');
    let ok = !ver.is_empty() && ver.len() <= 32 && ver.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    if !ok {
        return Err(CoreError { code: "invalid".into(), message: "Ungültige Versionsangabe.".into() });
    }
    open_url(&format!("{RELEASES_PREFIX}{ver}"), "Der Browser")
}

/// The single command behind `call()` in `src/lib/api.ts`.
#[tauri::command]
async fn core(
    app: AppHandle,
    core: State<'_, Arc<Core>>,
    updates: State<'_, Arc<update::UpdateState>>,
    speech: State<'_, Arc<Dictation>>,
    cmd: String,
    args: Value,
) -> Result<Value, CoreError> {
    let core = core.inner().clone();
    // The self-update lives in the shell, not in the core: it is OS glue and needs the app handle.
    if cmd.starts_with("update_") {
        return update::dispatch(&app, updates.inner(), &core, &cmd, &args).await;
    }
    // Einstellungen -> Ueber: opens the fixed website in the system browser (the page never passes a URL).
    if cmd == "open_website" {
        return open_fixed(WEBSITE, "Der Browser");
    }
    // Hilfe: the support address in the user's mail program (fixed address, nothing passed from the page).
    if cmd == "open_support" {
        return open_fixed(SUPPORT, "Das Mailprogramm");
    }
    // Videotermine: opens only a signed https://meet.easyprax.at/#... link in the system browser.
    if cmd == "open_meet" {
        return open_meet(&args);
    }
    // Update-Hinweis: opens the GitHub release notes page for the offered version in the system browser.
    if cmd == "open_release_notes" {
        return open_release_notes(&args);
    }
    if cmd.starts_with("dictation_") {
        let speech = speech.inner().clone();
        return tauri::async_runtime::spawn_blocking(move || dictation(&core, &speech, &cmd, &args))
            .await
            .map_err(|e| CoreError { code: "internal".into(), message: format!("Interner Fehler: {e}") })?;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let args = match cmd.as_str() {
            "invoice_export" | "client_notes_export" | "client_statement_export" | "reminder_export" | "finance_trips_export" | "report_export" | "application_export" => {
                export_target(&app, args)?
            }
            "finance_export_xlsx" => {
                save_dialog(&app, args, "Finanzen exportieren (.xlsx)", "Einnahmen-Ausgaben.xlsx", "Excel-Arbeitsmappe", &["xlsx"])?
            }
            "file_export" => file_target(&app, args)?,
            "import_word_folder" => word_folder(&app, args)?,
            "export_data" => save_dialog(&app, args, "Datenexport speichern unter", "easyPrax-Export.zip", "ZIP-Archiv", &["zip"])?,
            "backup_create" | "backup_download" => save_dialog(&app, args, "Verschlüsselte Sicherung speichern unter", "easyPrax-Sicherung.easyprax", "easyPrax-Sicherung", &["easyprax"])?,
            "backup_restore" => backup_open_target(&app, args)?,
            "calendar_export" => save_dialog(&app, args, "Kalender exportieren (.ics)", "easyPrax-Kalender.ics", "iCalendar", &["ics"])?,
            _ => args,
        };
        core.dispatch(&cmd, args)
    })
        .await
        .map_err(|e| CoreError { code: "internal".into(), message: format!("Interner Fehler: {e}") })?
}

#[cfg(target_os = "linux")]
fn enable_linux_spellcheck() {
    use std::ffi::{c_char, c_int, c_void};

    extern "C" {
        fn webkit_web_context_get_default() -> *mut c_void;
        fn webkit_web_context_set_spell_checking_enabled(ctx: *mut c_void, enabled: c_int);
        fn webkit_web_context_set_spell_checking_languages(ctx: *mut c_void, languages: *const *const c_char);
    }

    const DE_AT: &[u8] = b"de_AT\0";
    const DE_DE: &[u8] = b"de_DE\0";
    let langs: [*const c_char; 3] = [DE_AT.as_ptr().cast(), DE_DE.as_ptr().cast(), std::ptr::null()];
    // SAFETY: Tauri links libwebkit2gtk-4.1 and initializes GTK/WebKit before `.setup(...)` runs.
    unsafe {
        let ctx = webkit_web_context_get_default();
        if !ctx.is_null() {
            webkit_web_context_set_spell_checking_enabled(ctx, 1);
            webkit_web_context_set_spell_checking_languages(ctx, langs.as_ptr());
        }
    }
}

#[cfg(target_os = "linux")]
fn prepare_linux_hunspell() {
    use std::path::PathBuf;
    let base = std::env::var_os("EASYPRAX_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
                .map(|d| d.join("at.easyprax.app"))
        });
    let Some(data_dir) = base else { return };
    if let Ok(hunspell_dir) = easyprax_core::spellcheck::extract_hunspell_dict(&data_dir) {
        let dir_str = hunspell_dir.to_string_lossy();
        for var in ["DICPATH", "HUNSPELL_PATH"] {
            let next = match std::env::var(var) {
                Ok(cur) if !cur.is_empty() => format!("{dir_str}:{cur}"),
                _ => dir_str.to_string(),
            };
            // SAFETY: called once at startup before any threads or GTK/WebKit are initialized.
            unsafe { std::env::set_var(var, next); }
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    prepare_linux_hunspell();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Arc::new(update::UpdateState::default()))
        .setup(|app| {
            #[cfg(target_os = "linux")]
            enable_linux_spellcheck();
            mail::start(); // hand-over files left by an earlier run
            // EASYPRAX_DATA_DIR lets a second instance run beside the first (testing two devices on one machine).
            let data_dir = match std::env::var_os("EASYPRAX_DATA_DIR") {
                Some(dir) => dir.into(),
                None => app.path().app_data_dir()?,
            };
            let host = Arc::new(DesktopHost { app: app.handle().clone() });
            app.state::<Arc<update::UpdateState>>().set_data_dir(data_dir.clone());
            let speech = Dictation::new(&data_dir);
            let core = Arc::new(Core::new(data_dir, host).map_err(|e| e.message)?);
            app.manage(core.clone());
            app.manage(speech.clone());
            std::thread::Builder::new().name("core-tick".into()).spawn(move || loop {
                std::thread::sleep(Duration::from_secs(5));
                core.tick();
                mail::sweep(false);
                // locked (auto-lock, update) = microphone off, audio and text wiped
                if speech.busy() && !unlocked(&core) {
                    speech.cancel();
                }
            })?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![core])
        .build(tauri::generate_context!())
        .expect("easyPrax could not start")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                mail::sweep(true); // no mail hand-over file outlives the app
            }
        });
}
