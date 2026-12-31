//! easyPrax client core: vault, encrypted database, sync, invoices. No UI and no Tauri in here.
//! The shell (`client/src-tauri`) owns one [`Core`] and passes every UI command to [`Core::dispatch`];
//! the commands are the ones listed in `client/src/lib/api.ts`.
//!
//! | Module | Content |
//! |---|---|
//! | `vault` | `vault.json`: Argon2id, wrapped keys, passphrase rules |
//! | `db` | the SQLCipher database and its tables |
//! | `store` | records, the outbox and the merge rules |
//! | `domain` | typed records, validation, computed fields |
//! | `invoices` | PDF, finalisation with number allocation, mail |
//! | `blobs` | encrypted files |
//! | `transport` | the sync server's API (trait + HTTPS client) |
//! | `sync` | login, pull, push, registry checks |
//! | `setup` | setup, unlock, lock, passphrase, recovery |
//! | `pairing` | adding a device, on both sides |
//! | `devices` | device list, sync settings, disk check, auto-lock |
//! | `wipe` | "Daten löschen": all clients, sessions, invoices at once; cleaning up after anything was erased |
//! | `retention` | "Daten vernichten": one client after the retention period |
//! | `dispatch` | one match over every command |

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::Value;

mod backup;
mod blobs;
mod calendar;
mod compact;
mod db;
mod devices;
mod dispatch;
mod domain;
mod error;
mod export;
mod finance;
mod import;
mod invoices;
mod letters;
mod notes;
mod pairing;
mod payments;
mod reports;
mod retention;
mod setup;
mod smtp_detect;
pub mod spellcheck;
mod state;
mod store;
mod sync;
mod texts;
mod transport;
mod util;
mod vault;
mod video;
mod wipe;
mod word_import;
pub(crate) mod xlsx;

pub use easyprax_docs::{Mail, MailError, SmtpConfig, SmtpSecurity};
pub use error::CoreError;
pub use transport::{HttpTransport, Transport, TransportError, TransportResult};
pub use vault::KdfParams;

/// What the core needs from the platform it runs on (desktop shell, later Android/iOS).
pub trait Host: Send + Sync {
    fn clipboard_set(&self, text: &str) -> Result<(), String>;
    fn clipboard_get(&self) -> Option<String>;
    /// "Als Mail öffnen": Ok = this host can hand a mail with its attachment to a mail program it supports;
    /// Err = why not, in German for the user. Asked before an invoice is finalised for it.
    fn mail_program(&self) -> Result<(), String> {
        Err("Das Mailprogramm lässt sich nur aus der installierten App öffnen.".into())
    }
    /// Opens the mail program with this mail, the attachment attached, for the user to check and send.
    /// The attachment is always the encrypted file (PDF or ZIP with the client's password); the host decides
    /// where it lives for the hand-over (never a normal folder such as Downloads) and removes it again.
    fn open_mail(&self, _mail: &MailDraft) -> Result<(), String> {
        Err("Das Mailprogramm lässt sich hier nicht öffnen.".into())
    }
}

/// A mail handed to the user's own mail program ("Als Mail öffnen").
#[derive(Debug, Clone)]
pub struct MailDraft {
    /// The practice's sender address (Einstellungen → E-Mail); the host picks that identity where it can.
    pub from: String,
    pub to: String,
    pub subject: String,
    /// Body, the practice's signature already appended.
    pub body: String,
    /// File name for the attachment, e.g. "2026-17.pdf" (letters, digits, `-`, `_`, `.` only).
    pub attachment_name: String,
    /// The encrypted file itself; never the clear PDF.
    pub attachment: Vec<u8>,
}

/// How a mail leaves the device. The default sends over SMTP ([`easyprax_docs::send`]); tests capture it.
pub trait Mailer: Send + Sync {
    fn send(&self, config: &SmtpConfig, mail: &Mail) -> Result<(), MailError>;
}

struct SmtpMailer;

impl Mailer for SmtpMailer {
    fn send(&self, config: &SmtpConfig, mail: &Mail) -> Result<(), MailError> {
        easyprax_docs::send(config, mail)
    }
}

/// Makes the connection to a sync server from its (already checked) address.
pub type Connect = Arc<dyn Fn(&str) -> Result<Arc<dyn Transport>, CoreError> + Send + Sync>;

/// The replaceable parts of the core. [`CoreOptions::default`] is what the app uses.
#[derive(Clone)]
pub struct CoreOptions {
    /// Argon2id cost for new vaults (an existing vault keeps the parameters stored in it).
    pub kdf: KdfParams,
    pub mailer: Arc<dyn Mailer>,
    pub connect: Connect,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            kdf: KdfParams::DESKTOP,
            mailer: Arc::new(SmtpMailer),
            connect: Arc::new(|url| Ok(Arc::new(HttpTransport::new(url)?) as Arc<dyn Transport>)),
        }
    }
}

pub struct Core {
    data_dir: PathBuf,
    host: Arc<dyn Host>,
    options: CoreOptions,
    state: Mutex<state::State>,
    /// One long operation at a time (sync round, finalisation, setup, pairing steps): they do their network
    /// and key-derivation work without holding `state`.
    op_lock: Mutex<()>,
    syncing: AtomicBool,
}

impl Core {
    /// `data_dir` holds `vault.json`, `practice.db` and `blobs/`; it is created when missing.
    pub fn new(data_dir: PathBuf, host: Arc<dyn Host>) -> Result<Self, CoreError> {
        Self::with_options(data_dir, host, CoreOptions::default())
    }

    /// Like [`Core::new`] with other parts plugged in (tests: tiny Argon2 cost, captured mail, a fake server).
    pub fn with_options(data_dir: PathBuf, host: Arc<dyn Host>, options: CoreOptions) -> Result<Self, CoreError> {
        util::create_private_dir(&data_dir)?;
        // An unfinished join or recovery from an earlier run is left where it is (stage "new"): its state is
        // only a claim in clear text until the vault is opened, so nothing is deleted on its word. A new
        // setup sets the old files aside; a recovery with the same passphrase continues with the same keys.
        let vault = vault::read(&data_dir)?;
        let state = state::State {
            vault,
            settings: state::Settings::load(&data_dir),
            session: None,
            generation: 0,
            last_touch: Instant::now(),
            clipboard: None,
            pairing: None,
            sync: state::SyncMem::default(),
            word_dir: None,
        };
        Ok(Self { data_dir, host, options, state: Mutex::new(state), op_lock: Mutex::new(()), syncing: AtomicBool::new(false) })
    }

    /// Runs one UI command. Blocking (Argon2, SMTP, HTTP): call it off the UI thread.
    pub fn dispatch(&self, cmd: &str, args: Value) -> Result<Value, CoreError> {
        dispatch::dispatch(self, cmd, args)
    }

    /// Called by the shell every few seconds: auto-lock, clipboard clearing, background sync.
    pub fn tick(&self) {
        devices::tick(self);
    }
}
