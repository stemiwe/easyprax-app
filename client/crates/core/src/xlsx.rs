//! Minimal, zero-extra-dependency OOXML (`.xlsx`) writer built directly on `zip` and `chrono`.
//!
//! Produces standard Excel / LibreOffice Calc workbooks in memory with:
//! - multiple named worksheets, column widths, optional frozen header row (`A2`)
//! - bold headers/totals, currency (`#,##0.00`), 1- and 2-decimal numbers, integers, and Excel date serials (`dd.mm.yyyy`)
//! - inline strings with XML escaping and spreadsheet formula-injection neutralization (`=`, `+`, `-`, `@`, `\t`, `\r`).

use std::fmt::Write as _;
use std::io::{Cursor, Write};

use chrono::NaiveDate;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::{internal, Result};

/// One cell in an `.xlsx` worksheet.
#[derive(Debug, Clone)]
pub(crate) enum Cell {
    Empty,
    Text(String),
    BoldText(String),
    Int(i64),
    BoldInt(i64),
    /// Monetary amount in cents (written as EUR float with `#,##0.00`).
    Money(i64),
    BoldMoney(i64),
    /// 1-decimal number (e.g. km with `#,##0.0`).
    Dec1(f64),
    BoldDec1(f64),
    /// 2-decimal number (e.g. hours with `0.00`).
    Dec2(f64),
    /// `YYYY-MM-DD` written as an Excel date serial formatted `dd.mm.yyyy`.
    Date(String),
}

/// One worksheet inside a [`Workbook`].
#[derive(Debug, Clone)]
pub(crate) struct Sheet {
    pub(crate) name: String,
    pub(crate) widths: Vec<f64>,
    pub(crate) freeze_top_row: bool,
    pub(crate) rows: Vec<Vec<Cell>>,
}

/// An in-memory `.xlsx` workbook.
#[derive(Debug, Default)]
pub(crate) struct Workbook {
    sheets: Vec<Sheet>,
}

impl Workbook {
    pub(crate) fn new() -> Self {
        Self { sheets: Vec::new() }
    }

    pub(crate) fn add_sheet(&mut self, sheet: Sheet) {
        self.sheets.push(sheet);
    }

    /// Renders the workbook to `.xlsx` bytes in memory.
    pub(crate) fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.sheets.is_empty() {
            return Err(internal("leere Arbeitsmappe"));
        }
        let mut buf = Cursor::new(Vec::new());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        {
            let mut zip = ZipWriter::new(&mut buf);
            write_entry(&mut zip, opts, "[Content_Types].xml", &content_types(self.sheets.len()))?;
            write_entry(&mut zip, opts, "_rels/.rels", ROOT_RELS)?;
            write_entry(&mut zip, opts, "xl/workbook.xml", &workbook_xml(&self.sheets))?;
            write_entry(&mut zip, opts, "xl/_rels/workbook.xml.rels", &workbook_rels(self.sheets.len()))?;
            write_entry(&mut zip, opts, "xl/styles.xml", STYLES_XML)?;
            for (idx, sheet) in self.sheets.iter().enumerate() {
                let path = format!("xl/worksheets/sheet{}.xml", idx + 1);
                write_entry(&mut zip, opts, &path, &sheet_xml(sheet, idx == 0))?;
            }
            zip.finish().map_err(|e| internal(format!("XLSX-ZIP ({e})")))?;
        }
        Ok(buf.into_inner())
    }
}

fn write_entry(zip: &mut ZipWriter<&mut Cursor<Vec<u8>>>, opts: SimpleFileOptions, path: &str, body: &str) -> Result<()> {
    zip.start_file(path, opts).map_err(|e| internal(format!("XLSX ({e})")))?;
    zip.write_all(body.as_bytes()).map_err(|e| internal(format!("XLSX ({e})")))?;
    Ok(())
}

/// Neutralizes spreadsheet formula injection in text cells and escapes XML 1.0 characters.
fn xml_text(raw: &str) -> String {
    let needs_quote = raw.as_bytes().first().is_some_and(|b| matches!(b, b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r'));
    let mut out = String::with_capacity(raw.len() + usize::from(needs_quote));
    if needs_quote {
        out.push_str("&apos;");
    }
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(ch),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

/// XML attribute escaping (without formula prefix).
fn xml_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

/// Excel worksheet names: max 31 chars, none of `: \ / ? * [ ]`.
fn safe_sheet_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !matches!(c, ':' | '\\' | '/' | '?' | '*' | '[' | ']'))
        .take(31)
        .collect();
    if clean.is_empty() { "Blatt".into() } else { clean }
}

/// 0-based column index to Excel column letters (`0 -> A`, `25 -> Z`, `26 -> AA`).
fn col_ref(mut idx: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// Converts `YYYY-MM-DD` (>= 1900-03-01) to an Excel date serial number.
fn excel_date_serial(iso: &str) -> Option<i64> {
    let date = NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok()?;
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30)?;
    let days = date.signed_duration_since(epoch).num_days();
    (days >= 61).then_some(days)
}

fn content_types(sheet_count: usize) -> String {
    let mut s = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
"#,
    );
    for i in 1..=sheet_count {
        let _ = writeln!(
            s,
            r#"  <Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        );
    }
    s.push_str("</Types>\n");
    s
}

const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>
"#;

fn workbook_xml(sheets: &[Sheet]) -> String {
    let mut s = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
"#,
    );
    for (idx, sheet) in sheets.iter().enumerate() {
        let id = idx + 1;
        let name = xml_attr(&safe_sheet_name(&sheet.name));
        let _ = writeln!(s, r#"    <sheet name="{name}" sheetId="{id}" r:id="rId{id}"/>"#);
    }
    s.push_str("  </sheets>\n</workbook>\n");
    s
}

fn workbook_rels(sheet_count: usize) -> String {
    let mut s = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
"#,
    );
    for i in 1..=sheet_count {
        let _ = writeln!(
            s,
            r#"  <Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#
        );
    }
    let style_id = sheet_count + 1;
    let _ = writeln!(
        s,
        r#"  <Relationship Id="rId{style_id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#
    );
    s.push_str("</Relationships>\n");
    s
}

// Style indices (`s="..."`):
// 0: General (normal)
// 1: General (bold)
// 2: Money `#,##0.00` (normal)
// 3: Money `#,##0.00` (bold)
// 4: Date `dd.mm.yyyy` (normal)
// 5: Dec1 `#,##0.0` (normal)
// 6: Dec1 `#,##0.0` (bold)
// 7: Dec2 `0.00` (normal)
// 8: Int `#,##0` (bold)
// 9: Int `#,##0` (normal)
const STYLES_XML: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="5">
    <numFmt numFmtId="164" formatCode="#,##0.00"/>
    <numFmt numFmtId="165" formatCode="dd.mm.yyyy"/>
    <numFmt numFmtId="166" formatCode="#,##0.0"/>
    <numFmt numFmtId="167" formatCode="0.00"/>
    <numFmt numFmtId="168" formatCode="#,##0"/>
  </numFmts>
  <fonts count="2">
    <font><sz val="11"/><name val="Calibri"/></font>
    <font><b/><sz val="11"/><name val="Calibri"/></font>
  </fonts>
  <fills count="2">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
  </fills>
  <borders count="1">
    <border><left/><right/><top/><bottom/><diagonal/></border>
  </borders>
  <cellStyleXfs count="1">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
  </cellStyleXfs>
  <cellXfs count="10">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
    <xf numFmtId="164" fontId="1" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1"/>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
    <xf numFmtId="166" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
    <xf numFmtId="166" fontId="1" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1"/>
    <xf numFmtId="167" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
    <xf numFmtId="168" fontId="1" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1"/>
    <xf numFmtId="168" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
  </cellXfs>
  <cellStyles count="1">
    <cellStyle name="Normal" xfId="0" builtinId="0"/>
  </cellStyles>
</styleSheet>
"##;

fn sheet_xml(sheet: &Sheet, active: bool) -> String {
    let mut s = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
"#,
    );
    let sel = if active { r#" tabSelected="1""# } else { "" };
    if sheet.freeze_top_row {
        let _ = writeln!(
            s,
            r#"  <sheetViews><sheetView{sel} workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews>"#
        );
    } else {
        let _ = writeln!(s, r#"  <sheetViews><sheetView{sel} workbookViewId="0"/></sheetViews>"#);
    }
    if !sheet.widths.is_empty() {
        s.push_str("  <cols>\n");
        for (i, w) in sheet.widths.iter().enumerate() {
            let col = i + 1;
            let _ = writeln!(s, r#"    <col min="{col}" max="{col}" width="{w:.1}" customWidth="1"/>"#);
        }
        s.push_str("  </cols>\n");
    }
    s.push_str("  <sheetData>\n");
    for (r_idx, row) in sheet.rows.iter().enumerate() {
        let r = r_idx + 1;
        if row.is_empty() || row.iter().all(|c| matches!(c, Cell::Empty)) {
            continue;
        }
        let _ = writeln!(s, r#"    <row r="{r}">"#);
        for (c_idx, cell) in row.iter().enumerate() {
            let cell_ref = format!("{}{r}", col_ref(c_idx));
            match cell {
                Cell::Empty => {}
                Cell::Text(t) => {
                    let esc = xml_text(t);
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" t="inlineStr"><is><t xml:space="preserve">{esc}</t></is></c>"#);
                }
                Cell::BoldText(t) => {
                    let esc = xml_text(t);
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" s="1" t="inlineStr"><is><t xml:space="preserve">{esc}</t></is></c>"#);
                }
                Cell::Int(n) => {
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" s="9"><v>{n}</v></c>"#);
                }
                Cell::BoldInt(n) => {
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" s="8"><v>{n}</v></c>"#);
                }
                Cell::Money(cents) => {
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" s="2"><v>{:.2}</v></c>"#, *cents as f64 / 100.0);
                }
                Cell::BoldMoney(cents) => {
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" s="3"><v>{:.2}</v></c>"#, *cents as f64 / 100.0);
                }
                Cell::Dec1(v) => {
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" s="5"><v>{v:.1}</v></c>"#);
                }
                Cell::BoldDec1(v) => {
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" s="6"><v>{v:.1}</v></c>"#);
                }
                Cell::Dec2(v) => {
                    let _ = writeln!(s, r#"      <c r="{cell_ref}" s="7"><v>{v:.2}</v></c>"#);
                }
                Cell::Date(iso) => {
                    if let Some(serial) = excel_date_serial(iso) {
                        let _ = writeln!(s, r#"      <c r="{cell_ref}" s="4"><v>{serial}</v></c>"#);
                    } else if !iso.is_empty() {
                        let esc = xml_text(iso);
                        let _ = writeln!(s, r#"      <c r="{cell_ref}" t="inlineStr"><is><t>{esc}</t></is></c>"#);
                    }
                }
            }
        }
        s.push_str("    </row>\n");
    }
    s.push_str("  </sheetData>\n</worksheet>\n");
    s
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use super::*;

    #[test]
    fn builds_valid_ooxml_workbook_and_escapes_formulas() {
        let mut wb = Workbook::new();
        wb.add_sheet(Sheet {
            name: "Übersicht".into(),
            widths: vec![20.0, 14.0],
            freeze_top_row: true,
            rows: vec![
                vec![Cell::BoldText("Monat".into()), Cell::BoldText("Betrag".into())],
                vec![Cell::Text("=SUM(A1:A2)".into()), Cell::Money(12345)],
                vec![Cell::Date("2026-06-15".into()), Cell::BoldMoney(-500)],
            ],
        });
        let bytes = wb.to_bytes().unwrap();
        let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        for name in ["[Content_Types].xml", "_rels/.rels", "xl/workbook.xml", "xl/_rels/workbook.xml.rels", "xl/styles.xml", "xl/worksheets/sheet1.xml"] {
            let mut text = String::new();
            z.by_name(name).unwrap().read_to_string(&mut text).unwrap();
            roxmltree::Document::parse(&text).unwrap_or_else(|e| panic!("invalid XML in {name}: {e}"));
            if name == "xl/worksheets/sheet1.xml" {
                assert!(text.contains("&apos;=SUM(A1:A2)"), "formula neutralized: {text}");
                assert!(text.contains("123.45"));
                assert!(text.contains("-5.00"));
                assert!(text.contains("state=\"frozen\""));
            }
        }
    }

    #[test]
    fn column_refs_and_excel_dates() {
        assert_eq!(col_ref(0), "A");
        assert_eq!(col_ref(25), "Z");
        assert_eq!(col_ref(26), "AA");
        // 2026-01-01 = 46023 in Excel's 1900 date system
        assert_eq!(excel_date_serial("2026-01-01"), Some(46023));
    }
}
