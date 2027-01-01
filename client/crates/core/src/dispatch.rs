//! One match over every command of `Commands` in `client/src/lib/api.ts`: arguments in as JSON, the result out
//! in the shape of the TypeScript types.

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::blobs;
use crate::domain::{self, invoice, ListArgs};
use crate::error::{invalid, Result};
use crate::util::{b64, unb64};
use crate::vault;
use crate::Core;

fn args<T: DeserializeOwned>(value: Value) -> Result<T> {
    let value = if value.is_null() { json!({}) } else { value };
    serde_json::from_value(value).or_else(|e| invalid(format!("Ungültige Eingabe ({e}).")))
}

#[derive(Deserialize)]
struct Passphrase {
    #[serde(default)]
    passphrase: String,
}

#[derive(Deserialize)]
struct ChangePassphrase {
    #[serde(default)]
    old: String,
    #[serde(default)]
    new: String,
}

#[derive(Deserialize)]
struct Answers {
    #[serde(default)]
    answers: Map<String, Value>,
}

#[derive(Deserialize)]
struct Minutes {
    minutes: i64,
}

#[derive(Deserialize)]
struct TypeId {
    #[serde(rename = "type")]
    rtype: String,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    fields: Map<String, Value>,
}

#[derive(Deserialize)]
struct EditInvoice {
    id: String,
    #[serde(default)]
    fields: Map<String, Value>,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct BlobPut {
    #[serde(default)]
    name: String,
    #[serde(default)]
    mime: String,
    #[serde(default)]
    data: String,
    /// "file" = an attachment of a client or session (up to 20 MB); otherwise an image (5 MB).
    #[serde(default)]
    purpose: String,
}

#[derive(Deserialize)]
struct Export {
    id: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    encrypted: bool,
}

#[derive(Deserialize)]
struct ClientId {
    client_id: String,
}

#[derive(Deserialize)]
struct To {
    #[serde(default)]
    to: String,
}

#[derive(Deserialize)]
struct EmailArg {
    #[serde(default)]
    email: String,
}

#[derive(Deserialize)]
struct ServerUrl {
    #[serde(default)]
    server_url: String,
    /// One-time access code; only used the first time a new practice goes to a server that requires one.
    #[serde(default)]
    access_code: String,
}

#[derive(Deserialize)]
struct Rename {
    id: String,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
struct Accept {
    #[serde(default)]
    accept: bool,
}

#[derive(Deserialize)]
struct RevokeDevice {
    id: String,
    #[serde(default)]
    recovery_key: String,
}

#[derive(Deserialize)]
struct RecoveryKeyText {
    #[serde(default)]
    recovery_key: String,
}

pub(crate) fn dispatch(core: &Core, cmd: &str, a: Value) -> Result<Value> {
    match cmd {
        // ---- state and vault ----
        "app_state" => Ok(core.app_state()),
        "setup_begin" => core.setup_begin(args(a)?),
        "setup_info" => core.setup_info(),
        "setup_recovery_sheet" => core.setup_recovery_sheet(),
        "setup_confirm" => core.setup_confirm(&args::<Answers>(a)?.answers),
        "setup_cancel" => core.setup_cancel(),
        "unlock" => core.unlock(&args::<Passphrase>(a)?.passphrase),
        "lock" => core.lock(),
        "change_passphrase" => {
            let a: ChangePassphrase = args(a)?;
            core.change_passphrase(&a.old, &a.new)
        }
        "passphrase_strength" => Ok(serde_json::to_value(vault::strength(&args::<Passphrase>(a)?.passphrase))?),
        "set_auto_lock" => core.set_auto_lock(args::<Minutes>(a)?.minutes),
        "touch" => core.touch(),

        // ---- records ----
        "list" => {
            let a: ListArgs = args(a)?;
            core.read(|ctx| domain::list(ctx, &a))
        }
        "get" => {
            let a: TypeId = args(a)?;
            core.read(|ctx| domain::get(ctx, &a.rtype, a.id.as_deref()))
        }
        "save" => {
            let a: TypeId = args(a)?;
            core.write(|ctx| domain::save(ctx, &a.rtype, a.id.as_deref(), &a.fields))
        }
        "remove" => {
            let a: TypeId = args(a)?;
            let Some(id) = a.id.as_deref().filter(|i| !i.is_empty()) else { return invalid("Die Kennung des Eintrags fehlt.") };
            core.write(|ctx| domain::remove(ctx, &a.rtype, id))
        }
        "blob_put" => {
            let a: BlobPut = args(a)?;
            let Some(data) = unb64(&a.data) else { return invalid("Die Datei ließ sich nicht lesen.") };
            let max = if a.purpose == "file" { blobs::MAX_FILE_BYTES } else { blobs::MAX_UPLOAD_BYTES };
            core.write(|ctx| Ok(blobs::public_ref(&blobs::put_upload(ctx.conn(), ctx.data_dir, a.name.trim(), a.mime.trim(), &data, max)?)))
        }
        "blob_get" => {
            let (bytes, reference) = core.blob_bytes(&args::<Id>(a)?.id)?;
            Ok(json!({
                "data": b64(&bytes),
                "mime": reference.get("mime").and_then(Value::as_str).unwrap_or(""),
                "name": reference.get("name").and_then(Value::as_str).unwrap_or(""),
            }))
        }

        // ---- data import ----
        "import_preview" => core.import_preview(&args(a)?),
        "import_run" => core.import_run(&args(a)?),
        "import_word_folder" => core.import_word_folder(&args(a)?),
        "import_word_preview" => core.import_word_preview(&args(a)?),
        "import_word_run" => core.import_word_run(&args(a)?),
        "payment_preview" => core.payment_preview(&args(a)?),
        "payment_run" => core.payment_run(&args(a)?),
        "delete_all_data" => core.delete_all_data(&args(a)?),

        "client_destroy" => core.client_destroy(&args(a)?),

        // ---- invoices ----
        "invoice_defaults" => {
            let a: invoice::DefaultsArgs = args(a)?;
            core.read(|ctx| Ok(serde_json::to_value(invoice::defaults(ctx, &a)?)?))
        }
        "invoice_pdf" => core.invoice_pdf(&args::<Id>(a)?.id),
        "invoice_mail_preview" => {
            let a: Id = args(a)?;
            core.read(|ctx| crate::invoices::mail_preview(ctx, &a.id))
        }
        "invoice_edit" => {
            let a: EditInvoice = args(a)?;
            core.invoice_edit(&a.id, &a.fields)
        }
        "invoice_finalize" => core.invoice_finalize(&args::<Id>(a)?.id),
        "invoice_cancel" => core.invoice_cancel(&args(a)?),
        "invoice_send" => core.invoice_send(&args(a)?),
        "invoice_mail_open" => core.invoice_mail_open(&args(a)?),
        "invoice_set_paid" => {
            let a: invoice::PaidArgs = args(a)?;
            core.write(|ctx| Ok(Value::Object(invoice::set_paid(ctx, &a)?)))
        }
        "invoice_export" => {
            let a: Export = args(a)?;
            core.invoice_export(&a.id, &a.path, a.encrypted)
        }
        // ---- reminders (Zahlungserinnerungen) ----
        "reminder_create" => core.reminder_create(&args(a)?),
        "reminder_pdf" => core.reminder_pdf(&args::<Id>(a)?.id),
        "reminder_export" => core.reminder_export(&args(a)?),
        "reminder_mail_preview" => core.reminder_mail_preview(&args::<Id>(a)?.id),
        "reminder_send" => core.reminder_send(&args(a)?),
        "reminder_mail_open" => core.reminder_mail_open(&args::<Id>(a)?.id),
        "file_export" => {
            let a: Export = args(a)?;
            core.file_export(&a.id, &a.path)
        }
        // ---- session notes of a client (PDF) ----
        "client_notes_pdf" => core.client_notes_pdf(&args(a)?),
        "client_notes_export" => core.client_notes_export(&args(a)?),
        // ---- letters: Zeitbestätigung, Informationen, Leistungsnachweis ----
        "session_time_confirmation" => core.session_time_confirmation(&args(a)?),
        "client_info_pdf" => core.client_info_pdf(&args(a)?),
        "client_info_send" => core.client_info_send(&args(a)?),
        "client_info_mail_open" => core.client_info_mail_open(&args(a)?),
        "client_statement_pdf" => core.client_statement_pdf(&args(a)?),
        "client_statement_export" => core.client_statement_export(&args(a)?),
        "copy_invoice_password" => core.copy_invoice_password(&args::<ClientId>(a)?.client_id),
        "smtp_test" => core.smtp_test(&args::<To>(a)?.to),
        "smtp_detect" => core.smtp_detect(&args::<EmailArg>(a)?.email),
        "spellcheck_check" => core.spellcheck_check(&args(a)?),
        "spellcheck_autocorrect" => core.spellcheck_autocorrect(&args(a)?),

        // ---- finance ----
        "finance_summary" => core.finance_summary(&args(a)?),
        "finance_vat" => core.finance_vat(&args(a)?),
        "finance_book_recurring" => core.finance_book_recurring(&args(a)?),
        "finance_next_income_number" => core.finance_next_income_number(&args(a)?),
        "finance_export_xlsx" => core.finance_export_xlsx(&args(a)?),
        "finance_trips_pdf" => core.finance_trips_pdf(&args(a)?),
        "finance_trips_export" => core.finance_trips_export(&args(a)?),
        "finance_bank_preview" => core.finance_bank_preview(&args(a)?),
        "finance_bank_import" => core.finance_bank_import(&args(a)?),

        // ---- reports, status psychicus, insurer applications & reminders ----
        "report_prefill" => core.report_prefill(&args(a)?),
        "report_finalize" => core.report_finalize(&args(a)?),
        "report_pdf" => core.report_pdf(&args(a)?),
        "report_export" => core.report_export(&args(a)?),
        "status_compose" => core.status_compose(&args(a)?),
        "application_pdf" => core.application_pdf(&args(a)?),
        "application_export" => core.application_export(&args(a)?),
        "reports_reminders" => core.reports_reminders(&args(a)?),

        // ---- waitlist, chronology & notes text ----
        "waitlist_convert" => core.waitlist_convert(&args(a)?),
        "waitlist_reorder" => core.waitlist_reorder(&args(a)?),
        "client_chronology" => core.client_chronology(&args(a)?),
        "client_notes_text" => core.client_notes_text(&args(a)?),

        // ---- sync and devices ----
        "sync_status" => core.sync_status(),
        "sync_configure" => {
            let a = args::<ServerUrl>(a)?;
            core.sync_configure(&a.server_url, &a.access_code)
        }
        "sync_now" => core.sync_now(),
        "sync_compact" => core.sync_compact(),
        "devices" => core.devices(),
        "device_rename" => {
            let a: Rename = args(a)?;
            core.device_rename(&a.id, &a.label)
        }
        "device_revoke" => {
            let a: RevokeDevice = args(a)?;
            core.device_revoke(&a.id, &a.recovery_key)
        }
        "rotate_key" => core.rotate_key(&args::<RecoveryKeyText>(a)?.recovery_key),
        "pairing_start" => core.pairing_start(),
        "pairing_state" => core.pairing_state(),
        "pairing_confirm" => core.pairing_confirm(args::<Accept>(a)?.accept),
        "pairing_cancel" => core.pairing_cancel(),
        "pairing_join" => core.pairing_join(args(a)?),
        "recover" => core.recover(args(a)?),
        "recovery_key_check" => Ok(crate::setup::recovery_key_check(&args::<RecoveryKeyText>(a)?.recovery_key)),

        // ---- export & encrypted backup ----
        "export_data" => core.export_data(&args(a)?),
        "backup_status" => core.backup_status(),
        "backup_create" => core.backup_create(&args(a)?),
        "backup_list" => core.backup_list(),
        "backup_download" => core.backup_download(&args(a)?),
        "backup_auto_run" => core.backup_auto_run(),
        "backup_restore" => core.backup_restore(&args(a)?),

        // ---- calendar ----
        "appointment_save_series" => core.appointment_save_series(&args(a)?),
        "appointment_remove_series" => core.appointment_remove_series(&args(a)?),
        "calendar_ics" => core.calendar_ics(&args(a)?),
        "calendar_export" => core.calendar_export(&args(a)?),
        "appointment_mail_preview" => core.appointment_mail_preview(&args(a)?),
        "appointment_mail_send" => core.appointment_mail_send(&args(a)?),
        "calendar_reminders_due" => core.calendar_reminders_due(),
        "calendar_reminders_send" => core.calendar_reminders_send(&args(a)?),

        // ---- video links (meet.easyprax.at v2) ----
        "video_status" => core.video_status(),
        "video_client_create" => core.video_client_create(&args(a)?),
        "video_client_remove" => core.video_client_remove(&args(a)?),
        "video_client_send" => core.video_client_send(&args(a)?),
        "video_room_create" => core.video_room_create(&args(a)?),
        "video_room_remove" => core.video_room_remove(&args(a)?),
        "video_rotate_key" => core.video_rotate_key(),

        // ---- device security ----
        "disk_check" => core.disk_check(false),
        "disk_check_ack" => core.disk_check(true),

        _ => invalid(format!("Unbekannter Befehl: {cmd}")),
    }
}
