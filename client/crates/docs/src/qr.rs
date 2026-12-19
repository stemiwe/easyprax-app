//! QR codes as SVG (recovery sheet, pairing codes on screen).

use qrcode::render::svg;
use qrcode::{EcLevel, QrCode};

use crate::DocError;

/// The payload as a QR code: a self-contained SVG document, black on white with a quiet zone, scalable.
///
/// Error correction level M, falling back to L for long payloads. Fails only when the payload does not fit
/// into any QR code (more than about 2900 bytes).
pub fn try_qr_svg(payload: &str) -> Result<String, DocError> {
    let code = QrCode::with_error_correction_level(payload.as_bytes(), EcLevel::M)
        .or_else(|_| QrCode::with_error_correction_level(payload.as_bytes(), EcLevel::L))
        .map_err(|e| DocError::Input(format!("QR payload: {e}")))?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

/// Like [`try_qr_svg`], for payloads known to be short (pairing codes, recovery keys): returns an empty
/// string in the one case a QR code cannot be made (payload over about 2900 bytes).
pub fn qr_svg(payload: &str) -> String {
    try_qr_svg(payload).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_for_a_pairing_code() {
        let svg = qr_svg("easyprax:pair:ABCD-EFGH-JKMN-PQRS-TVWX-YZ01-2345-6789");
        assert!(svg.contains("<svg") && svg.trim_end().ends_with("</svg>"));
        assert!(svg.contains("#000000") && svg.contains("#ffffff"));
        // deterministic, and different payloads give different codes
        assert_eq!(svg, qr_svg("easyprax:pair:ABCD-EFGH-JKMN-PQRS-TVWX-YZ01-2345-6789"));
        assert_ne!(svg, qr_svg("easyprax:pair:ABCD-EFGH-JKMN-PQRS-TVWX-YZ01-2345-6780"));
    }

    #[test]
    fn hostile_payload_stays_inside_the_code() {
        let svg = qr_svg("\"><script>alert(1)</script>");
        assert!(!svg.contains("script"));
    }

    #[test]
    fn too_long_is_an_error_or_empty() {
        let long = "x".repeat(5000);
        assert!(matches!(try_qr_svg(&long), Err(DocError::Input(_))));
        assert_eq!(qr_svg(&long), "");
        assert!(!qr_svg(&"x".repeat(2000)).is_empty()); // level L still fits
    }
}
