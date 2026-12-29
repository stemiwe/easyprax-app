//! easyPrax 2: documents and mail.
//!
//! Pure library functions: no global mutable state, no temp files, nothing written to disk, no external
//! programs. PDFs are typeset with Typst from templates and fonts compiled into the binary.
//!
//! - [`invoice_pdf`]: the invoice, laid out and worded like today's Django app.
//! - [`encrypt_pdf`]: AES-256 password protection (what the client gets by mail).
//! - [`recovery_sheet_pdf`], [`qr_svg`]: the printed recovery key; QR codes for pairing.
//! - [`build_message`], [`send`]: the invoice mail over the practice's SMTP mailbox.

mod application;
mod encrypt;
mod header;
mod invoice;
mod letter;
mod mail;
mod notes;
mod qr;
mod recovery;
mod reminder;
mod report;
mod rich;
mod statement;
mod trips;
mod typeset;

pub use application::{render_application, ApplicationData};
pub use encrypt::encrypt_pdf;
pub use header::PracticeHeader;
pub use invoice::{default_service, invoice_pdf, invoice_pdf_ext, InvoiceDoc, InvoiceExtras, InvoiceKind, Payment, Recipient};
pub use typeset::INVOICE_FONTS;
pub use mail::{build_message, send, Attachment, Mail, MailError, SmtpConfig, SmtpSecurity};
pub use qr::{qr_svg, try_qr_svg};
pub use letter::{letter_pdf, LetterDoc};
pub use notes::{notes_pdf, NotesDoc, NotesSession};
pub use recovery::{recovery_sheet_pdf, RecoverySheet};
pub use reminder::{reminder_title, render_reminder, ReminderData};
pub use report::{render_report, ReportData};
pub use statement::{render_statement, StatementData, StatementRow, StatementSummaryRow};
pub use trips::{render_trips, TripRow, TripsData};

/// Why a document could not be made.
#[derive(Debug, thiserror::Error)]
pub enum DocError {
    /// A value in the input is unusable (says which, in English; a programming or data error).
    #[error("invalid input: {0}")]
    Input(String),
    /// An image is neither PNG nor JPEG, or cannot be decoded.
    #[error("unusable image: {0}")]
    Image(String),
    /// Typst refused the document (messages of all diagnostics).
    #[error("typesetting failed: {0}")]
    Typeset(String),
    /// Reading, encrypting or writing the PDF failed.
    #[error("PDF error: {0}")]
    Pdf(String),
}

pub type Result<T, E = DocError> = std::result::Result<T, E>;

#[cfg(test)]
pub(crate) mod testutil;
