//! Mileage & per-diem log PDF ("Fahrtenbuch", landscape A4, zero client names).

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::header::tenths_text;
use crate::invoice::money;
use crate::typeset::pdf;
use crate::DocError;

const TEMPLATE: &str = include_str!("trips.typ");

/// One trip entry in [`TripsData`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TripRow {
    pub date: String,
    pub route: String,
    pub purpose: String,
    /// Distance in tenths of a km (e.g. `125` -> `"12,5"`, `400` -> `"40"`).
    pub km_tenths: u32,
    /// Rate per km in cents (e.g. `50` -> `"0,50"`).
    pub rate_cents: i64,
    /// Kilometergeld in cents.
    pub km_money_cents: i64,
    /// Optional trip time range, e.g. `"08:00–17:30"`.
    pub time_str: String,
    /// Per-diem (Taggeld) in cents.
    pub per_diem_cents: i64,
}

/// Input data for [`render_trips`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TripsData {
    pub practice_name: String,
    pub year: i32,
    pub created_date: String,
    pub rows: Vec<TripRow>,
    pub total_km_tenths: u32,
    pub total_km_money_cents: i64,
    pub total_per_diem_cents: i64,
    /// Footnote explaining the Austrian per-diem (Taggeld) rule.
    pub per_diem_note: String,
}

/// Renders the annual mileage log (Fahrtenbuch) as a landscape A4 PDF.
pub fn render_trips(data: &TripsData) -> Result<Vec<u8>, DocError> {
    let rows: Vec<_> = data
        .rows
        .iter()
        .map(|r| {
            let show_per_diem = !r.time_str.trim().is_empty() || r.per_diem_cents != 0;
            json!({
                "date": r.date.trim(),
                "route": r.route.trim(),
                "purpose": r.purpose.trim(),
                "km": tenths_text(r.km_tenths),
                "rate": money(r.rate_cents),
                "km_money": money(r.km_money_cents),
                "time_str": r.time_str.trim(),
                "per_diem": if show_per_diem { money(r.per_diem_cents) } else { String::new() },
            })
        })
        .collect();

    let trip_count_label = match data.rows.len() {
        1 => "1 Fahrt".to_string(),
        n => format!("{n} Fahrten"),
    };

    let payload = json!({
        "practice_name": data.practice_name.trim(),
        "year": data.year,
        "created_date": data.created_date.trim(),
        "rows": rows,
        "trip_count_label": trip_count_label,
        "total_km": tenths_text(data.total_km_tenths),
        "total_km_money": money(data.total_km_money_cents),
        "total_per_diem": money(data.total_per_diem_cents),
        "per_diem_note": data.per_diem_note.trim(),
    });
    let bytes = serde_json::to_vec(&payload).map_err(|e| DocError::Input(e.to_string()))?;
    pdf(TEMPLATE, vec![("data.json".into(), bytes)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{pdf_text, sample};

    #[test]
    fn trips_pdf_renders_landscape_table_totals_and_footnote() {
        let data = TripsData {
            practice_name: "Praxis Mag. Maria Muster".into(),
            year: 2026,
            created_date: "31.12.2026".into(),
            rows: vec![
                TripRow {
                    date: "14.03.2026".into(),
                    route: "Wien – Graz – Wien".into(),
                    purpose: "Fortbildung Systemische Therapie".into(),
                    km_tenths: 4005,
                    rate_cents: 50,
                    km_money_cents: 20025,
                    time_str: "07:30–19:00".into(),
                    per_diem_cents: 3000,
                },
                TripRow {
                    date: "22.05.2026".into(),
                    route: "Wien – St. Pölten – Wien".into(),
                    purpose: "Supervision".into(),
                    km_tenths: 1300,
                    rate_cents: 50,
                    km_money_cents: 6500,
                    time_str: String::new(),
                    per_diem_cents: 0,
                },
            ],
            total_km_tenths: 5305,
            total_km_money_cents: 26525,
            total_per_diem_cents: 3000,
            per_diem_note: "Taggeld gemäß § 26 Z 4 EStG: 30,00 € pro 24 Stunden, 1/12 pro angefangener Stunde ab über 3 Stunden.".into(),
        };
        let pdf = render_trips(&data).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        sample("trips_2026.pdf", &pdf);

        // Verify landscape MediaBox (width > height)
        let doc = lopdf::Document::load_mem(&pdf).unwrap();
        let first_page_id = *doc.get_pages().values().next().unwrap();
        let page_dict = doc.get_dictionary(first_page_id).unwrap();
        let media_box = page_dict.get(b"MediaBox").unwrap().as_array().unwrap();
        let w = media_box[2].as_float().unwrap_or_else(|_| media_box[2].as_i64().unwrap() as f32);
        let h = media_box[3].as_float().unwrap_or_else(|_| media_box[3].as_i64().unwrap() as f32);
        assert!(w > h, "expected landscape A4, got {w} x {h}");

        let text = pdf_text(&pdf);
        for part in [
            "Praxis Mag. Maria Muster",
            "Fahrtenbuch 2026",
            "Stand 31.12.2026",
            "14.03.2026",
            "Wien – Graz – Wien",
            "Fortbildung Systemische Therapie",
            "400,5",
            "0,50",
            "200,25",
            "07:30–19:00",
            "30,00",
            "Summe",
            "2 Fahrten",
            "530,5",
            "265,25",
            "Taggeld gemäß § 26 Z 4 EStG",
        ] {
            assert!(text.contains(part), "missing {part:?} in: {text}");
        }
    }

    #[test]
    fn empty_trips_year_renders_notice() {
        let data = TripsData { year: 2026, created_date: "01.01.2026".into(), ..Default::default() };
        let pdf = render_trips(&data).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        assert!(pdf_text(&pdf).contains("Keine Fahrten in diesem Jahr."));
    }
}
