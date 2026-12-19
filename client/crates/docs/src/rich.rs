//! Free texts of a practice (payment texts, VAT note, invoice text) as styled runs.
//!
//! Same rule as `texts.rich` of the Django app: everything is literal text, only properly paired `<b>`, `<i>`
//! and `<u>` are formatting, `${name}` variables are filled in afterwards (their values are literal too) and
//! line breaks are kept. The result is data for the template: no part of a text is ever Typst source.

use std::collections::BTreeMap;

use serde::Serialize;

/// A piece of text with one style, or a line break.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Run {
    /// Text (empty for a line break).
    pub t: String,
    pub b: bool,
    pub i: bool,
    pub u: bool,
    /// Line break instead of text.
    pub br: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    Char(char),
    /// `<b>` (false) or `</b>` (true), with the tag letter; `real` once it is paired.
    Tag { letter: char, close: bool, real: bool },
}

fn tokenize(text: &str) -> Vec<Tok> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let rest = &chars[i..];
        let tag = match rest {
            ['<', l @ ('b' | 'i' | 'u'), '>', ..] => Some((*l, false, 3)),
            ['<', '/', l @ ('b' | 'i' | 'u'), '>', ..] => Some((*l, true, 4)),
            _ => None,
        };
        match tag {
            Some((letter, close, len)) => {
                out.push(Tok::Tag { letter, close, real: false });
                i += len;
            }
            None => {
                out.push(Tok::Char(chars[i]));
                i += 1;
            }
        }
    }
    out
}

/// What the Python regex loop does: leftmost opening tag with the nearest closing tag of the same letter
/// after it, non-overlapping, repeated until nothing pairs any more.
fn pair(toks: &mut [Tok]) {
    loop {
        let mut changed = false;
        let mut pos = 0;
        while pos < toks.len() {
            let Tok::Tag { letter, close: false, real: false } = toks[pos] else {
                pos += 1;
                continue;
            };
            let partner = (pos + 1..toks.len())
                .find(|&j| matches!(toks[j], Tok::Tag { letter: l, close: true, real: false } if l == letter));
            match partner {
                Some(j) => {
                    for k in [pos, j] {
                        if let Tok::Tag { real, .. } = &mut toks[k] {
                            *real = true;
                        }
                    }
                    changed = true;
                    pos = j + 1;
                }
                None => pos += 1,
            }
        }
        if !changed {
            break;
        }
    }
}

/// `${name}` replaced by its value; unknown names stay as written.
pub(crate) fn fill(text: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let name_len = after.bytes().take_while(|b| b.is_ascii_alphabetic() || *b == b'_').count();
        let name = &after[..name_len];
        if name_len > 0 && after[name_len..].starts_with('}') {
            match vars.get(name) {
                Some(value) => out.push_str(value),
                None => out.push_str(&rest[start..start + 2 + name_len + 1]),
            }
            rest = &after[name_len + 1..];
        } else {
            out.push_str("${");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// HTML shows runs of spaces and tabs as one space; so did the invoices so far.
fn collapse_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = false;
    for c in text.chars() {
        let space = c == ' ' || c == '\t';
        if space {
            if !last_space {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
        last_space = space;
    }
    out
}

/// A whole line that is a list: `<ul><li>a</li><li>b</li></ul>` (or `<ol>`); the items, and whether numbered.
/// Anything else (nesting, attributes, text around it) is no list and stays literal text.
fn list_line(line: &str) -> Option<(bool, Vec<&str>)> {
    let line = line.trim_end_matches('\r');
    let (ordered, inner) = if let Some(i) = line.strip_prefix("<ul>").and_then(|l| l.strip_suffix("</ul>")) {
        (false, i)
    } else {
        (true, line.strip_prefix("<ol>")?.strip_suffix("</ol>")?)
    };
    let mut items = Vec::new();
    let mut rest = inner;
    while !rest.is_empty() {
        let body = rest.strip_prefix("<li>")?;
        let end = body.find("</li>")?;
        let item = &body[..end];
        if item.contains("<li>") || item.contains("<ul>") || item.contains("<ol>") || item.contains('\n') {
            return None;
        }
        items.push(item);
        rest = &body[end + 5..];
    }
    if items.is_empty() { None } else { Some((ordered, items)) }
}

/// The text as runs for the template. Whole lines of `<ul>`/`<ol>` become one line per item with a bullet or number.
pub(crate) fn rich(text: &str, vars: &BTreeMap<String, String>) -> Vec<Run> {
    if !text.contains("<ul>") && !text.contains("<ol>") {
        return rich_inline(text, vars);
    }
    let br = || Run { t: String::new(), b: false, i: false, u: false, br: true };
    let plain = |t: String| Run { t, b: false, i: false, u: false, br: false };
    let mut out: Vec<Run> = Vec::new();
    let mut group: Vec<&str> = Vec::new();
    let mut first = true;
    let flush = |group: &mut Vec<&str>, out: &mut Vec<Run>, first: &mut bool| {
        if group.is_empty() {
            return;
        }
        if !*first {
            out.push(br());
        }
        out.extend(rich_inline(&group.join("\n"), vars));
        group.clear();
        *first = false;
    };
    let binding = text.replace("\r\n", "\n");
    for line in binding.split('\n') {
        match list_line(line) {
            Some((ordered, items)) => {
                flush(&mut group, &mut out, &mut first);
                for (n, item) in items.iter().enumerate() {
                    if !first {
                        out.push(br());
                    }
                    first = false;
                    out.push(plain(if ordered { format!("{}. ", n + 1) } else { "\u{2022} ".to_string() }));
                    out.extend(rich_inline(item, vars));
                }
            }
            None => group.push(line),
        }
    }
    flush(&mut group, &mut out, &mut first);
    out
}

fn rich_inline(text: &str, vars: &BTreeMap<String, String>) -> Vec<Run> {
    let mut toks = tokenize(text);
    pair(&mut toks);

    // Split into segments of one style; unpaired tags fall back to their literal characters.
    let mut segments: Vec<(String, [u32; 3])> = Vec::new();
    let mut depth = [0u32; 3];
    let mut current = String::new();
    let slot = |letter: char| match letter {
        'b' => 0,
        'i' => 1,
        _ => 2,
    };
    for tok in toks {
        match tok {
            Tok::Char(c) => current.push(c),
            Tok::Tag { letter, close, real: false } => {
                current.push('<');
                if close {
                    current.push('/');
                }
                current.push(letter);
                current.push('>');
            }
            Tok::Tag { letter, close, real: true } => {
                segments.push((std::mem::take(&mut current), depth));
                let d = &mut depth[slot(letter)];
                *d = if close { d.saturating_sub(1) } else { *d + 1 };
            }
        }
    }
    segments.push((current, depth));

    let mut runs = Vec::new();
    for (text, depth) in segments {
        let filled = fill(&text, vars).replace("\r\n", "\n");
        for (n, line) in filled.split('\n').enumerate() {
            if n > 0 {
                runs.push(Run { t: String::new(), b: false, i: false, u: false, br: true });
            }
            let line = collapse_spaces(line);
            if !line.is_empty() {
                runs.push(Run { t: line, b: depth[0] > 0, i: depth[1] > 0, u: depth[2] > 0, br: false });
            }
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> BTreeMap<String, String> {
        BTreeMap::from([("name".to_string(), "Nina <b>Muster</b>".to_string()), ("betrag".to_string(), "80,00 €".to_string())])
    }

    /// Compact form for assertions: `[b:fett]`, `|` for a line break.
    fn show(text: &str) -> String {
        rich(text, &vars())
            .iter()
            .map(|r| {
                if r.br {
                    return "|".to_string();
                }
                let mut flags = String::new();
                for (on, c) in [(r.b, 'b'), (r.i, 'i'), (r.u, 'u')] {
                    if on {
                        flags.push(c);
                    }
                }
                if flags.is_empty() {
                    r.t.clone()
                } else {
                    format!("[{flags}:{}]", r.t)
                }
            })
            .collect()
    }

    #[test]
    fn paired_tags_format() {
        assert_eq!(show("a <b>fett</b> z"), "a [b:fett] z");
        assert_eq!(show("<i>k</i><u>u</u>"), "[i:k][u:u]");
        assert_eq!(show("<b>a <i>b</i> c</b>"), "[b:a ][bi:b][b: c]");
        assert_eq!(show("<b><b>x</b></b>y"), "[b:x]y");
    }

    #[test]
    fn everything_else_is_literal() {
        assert_eq!(show("<b>offen"), "<b>offen");
        assert_eq!(show("zu</b>"), "zu</b>");
        assert_eq!(show("<b>x</i>"), "<b>x</i>");
        assert_eq!(show("<script>x</script> <B>x</B> <b >x</b> &amp; &lt;b&gt;"), "<script>x</script> <B>x</B> <b >x</b> &amp; &lt;b&gt;");
        assert_eq!(show("</b>x<b>"), "</b>x<b>");
        assert_eq!(show("#import \"x\" ] \\ $ * @a <label> `r`"), "#import \"x\" ] \\ $ * @a <label> `r`");
    }

    #[test]
    fn same_pairing_as_the_python_regex() {
        // non-greedy: the first closing tag ends the first opening one; the leftovers pair in the next round
        assert_eq!(show("<b>a<b>b</b>c</b>d"), "[b:a][b:b][b:c]d");
        // an opening tag without partner is skipped, later ones still pair
        assert_eq!(show("<i>x <b>y</b>"), "<i>x [b:y]");
        assert_eq!(show("<b>x</b></b>"), "[b:x]</b>");
    }

    #[test]
    fn variables_are_filled_with_literal_values() {
        assert_eq!(show("Für ${name}: ${betrag}"), "Für Nina <b>Muster</b>: 80,00 €");
        assert_eq!(show("<b>${betrag}</b> ${unbekannt} ${} $ {name} ${name"), "[b:80,00 €] ${unbekannt} ${} $ {name} ${name");
        assert_eq!(show("${na<b>me}</b>"), "${na[b:me}]");
    }

    #[test]
    fn lists_become_lines_with_bullets() {
        assert_eq!(show("vor\n<ul><li>eins</li><li><b>zwei</b></li></ul>\nnach"), "vor|\u{2022} eins|\u{2022} [b:zwei]|nach");
        assert_eq!(show("<ol><li>a</li><li>b</li></ol>"), "1. a|2. b");
        assert_eq!(show("a\n\n<ul><li>x</li></ul>"), "a||\u{2022} x");
        // not a list: text around it, nesting, attributes, unclosed
        assert_eq!(show("x <ul><li>a</li></ul>"), "x <ul><li>a</li></ul>");
        assert_eq!(show("<ul><li>a<ul><li>b</li></ul></li></ul>"), "<ul><li>a<ul><li>b</li></ul></li></ul>");
        assert_eq!(show("<ul class=\"x\"><li>a</li></ul>"), "<ul class=\"x\"><li>a</li></ul>");
        assert_eq!(show("<ul><li>a</ul>"), "<ul><li>a</ul>");
    }

    #[test]
    fn line_breaks_and_spaces() {
        assert_eq!(show("eins\r\nzwei\n\ndrei"), "eins|zwei||drei");
        assert_eq!(show("a   b\t\tc"), "a b c");
        assert_eq!(show(""), "");
        assert_eq!(show("<b>a\nb</b>"), "[b:a]|[b:b]");
    }
}
