//! Payment import (Rechnungen → Zahlungen importieren): the reference column (Verwendungszweck) of a bank export is
//! pasted, every line is searched for invoice numbers and the matching open invoices are marked paid.
//! A number is a whole run of digits in the text equal to the number of a final invoice (YYYYnnn); the EPC QR code
//! writes "Rechnung <Nr>" as reference, so a QR payment always matches. Nothing of the pasted text is stored: the
//! preview only reads, the import takes invoice ids and dates and does what "bezahlt" does by hand (`set_paid`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

type Map = serde_json::Map<String, Value>;

use crate::domain::invoice::{self, PaidArgs};
use crate::error::{invalid, Result};
use crate::import::{as_date, as_money, norm, parse_table, MAX_ROWS};
use crate::util::{today, Money};
use crate::Core;

#[derive(Debug, Deserialize)]
pub(crate) struct PaymentArgs {
    #[serde(default)]
    pub(crate) text: String,
    /// Column with the reference text, amount, booking date; absent = guessed, negative = none.
    #[serde(default)]
    pub(crate) column: Option<i64>,
    #[serde(default)]
    pub(crate) amount_column: Option<i64>,
    #[serde(default)]
    pub(crate) date_column: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PayRow {
    pub(crate) id: String,
    pub(crate) paid_on: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PayArgs {
    #[serde(default)]
    pub(crate) rows: Vec<PayRow>,
}

#[derive(Debug, Serialize)]
struct Row {
    line: usize,
    text: String,
    /// match, differs (amount), paid, several, double, not_found
    status: &'static str,
    invoice_id: String,
    number: Option<i64>,
    client: String,
    amount: String,
    booked_amount: String,
    paid_on: String,
    importable: bool,
    checked: bool,
    message: String,
}

pub(crate) const REF: [&str; 14] = [
    "verwendungszweck", "zahlungsreferenz", "referenz", "buchungstext", "zahlungszweck", "zweck", "mitteilung", "beschreibung",
    "text", "info", "paymentreference", "reference", "remittanceinformation", "buchungsinformation",
];
pub(crate) const AMOUNT: [&str; 7] = ["betrag", "umsatz", "amount", "haben", "betragin", "betrageur", "wert"];
pub(crate) const DATE: [&str; 9] = ["buchungsdatum", "buchungstag", "valuta", "valutadatum", "datum", "buchung", "bookingdate", "date", "wertstellung"];

/// Digit runs of a text (a number inside a longer run of digits, like an IBAN, is not a number of its own).
pub(crate) fn digit_runs(text: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut run = String::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() {
            run.push(c);
        } else if !run.is_empty() {
            if run.len() <= 12 {
                if let Ok(n) = run.parse() {
                    out.push(n);
                }
            }
            run.clear();
        }
    }
    out
}

/// "+90,00", "-90,00", "1.234,56 EUR" → cents, negative for an outgoing booking.
pub(crate) fn bank_amount(value: &str) -> Option<i64> {
    let v = value.trim();
    let (neg, v) = match v.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, v.strip_prefix('+').unwrap_or(v)),
    };
    let cents = as_money(v)?.0;
    Some(if neg { -cents } else { cents })
}

pub(crate) fn looks_like_amount(v: &str) -> bool {
    let t = v.trim().trim_start_matches(['+', '-']);
    let t = t.trim_end_matches("EUR").trim_end_matches('€').trim();
    t.len() > 3 && bank_amount(v).is_some() && (t.contains(',') || t.contains('.'))
}

pub(crate) fn find_header(header: &[String], aliases: &[&str]) -> Option<usize> {
    header.iter().position(|h| aliases.contains(&norm(h).as_str()))
}

pub(crate) fn money_text(cents: i64) -> String {
    format!("{}{}.{:02}", if cents < 0 { "-" } else { "" }, cents.abs() / 100, cents.abs() % 100)
}

/// Header (names), rows (line, cells) and whether the first line was a header.
pub(crate) fn table(text: &str) -> (Vec<String>, Vec<(usize, Vec<String>)>, bool) {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let known = |cells: Vec<String>| cells.iter().any(|c| { let n = norm(c); REF.contains(&n.as_str()) || AMOUNT.contains(&n.as_str()) || DATE.contains(&n.as_str()) });
    let delimited = first.contains('\t') || first.contains(';') || (first.contains(',') && known(first.split(',').map(str::to_string).collect()));
    if !delimited {
        let mut rows: Vec<(usize, Vec<String>)> = text.lines().enumerate().map(|(i, l)| (i + 1, vec![l.trim().to_string()])).filter(|(_, r)| !r[0].is_empty()).collect();
        let header = rows.first().is_some_and(|(_, r)| REF.contains(&norm(&r[0]).as_str()));
        if header {
            rows.remove(0);
        }
        rows.truncate(MAX_ROWS);
        return (vec!["Verwendungszweck".into()], rows, header);
    }
    let (head, mut rows, _) = parse_table(text);
    if known(head.clone()) {
        return (head, rows, true);
    }
    // No header line: the first line is data; columns are named by position.
    let width = head.len();
    rows.insert(0, (1, head));
    ((1..=width).map(|i| format!("Spalte {i}")).collect(), rows, false)
}

pub(crate) fn pick(arg: Option<i64>, width: usize) -> Option<Option<usize>> {
    match arg {
        None => None,
        Some(n) if n < 0 || n as usize >= width => Some(None),
        Some(n) => Some(Some(n as usize)),
    }
}

impl Core {
    /// Reads the pasted lines and says per line which open invoice it pays; writes nothing.
    pub(crate) fn payment_preview(&self, args: &PaymentArgs) -> Result<Value> {
        let (header, rows, has_header) = table(&args.text);
        let width = header.len();
        let mut problems = Vec::new();
        if rows.is_empty() {
            problems.push("Keine Zeilen gefunden: bitte die Spalte „Verwendungszweck“ aus dem Bankexport einfügen.".to_string());
        }
        let all: Vec<Map> = self.read(|ctx| invoice::list(ctx, None, ""))?;
        let by_number: BTreeMap<i64, &Map> = all.iter().filter_map(|i| Some((i.get("number")?.as_i64()?, i))).collect();

        // Reference column: given, by header, else the one whose cells contain most invoice numbers (then the longest text).
        let numbers_in = |c: usize| rows.iter().filter(|(_, r)| digit_runs(&r[c]).iter().any(|n| by_number.contains_key(n))).count();
        let ref_col = match pick(args.column, width) {
            Some(c) => c,
            None if width == 1 => Some(0),
            None => find_header(&header, &REF).or_else(|| {
                (0..width).max_by_key(|&c| (numbers_in(c), rows.iter().map(|(_, r)| r[c].chars().count()).sum::<usize>()))
            }),
        };
        let used = |c: usize| Some(c) == ref_col;
        let guess = |aliases: &[&str], ok: &dyn Fn(&str) -> bool, skip: Option<usize>| -> Option<usize> {
            find_header(&header, aliases).filter(|c| !used(*c) && Some(*c) != skip).or_else(|| {
                if has_header && find_header(&header, aliases).is_some() {
                    return None;
                }
                (0..width).find(|&c| {
                    let cells: Vec<&str> = rows.iter().map(|(_, r)| r[c].trim()).filter(|v| !v.is_empty()).collect();
                    !used(c) && Some(c) != skip && !cells.is_empty() && cells.iter().all(|v| ok(v))
                })
            })
        };
        let amount_col = match pick(args.amount_column, width) {
            Some(c) => c,
            None => guess(&AMOUNT, &looks_like_amount, None),
        };
        let date_col = match pick(args.date_column, width) {
            Some(c) => c,
            None => guess(&DATE, &|v| as_date(v).is_some(), amount_col),
        };

        let now = today();
        let mut out: Vec<Row> = Vec::new();
        let mut taken: BTreeSet<String> = BTreeSet::new();
        for (line, cells) in &rows {
            let text = ref_col.map(|c| cells[c].clone()).unwrap_or_default();
            let booked = amount_col.and_then(|c| bank_amount(&cells[c]));
            let day = date_col.and_then(|c| as_date(&cells[c])).filter(|d| *d <= now).unwrap_or_else(|| now.clone());
            let mut found: Vec<i64> = digit_runs(&text).into_iter().filter(|n| by_number.contains_key(n)).collect();
            found.dedup();
            let found: BTreeSet<i64> = found.into_iter().collect();
            let mut row = Row {
                line: *line,
                text: text.chars().take(300).collect(),
                status: "not_found",
                invoice_id: String::new(),
                number: None,
                client: String::new(),
                amount: String::new(),
                booked_amount: booked.map(money_text).unwrap_or_default(),
                paid_on: day,
                importable: false,
                checked: false,
                message: "Keine Rechnungsnummer einer Rechnung gefunden.".into(),
            };
            if found.len() > 1 {
                row.status = "several";
                row.message = format!("Mehrere Rechnungsnummern ({}): bitte von Hand zuordnen.", found.iter().map(i64::to_string).collect::<Vec<_>>().join(", "));
            } else if let Some(n) = found.iter().next() {
                let inv = by_number[n];
                let status = inv.get("status").and_then(Value::as_str).unwrap_or_default();
                row.number = Some(*n);
                row.invoice_id = inv.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                row.client = inv.get("client_name").and_then(Value::as_str).unwrap_or_default().to_string();
                row.amount = inv.get("amount").and_then(Value::as_str).unwrap_or_default().to_string();
                let open = inv.get("is_open").and_then(Value::as_bool).unwrap_or(false);
                if !open {
                    row.status = "paid";
                    row.message = if status == "bar" { "Bar- oder Kartenrechnung: schon bezahlt.".into() } else { "Schon als bezahlt eingetragen.".into() };
                } else if taken.contains(&row.invoice_id) {
                    row.status = "double";
                    row.message = "Diese Rechnung kommt weiter oben schon vor.".into();
                } else {
                    taken.insert(row.invoice_id.clone());
                    row.importable = true;
                    let expected = Money::from_value(inv.get("amount").unwrap_or(&Value::Null)).map(|m| m.0);
                    match booked {
                        Some(b) if Some(b) != expected => {
                            row.status = "differs";
                            row.message = format!("Betrag weicht ab: Rechnung {}, Buchung {}.", row.amount.replace('.', ","), money_text(b).replace('.', ","));
                        }
                        _ => {
                            row.status = "match";
                            row.checked = true;
                            row.message = String::new();
                        }
                    }
                }
            }
            out.push(row);
        }
        let ok = out.iter().filter(|r| r.checked).count();
        let col = |c: Option<usize>| c.map(|c| c as i64).unwrap_or(-1);
        Ok(json!({
            "header": header, "column": col(ref_col), "amount_column": col(amount_col), "date_column": col(date_col),
            "rows": out, "problems": problems, "ok": ok, "importable": out.iter().filter(|r| r.importable).count(),
            "truncated": rows.len() >= MAX_ROWS,
        }))
    }

    /// Marks the invoices paid, all or none: each must still be open; every date a past or today's date.
    pub(crate) fn payment_run(&self, args: &PayArgs) -> Result<Value> {
        if args.rows.is_empty() {
            return invalid("Nichts zu übernehmen: keine Zeile ist angehakt.");
        }
        self.write(|ctx| {
            let mut seen = BTreeSet::new();
            for r in &args.rows {
                if !seen.insert(r.id.clone()) {
                    return invalid("Eine Rechnung kommt zweimal vor.");
                }
                let inv = invoice::load_invoice(ctx, &r.id)?;
                if !inv.is_open() {
                    return invalid(format!("Rechnung {} ist nicht mehr offen.", inv.number.map(|n| n.to_string()).unwrap_or_default()));
                }
                invoice::set_paid(ctx, &PaidArgs { id: r.id.clone(), paid_on: Some(r.paid_on.clone()) })?;
            }
            Ok(json!({"paid": args.rows.len()}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_whole_digit_runs() {
        assert_eq!(digit_runs("Rechnung 2026017, Danke"), vec![2026017]);
        assert_eq!(digit_runs("RE2026017/2026018"), vec![2026017, 2026018]);
        assert_eq!(digit_runs("AT61 1904 3002 3457 3201"), vec![61, 1904, 3002, 3457, 3201]);
        assert!(digit_runs("x123456789012345678y").is_empty());
    }

    #[test]
    fn bank_amounts() {
        assert_eq!(bank_amount("+160,00"), Some(16000));
        assert_eq!(bank_amount("-1.234,50 EUR"), Some(-123450));
        assert_eq!(bank_amount("abc"), None);
        assert!(looks_like_amount("160,00") && !looks_like_amount("2026017") && !looks_like_amount("12"));
    }

    #[test]
    fn tables() {
        let (h, rows, header) = table("Rechnung 2026017\nDanke 2026018\n");
        assert_eq!((h.len(), rows.len(), header), (1, 2, false));
        let (h, rows, header) = table("Verwendungszweck\nRechnung 2026017, mit Komma\n");
        assert_eq!((h.len(), rows.len(), header), (1, 1, true));
        let (h, rows, header) = table("Buchungsdatum;Verwendungszweck;Betrag\n05.12.2026;Rechnung 2026017;160,00\n");
        assert_eq!((h[1].as_str(), rows.len(), header), ("Verwendungszweck", 1, true));
        let (h, rows, header) = table("05.12.2026\tRechnung 2026017\t160,00\n");
        assert_eq!((h[0].as_str(), rows.len(), header), ("Spalte 1", 1, false));
    }
}
