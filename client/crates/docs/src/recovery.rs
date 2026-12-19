//! The printed recovery sheet (design section 4, "Recovery key").

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::qr::try_qr_svg;
use crate::typeset::pdf;
use crate::DocError;

const TEMPLATE: &str = include_str!("recovery.typ");

/// What is printed on the recovery sheet.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RecoverySheet {
    /// Name of the practice as the user typed it.
    pub practice_name: String,
    /// Day the key was made, formatted `TT.MM.JJJJ`.
    pub date: String,
    /// Practice id on the sync server (UUID), printed small so support can tell sheets apart.
    pub practice_id: String,
    /// The recovery key in its typed form: 14 groups of 4 characters, separated by spaces or hyphens
    /// (e.g. `ABCD-EFGH-…`). Printed as two rows of seven groups.
    pub key: String,
    /// Content of the QR code, exactly as the app's "scan recovery key" reads it. The caller decides the
    /// format; it is not printed as text.
    pub qr_payload: String,
}

/// The sheet as a one-page A4 PDF. It holds the key in clear: show it for printing, never store it.
pub fn recovery_sheet_pdf(sheet: &RecoverySheet) -> Result<Vec<u8>, DocError> {
    let groups: Vec<&str> = sheet.key.split(|c: char| c.is_whitespace() || c == '-').filter(|g| !g.is_empty()).collect();
    if groups.len() != 14 || groups.iter().any(|g| g.chars().count() != 4 || !g.chars().all(|c| c.is_ascii_alphanumeric())) {
        return Err(DocError::Input("recovery key must be 14 groups of 4 letters or digits".into()));
    }
    if sheet.qr_payload.is_empty() {
        return Err(DocError::Input("QR payload is empty".into()));
    }
    let qr = try_qr_svg(&sheet.qr_payload)?;
    let data = json!({
        "practice_name": sheet.practice_name,
        "date": sheet.date,
        "practice_id": sheet.practice_id,
        "groups": groups,
    });
    let data = serde_json::to_vec(&data).map_err(|e| DocError::Input(e.to_string()))?;
    pdf(TEMPLATE, vec![("data.json".into(), data), ("qr.svg".into(), qr.into_bytes())])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample};

    const KEY: &str = "7K2M-9QXA-B4TN-0PRS-ZD3F-GH5J-W8VY-C6E1-MMKQ-2R7T-XA9B-N4P0-S3ZD-F5GH";

    fn sheet() -> RecoverySheet {
        RecoverySheet {
            practice_name: "Praxis Mag. Maria Muster".into(),
            date: "23.11.2026".into(),
            practice_id: "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b".into(),
            key: KEY.into(),
            qr_payload: format!("easyprax-recovery:v1:{}", KEY.replace('-', "")),
        }
    }

    #[test]
    fn one_page_with_key_and_instructions() {
        let pdf = recovery_sheet_pdf(&sheet()).unwrap();
        sample("recovery_sheet.pdf", &pdf);
        assert_eq!(lopdf::Document::load_mem(&pdf).unwrap().get_pages().len(), 1);
        let text = pdf_text(&pdf);
        for part in [
            "Wiederherstellungsschlüssel",
            "Praxis Mag. Maria Muster",
            "23.11.2026",
            "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b",
            "Mit Wiederherstellungsschlüssel einrichten",
            "Bewahren Sie dieses Blatt bei Ihren wichtigen Papieren auf. Nicht fotografieren, nicht digital speichern.",
            "kann niemand Ihre Daten wiederherstellen",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
        for group in KEY.split('-') {
            assert!(text.contains(group), "missing group {group}");
        }
        // the QR payload is only in the code, not printed
        assert!(!text.contains("easyprax-recovery"));
    }

    #[test]
    fn key_may_be_separated_by_spaces_and_must_be_complete() {
        let spaced = RecoverySheet { key: KEY.replace('-', " "), ..sheet() };
        assert!(recovery_sheet_pdf(&spaced).is_ok());
        for bad in ["", "ABCD-EFGH", &KEY[..KEY.len() - 1], &format!("{KEY}-ABCD"), &KEY.replace('7', "#")] {
            let s = RecoverySheet { key: bad.to_string(), ..sheet() };
            assert!(matches!(recovery_sheet_pdf(&s), Err(DocError::Input(_))), "{bad}");
        }
        assert!(matches!(recovery_sheet_pdf(&RecoverySheet { qr_payload: String::new(), ..sheet() }), Err(DocError::Input(_))));
    }

    #[test]
    fn hostile_practice_name_is_literal() {
        let name = "#import \"x\" ]* $a$ \\ @b <c> _d_";
        let s = RecoverySheet { practice_name: name.into(), ..sheet() };
        let text = pdf_text(&recovery_sheet_pdf(&s).unwrap());
        let squeeze = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        assert!(squeeze(&text).contains(&squeeze(name)), "{text}");
    }
}
