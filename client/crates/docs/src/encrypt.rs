//! AES-256 password protection of a PDF, as today's app does with pypdf (`algorithm="AES-256"`).
//!
//! Standard security handler, V 5 / R 6 (ISO 32000-2, 7.6.4.3–7.6.4.4), crypt filter AESV3: every string and
//! stream is encrypted with AES-256-CBC under one random file key and a random IV each; the file key is
//! wrapped by the user and the owner password through the iterated SHA-256/384/512 hash (Algorithm 2.B).
//! lopdf 0.47 implements all of this (`EncryptionVersion::V5`); this module chooses the parameters, makes
//! the keys and keeps the output free of anything that would stay readable.

use std::collections::BTreeMap;
use std::sync::Arc;

use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Document, EncryptionState, EncryptionVersion, Object, Permissions};

use crate::DocError;

fn random<const N: usize>() -> Result<[u8; N], DocError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| DocError::Pdf(format!("no random numbers: {e}")))?;
    Ok(bytes)
}

fn err(e: impl std::fmt::Display) -> DocError {
    DocError::Pdf(e.to_string())
}

/// The PDF, encrypted so that any ordinary viewer asks for `user_password` before showing it.
///
/// The owner password is random and thrown away; permissions are not restricted (the password is the
/// protection). Metadata is encrypted too. `pdf` must be an unencrypted PDF; the password must not be empty
/// (an empty user password would open without asking).
pub fn encrypt_pdf(pdf: &[u8], user_password: &str) -> Result<Vec<u8>, DocError> {
    if user_password.is_empty() {
        return Err(DocError::Input("the PDF password is empty".into()));
    }
    let mut doc = Document::load_mem(pdf).map_err(err)?;
    if doc.is_encrypted() || doc.trailer.has(b"Encrypt") {
        return Err(DocError::Pdf("the PDF is already encrypted".into()));
    }

    // lopdf has unpacked object streams into plain objects and writes a classic cross-reference table, so the
    // containers of the input are dead weight. Drop them: a cross-reference stream is never encrypted, and
    // nothing of the original structure should stay behind in clear.
    doc.objects.retain(|_, object| {
        !object.as_stream().is_ok_and(|s| s.dict.has_type(b"ObjStm") || s.dict.has_type(b"XRef"))
    });
    for key in [&b"XRefStm"[..], b"Prev", b"Type", b"W", b"Index", b"Filter", b"DecodeParms", b"Length"] {
        doc.trailer.remove(key);
    }
    // Viewers expect a file identifier next to /Encrypt.
    if !doc.trailer.has(b"ID") {
        let id = random::<16>()?.to_vec();
        doc.trailer.set(
            "ID",
            Object::Array(vec![
                Object::String(id.clone(), lopdf::StringFormat::Hexadecimal),
                Object::String(id, lopdf::StringFormat::Hexadecimal),
            ]),
        );
    }
    // AESV3 belongs to PDF 2.0 (and to 1.7 with Adobe's extension level 8); say at least 1.7.
    if matches!(doc.version.as_str(), "1.0" | "1.1" | "1.2" | "1.3" | "1.4" | "1.5" | "1.6") {
        doc.version = "1.7".to_string();
    }

    let file_key = random::<32>()?;
    let owner_password: String = random::<24>()?.iter().map(|b| format!("{b:02x}")).collect();
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &file_key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: &owner_password,
        user_password,
        permissions: Permissions::all(),
    })
    // The only thing that can fail here is the password preparation (SASLprep, as the standard demands):
    // characters outside Unicode 3.2 such as emoji are not allowed in a PDF password.
    .map_err(|e| DocError::Input(format!("the PDF password cannot be used ({e})")))?;
    doc.encrypt(&state).map_err(err)?;

    let mut out = Vec::with_capacity(pdf.len() + pdf.len() / 8 + 4096);
    doc.save_to(&mut out).map_err(err)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invoice::tests::transfer;
    use crate::invoice_pdf;
    use crate::testutil::{doc_text, sample};
    use lopdf::LoadOptions;
    use std::io::Write;
    use std::process::{Command, Stdio};

    const PASSWORD: &str = "k7mp-Zr4q-9xTb";

    fn find(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn opens_with_the_right_password_only() {
        let plain = invoice_pdf(&transfer()).unwrap();
        let encrypted = encrypt_pdf(&plain, PASSWORD).unwrap();
        sample("invoice_encrypted.pdf", &encrypted);

        // lopdf reads the objects of an encrypted file only when given the password
        let locked = Document::load_mem(&encrypted).unwrap();
        assert!(locked.is_encrypted());
        assert!(locked.get_pages().is_empty());
        assert!(locked.authenticate_user_password(PASSWORD).is_ok());
        for wrong in ["wrong", "", &PASSWORD.to_uppercase(), &PASSWORD[1..]] {
            assert!(locked.authenticate_user_password(wrong).is_err(), "{wrong:?}");
            assert!(locked.authenticate_owner_password(wrong).is_err(), "{wrong:?}");
            let opened = Document::load_mem_with_options(&encrypted, LoadOptions::with_password(wrong));
            assert!(opened.map(|d| d.get_pages().is_empty()).unwrap_or(true), "{wrong:?} opened the file");
        }
        assert!(locked.authenticate_owner_password(PASSWORD).is_err());
        let doc = Document::load_mem_with_options(&encrypted, LoadOptions::with_password(PASSWORD)).unwrap();
        assert_eq!(doc.get_pages().len(), 1);
        let text = doc_text(&doc);
        assert!(text.contains("Rechnung Nr. 2026017") && text.contains("Mag. Nina Beispiel") && text.contains("€ 160,00"), "{text}");
    }

    #[test]
    fn handler_is_r6_aes256_and_nothing_stays_readable() {
        let plain = invoice_pdf(&transfer()).unwrap();
        let encrypted = encrypt_pdf(&plain, PASSWORD).unwrap();
        let doc = Document::load_mem(&encrypted).unwrap();
        let dict = doc.get_encrypted().unwrap();
        assert_eq!(dict.get(b"Filter").unwrap().as_name().unwrap(), b"Standard");
        assert_eq!(dict.get(b"V").unwrap().as_i64().unwrap(), 5);
        assert_eq!(dict.get(b"R").unwrap().as_i64().unwrap(), 6);
        assert_eq!(dict.get(b"Length").unwrap().as_i64().unwrap(), 256);
        assert_eq!(dict.get(b"StmF").unwrap().as_name().unwrap(), b"StdCF");
        assert_eq!(dict.get(b"StrF").unwrap().as_name().unwrap(), b"StdCF");
        let cf = dict.get(b"CF").unwrap().as_dict().unwrap().get(b"StdCF").unwrap().as_dict().unwrap();
        assert_eq!(cf.get(b"CFM").unwrap().as_name().unwrap(), b"AESV3");
        for (key, len) in [(&b"U"[..], 48), (b"O", 48), (b"UE", 32), (b"OE", 32), (b"Perms", 16)] {
            assert_eq!(dict.get(key).unwrap().as_str().unwrap().len(), len, "{}", String::from_utf8_lossy(key));
        }
        assert!(dict.get(b"EncryptMetadata").map(|v| v.as_bool().unwrap()).unwrap_or(true));
        assert!(doc.trailer.has(b"ID"));

        // strings known from the plaintext (document title, producer) are gone from the raw bytes
        assert!(find(&plain, b"Typst") || find(&plain, b"typst") || !find(&plain, b"Producer"));
        for needle in [&b"Typst"[..], b"Rechnung", b"2026017", b"Beispiel", b"Muster", b"ObjStm", b"/XRef"] {
            assert!(!find(&encrypted, needle), "{} readable in the encrypted file", String::from_utf8_lossy(needle));
        }
    }

    #[test]
    fn every_call_uses_fresh_keys() {
        let plain = invoice_pdf(&transfer()).unwrap();
        let a = encrypt_pdf(&plain, PASSWORD).unwrap();
        let b = encrypt_pdf(&plain, PASSWORD).unwrap();
        assert_ne!(a, b);
        let key = |bytes: &[u8]| {
            let doc = Document::load_mem(bytes).unwrap();
            let state = EncryptionState::decode(&doc, PASSWORD).unwrap();
            state.file_encryption_key().to_vec()
        };
        assert_eq!(key(&a).len(), 32);
        assert_ne!(key(&a), key(&b));
    }

    #[test]
    fn passwords_with_umlauts_and_spaces() {
        let plain = invoice_pdf(&transfer()).unwrap();
        assert!(matches!(encrypt_pdf(&plain, "🙂 Übung"), Err(DocError::Input(_))));
        for password in ["Größe 12 €", "p w", "ÄÖÜäöüß-ñ-Ж"] {
            let encrypted = encrypt_pdf(&plain, password).unwrap();
            assert!(Document::load_mem(&encrypted).unwrap().authenticate_user_password("Grosse 12").is_err());
            let doc = Document::load_mem_with_options(&encrypted, LoadOptions::with_password(password)).unwrap();
            assert!(doc_text(&doc).contains("2026017"));
        }
    }

    #[test]
    fn refuses_bad_input() {
        let plain = invoice_pdf(&transfer()).unwrap();
        assert!(matches!(encrypt_pdf(&plain, ""), Err(DocError::Input(_))));
        assert!(matches!(encrypt_pdf(b"not a pdf", PASSWORD), Err(DocError::Pdf(_))));
        assert!(matches!(encrypt_pdf(b"", PASSWORD), Err(DocError::Pdf(_))));
        let once = encrypt_pdf(&plain, PASSWORD).unwrap();
        assert!(matches!(encrypt_pdf(&once, PASSWORD), Err(DocError::Pdf(_))));
    }

    const VENV_PYTHON: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../.venv/bin/python");

    /// Independent check with pypdf (the library today's app encrypts with): open with the password, read
    /// the text, find the invoice number; a wrong password must not open it. Needs the Django project's venv:
    /// `cargo test -p easyprax-docs -- --ignored`.
    #[test]
    #[ignore = "needs the Django project's venv with pypdf"]
    fn pypdf_opens_it_with_the_password() {
        const SCRIPT: &str = r#"
import io, sys
from pypdf import PdfReader
data = sys.stdin.buffer.read()
password = sys.argv[1]
r = PdfReader(io.BytesIO(data))
assert r.is_encrypted, "not encrypted"
try:
    r.pages[0].extract_text()
    raise SystemExit("readable without password")
except SystemExit:
    raise
except Exception:
    pass
assert int(r.decrypt("wrong password")) == 0, "wrong password accepted"
assert int(r.decrypt("")) == 0, "empty password accepted"
assert int(r.decrypt(password)) == 1, "user password refused (1 = user, 2 = owner)"
enc = r.trailer["/Encrypt"]
assert enc["/V"] == 5 and enc["/R"] == 6 and enc["/Length"] == 256, dict(enc)
assert enc["/CF"]["/StdCF"]["/CFM"] == "/AESV3"
text = "\n".join(p.extract_text() for p in r.pages)
sys.stdout.write(text)
sys.stdout.write("\nTITLE=" + str(r.metadata.title if r.metadata else None))
"#;
        let plain = invoice_pdf(&transfer()).unwrap();
        for password in [PASSWORD, "Größe 12 €"] {
            let encrypted = encrypt_pdf(&plain, password).unwrap();
            let mut child = Command::new(VENV_PYTHON)
                .args(["-I", "-c", SCRIPT, password])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("venv python starts");
            child.stdin.take().unwrap().write_all(&encrypted).unwrap();
            let out = child.wait_with_output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "pypdf: {}", String::from_utf8_lossy(&out.stderr));
            assert!(text.contains("2026017"), "invoice number not in: {text}");
            assert!(text.contains("Mag. Nina Beispiel") && text.contains("160,00"), "{text}");
            assert!(text.contains("TITLE=Rechnung Nr. 2026017"), "metadata not decrypted: {text}");
        }
    }

    /// Independent check with poppler (`pdftotext`, the engine of Okular and Evince), if installed.
    #[test]
    #[ignore = "needs pdftotext (poppler-utils)"]
    fn poppler_opens_it_with_the_password() {
        let plain = invoice_pdf(&transfer()).unwrap();
        let encrypted = encrypt_pdf(&plain, PASSWORD).unwrap();
        let run = |args: &[&str]| {
            let mut child = Command::new("pdftotext")
                .args(args)
                .args(["-", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("pdftotext starts");
            child.stdin.take().unwrap().write_all(&encrypted).unwrap();
            child.wait_with_output().unwrap()
        };
        let ok = run(&["-upw", PASSWORD]);
        let text = String::from_utf8_lossy(&ok.stdout);
        assert!(ok.status.success() && text.contains("Rechnung Nr. 2026017"), "{text} {}", String::from_utf8_lossy(&ok.stderr));
        let wrong = run(&["-upw", "wrong"]);
        assert!(!wrong.status.success() && wrong.stdout.is_empty());
        let none = run(&[]);
        assert!(!none.status.success() && none.stdout.is_empty());
    }
}
