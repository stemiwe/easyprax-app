//! Helpers for tests: read a PDF back as text, write samples for looking at.

use std::path::PathBuf;

/// Text of all pages of an unencrypted PDF, whitespace runs collapsed to one space.
pub(crate) fn pdf_text(pdf: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(pdf).expect("readable PDF");
    doc_text(&doc)
}

pub(crate) fn doc_text(doc: &lopdf::Document) -> String {
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    let text = doc.extract_text(&pages).expect("extractable text");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Writes a sample into `<workspace>/tmp/easyprax/docs/` when EASYPRAX_SAMPLES is set (for a human to look at).
pub(crate) fn sample(name: &str, bytes: &[u8]) {
    let Ok(dir) = std::env::var("EASYPRAX_SAMPLES") else { return };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("sample dir");
    std::fs::write(dir.join(name), bytes).expect("sample written");
}

/// A valid 2×1 PNG (red, blue).
pub(crate) const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x7b, 0x40, 0xe8, 0xdd, 0x00, 0x00, 0x00, 0x0d, 0x49,
    0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0x00, 0x04, 0xff, 0x01, 0x07, 0x00, 0x01, 0xff, 0xe2, 0x23, 0x9e,
    0x59, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
