//! Variables in mail and invoice texts, as `praxis/texts.py` of the Django app: `${name}` and, in mail
//! templates, the older `{name}`. Substitution only; nothing in a text is executed, unknown names stay.

use std::collections::BTreeMap;

/// Names a mail template, reminder or invoice text may use.
pub(crate) const NAMES: [&str; 15] = [
    "anrede",
    "name",
    "vorname",
    "nachname",
    "rechnungsnummer",
    "nummer",
    "datum",
    "betrag",
    "zahlungsmittel",
    "faellig",
    "praxis",
    "mahngebuehr",
    "gesamtbetrag",
    "neue_frist",
    "mahnstufe",
];

/// Names the invoice password pattern may use.
pub(crate) const PASSWORD_NAMES: [&str; 9] =
    ["vorname", "nachname", "initialen", "kuerzel", "geburtsdatum", "geburtsjahr", "beginnjahr", "zufall", "woerter"];

pub(crate) const PASSWORD_ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

/// Byte ranges and names of the variables in `text`: `${name}` or, with `old`, `{name}` that is not part of
/// `${…}` or `{{…}}`.
fn find(text: &str, old: bool) -> Vec<(usize, usize, &str)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let open = if !old && bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'{') {
            i + 2
        } else if old && bytes[i] == b'{' && (i == 0 || !matches!(bytes[i - 1], b'$' | b'{')) {
            i + 1
        } else {
            i += 1;
            continue;
        };
        let mut end = open;
        while end < bytes.len() && is_name_char(bytes[end] as char) {
            end += 1;
        }
        let closed = end > open && bytes.get(end) == Some(&b'}') && !(old && bytes.get(end + 1) == Some(&b'}'));
        if closed {
            out.push((start, end + 1, &text[open..end]));
            i = end + 1;
        } else {
            i += 1;
        }
    }
    out
}

fn fill_form(text: &str, values: &BTreeMap<String, String>, old: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (start, end, name) in find(text, old) {
        if let Some(value) = values.get(name) {
            out.push_str(&text[last..start]);
            out.push_str(value);
            last = end;
        }
    }
    out.push_str(&text[last..]);
    out
}

/// `text` with the variables replaced; anything else is left alone.
pub(crate) fn fill(text: &str, values: &BTreeMap<String, String>, old_form: bool) -> String {
    let out = fill_form(text, values, false);
    if old_form {
        fill_form(&out, values, true)
    } else {
        out
    }
}

/// Variable names used in `text` that do not exist, sorted (for validation).
pub(crate) fn unknown(text: &str, known: &[&str], old_form: bool) -> Vec<String> {
    let mut names: Vec<&str> = find(text, false).into_iter().map(|v| v.2).collect();
    if old_form {
        names.extend(find(text, true).into_iter().map(|v| v.2));
    }
    let mut bad: Vec<String> = names.into_iter().filter(|n| !known.contains(n)).map(str::to_string).collect();
    bad.sort();
    bad.dedup();
    bad
}

/// A filled-in text without the gaps empty variables leave: no trailing spaces, at most one empty line in a
/// row, none at the start or end.
pub(crate) fn tidy(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let mut out: Vec<&str> = Vec::new();
    for line in text.split('\n').map(str::trim_end) {
        if !line.is_empty() || out.last().is_some_and(|l| !l.is_empty()) {
            out.push(line);
        }
    }
    out.join("\n").trim_matches('\n').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals() -> BTreeMap<String, String> {
        BTreeMap::from([("anrede".to_string(), "Liebe Nina".to_string()), ("nummer".to_string(), "2026001".to_string()), ("leer".to_string(), String::new())])
    }

    #[test]
    fn both_forms() {
        assert_eq!(fill("${anrede}, Nr. {nummer} und ${nummer}", &vals(), true), "Liebe Nina, Nr. 2026001 und 2026001");
        assert_eq!(fill("{anrede} ${anrede}", &vals(), false), "{anrede} Liebe Nina");
        // Unknown names, doubled braces and broken forms stay as written.
        assert_eq!(fill("${gibtsnicht} {{nummer}} ${nummer {x1} $ {", &vals(), true), "${gibtsnicht} {{nummer}} ${nummer {x1} $ {");
        assert_eq!(fill("Größe {nummer}€", &vals(), true), "Größe 2026001€");
    }

    #[test]
    fn unknown_names() {
        assert_eq!(unknown("${anrede} ${foo} {bar} {nummer} ${foo}", &NAMES, true), ["bar", "foo"]);
        assert_eq!(unknown("${anrede} {bar}", &NAMES, false), Vec::<String>::new());
        assert_eq!(unknown("${initialen}${geburtsjahr}${name}", &PASSWORD_NAMES, false), ["name"]);
    }

    #[test]
    fn tidy_removes_gaps() {
        assert_eq!(tidy("\n\nHallo  \r\n\r\n\r\n   \nWelt\n\n"), "Hallo\n\nWelt");
    }
}
