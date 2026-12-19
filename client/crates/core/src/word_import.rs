//! Session notes from Word files (Einstellungen → Datenimport → Word-Dateien, Stefan 2026-12-07): every `.docx` in one
//! folder becomes the text of one session field. The file name says whose session and when, by a pattern such
//! as `X_$kürzel_$datum[dd.mm.yyyy]`: `$kürzel` = the client's short code, `$datum[…]` = the session date in the
//! format given (`dd`/`tt`, `d`/`t`, `mm`, `m`, `yyyy`/`jjjj`, `yy`/`jj`), `*` = anything. A session of that
//! client on that date gets the text if the field is still empty; otherwise a new session is made.
//! The folder is chosen in the shell's dialog, never typed by the page: the path arrives as `path` from the shell
//! and is kept in memory until the vault locks. Files are only read, never changed; text stays in memory.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::domain::{session, settings, Ctx, SESSION};
use crate::error::{invalid, Result};
use crate::import::{client_index, norm, MatchBy};
use crate::util::parse_date;
use crate::Core;

/// Bigger files are skipped (a note is a few pages).
const MAX_FILE: u64 = 20 * 1024 * 1024;
/// Unpacked document.xml at most this big (zip bombs).
const MAX_XML: u64 = 50 * 1024 * 1024;
const MAX_FILES: usize = 5000;
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[derive(Debug, Deserialize)]
pub(crate) struct FolderArgs {
    #[serde(default)]
    pub(crate) path: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WordArgs {
    #[serde(default)]
    pub(crate) pattern: String,
    #[serde(default)]
    pub(crate) field_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Day,
    Month,
    Year,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Lit(Vec<char>),
    Short,
    Any,
    /// `min..=max` digits.
    Num(Part, usize, usize),
}

/// The pattern as tokens, or a message saying what is wrong with it.
fn parse_pattern(pattern: &str) -> std::result::Result<Vec<Tok>, String> {
    let chars: Vec<char> = pattern.trim().chars().collect();
    let mut toks: Vec<Tok> = Vec::new();
    let mut lit: Vec<char> = Vec::new();
    let mut i = 0;
    let flush = |lit: &mut Vec<char>, toks: &mut Vec<Tok>| {
        if !lit.is_empty() {
            toks.push(Tok::Lit(std::mem::take(lit)));
        }
    };
    while i < chars.len() {
        let rest: String = chars[i..].iter().collect::<String>().to_lowercase();
        if chars[i] == '*' {
            flush(&mut lit, &mut toks);
            toks.push(Tok::Any);
            i += 1;
        } else if chars[i] == '$' {
            flush(&mut lit, &mut toks);
            if let Some(n) = ["$kürzel", "$kuerzel", "$kurzel"].iter().find(|v| rest.starts_with(*v)).map(|v| v.chars().count()) {
                toks.push(Tok::Short);
                i += n;
            } else if rest.starts_with("$datum") {
                i += "$datum".len();
                let mut format = "dd.mm.yyyy".to_string();
                if chars.get(i) == Some(&'[') {
                    let end = chars[i..].iter().position(|c| *c == ']').ok_or("Beim Datumsformat fehlt die schließende Klammer „]“.")?;
                    format = chars[i + 1..i + end].iter().collect();
                    i += end + 1;
                }
                toks.extend(parse_date_format(&format)?);
            } else {
                return Err(format!("Unbekannte Variable bei „{}“: möglich sind $kürzel und $datum[…].", chars[i..].iter().take(10).collect::<String>()));
            }
        } else {
            lit.push(chars[i]);
            i += 1;
        }
    }
    flush(&mut lit, &mut toks);
    let has = |p: Part| toks.iter().filter(|t| matches!(t, Tok::Num(q, ..) if *q == p)).count();
    if !toks.contains(&Tok::Short) {
        return Err("Das Muster braucht $kürzel.".into());
    }
    if toks.iter().filter(|t| **t == Tok::Short).count() > 1 {
        return Err("$kürzel darf nur einmal vorkommen.".into());
    }
    if has(Part::Day) != 1 || has(Part::Month) != 1 || has(Part::Year) != 1 {
        return Err("Das Muster braucht $datum[…] mit Tag, Monat und Jahr (z. B. $datum[dd.mm.yyyy]).".into());
    }
    if toks.windows(2).any(|w| matches!(w, [Tok::Short | Tok::Any, Tok::Short | Tok::Any])) {
        return Err("Zwischen $kürzel und * muss ein fester Text stehen (z. B. „_“).".into());
    }
    Ok(toks)
}

fn parse_date_format(format: &str) -> std::result::Result<Vec<Tok>, String> {
    let chars: Vec<char> = format.chars().collect();
    let mut out = Vec::new();
    let mut lit = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].to_ascii_lowercase();
        let run = chars[i..].iter().take_while(|x| x.to_ascii_lowercase() == c).count();
        let tok = match (c, run) {
            ('d' | 't', 1) => Some(Tok::Num(Part::Day, 1, 2)),
            ('d' | 't', 2) => Some(Tok::Num(Part::Day, 2, 2)),
            ('m', 1) => Some(Tok::Num(Part::Month, 1, 2)),
            ('m', 2) => Some(Tok::Num(Part::Month, 2, 2)),
            ('y' | 'j', 2) => Some(Tok::Num(Part::Year, 2, 2)),
            ('y' | 'j', 4) => Some(Tok::Num(Part::Year, 4, 4)),
            ('d' | 't' | 'm' | 'y' | 'j', _) => return Err(format!("Datumsformat „{format}“: bitte dd, mm und yyyy (oder tt, mm, jjjj) verwenden.")),
            _ => None,
        };
        match tok {
            Some(t) => {
                if !lit.is_empty() {
                    out.push(Tok::Lit(std::mem::take(&mut lit)));
                }
                out.push(t);
                i += run;
            }
            None => {
                lit.push(chars[i]);
                i += 1;
            }
        }
    }
    if !lit.is_empty() {
        out.push(Tok::Lit(lit));
    }
    Ok(out)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Caught {
    short: String,
    day: u32,
    month: u32,
    year: i32,
}

/// Matches the whole name (without extension); literals ignore case. Shortest match first for $kürzel and `*`.
fn match_name(toks: &[Tok], name: &str) -> Option<Caught> {
    fn go(toks: &[Tok], s: &[char], caught: &mut Caught) -> bool {
        let Some((first, rest)) = toks.split_first() else { return s.is_empty() };
        match first {
            Tok::Lit(lit) => {
                s.len() >= lit.len()
                    && s.iter().zip(lit).all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
                    && go(rest, &s[lit.len()..], caught)
            }
            Tok::Short | Tok::Any => {
                for n in 1..=s.len() {
                    if matches!(first, Tok::Short) {
                        caught.short = s[..n].iter().collect();
                    }
                    if go(rest, &s[n..], caught) {
                        return true;
                    }
                }
                false
            }
            Tok::Num(part, min, max) => {
                for n in (*min..=(*max).min(s.len())).rev() {
                    if !s[..n].iter().all(char::is_ascii_digit) {
                        continue;
                    }
                    let value: String = s[..n].iter().collect();
                    let value: i32 = value.parse().unwrap_or(0);
                    let before = caught.clone();
                    match part {
                        Part::Day => caught.day = value as u32,
                        Part::Month => caught.month = value as u32,
                        Part::Year => caught.year = if n == 2 { 2000 + value } else { value },
                    }
                    if go(rest, &s[n..], caught) {
                        return true;
                    }
                    *caught = before;
                }
                false
            }
        }
    }
    let chars: Vec<char> = name.chars().collect();
    let mut caught = Caught::default();
    go(toks, &chars, &mut caught).then_some(caught)
}

/// The text of a .docx: paragraphs as lines, tabs and line breaks kept, deleted (tracked) text left out.
pub(crate) fn docx_text(path: &Path) -> std::result::Result<String, String> {
    let file = std::fs::File::open(path).map_err(|_| "ließ sich nicht öffnen".to_string())?;
    if file.metadata().map(|m| m.len()).unwrap_or(0) > MAX_FILE {
        return Err("größer als 20 MB".into());
    }
    let mut zip = zip::ZipArchive::new(file).map_err(|_| "ist keine gültige Word-Datei (.docx)".to_string())?;
    let entry = zip.by_name("word/document.xml").map_err(|_| "ist keine gültige Word-Datei (.docx)".to_string())?;
    if entry.size() > MAX_XML {
        return Err("Inhalt zu groß".into());
    }
    let mut xml = String::new();
    entry.take(MAX_XML).read_to_string(&mut xml).map_err(|_| "ließ sich nicht lesen".to_string())?;
    let doc = roxmltree::Document::parse(&xml).map_err(|_| "ließ sich nicht lesen (beschädigt?)".to_string())?;
    let mut out = String::new();
    walk(doc.root(), &mut out);
    Ok(tidy(&out))
}

fn walk(node: roxmltree::Node, out: &mut String) {
    for child in node.children().filter(|c| c.is_element()) {
        let in_w = child.tag_name().namespace() == Some(W);
        match (in_w, child.tag_name().name()) {
            (true, "t") => out.push_str(child.text().unwrap_or("")),
            (true, "tab") => out.push('\t'),
            (true, "br" | "cr") => out.push('\n'),
            (true, "p") => {
                walk(child, out);
                out.push('\n');
            }
            (true, "delText" | "instrText") => {}
            _ => walk(child, out),
        }
    }
}

/// Trailing spaces off, at most one empty line in a row, none at start or end.
fn tidy(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim_end) {
        if line.is_empty() && out.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        out.push(line);
    }
    while out.last() == Some(&"") {
        out.pop();
    }
    out.join("\n")
}

#[derive(Debug, Serialize)]
pub(crate) struct WordRow {
    file: String,
    kuerzel: String,
    client: String,
    date: String,
    chars: usize,
    /// The first words of the text, for checking.
    snippet: String,
    /// "new" (new session), "fill" (text into an existing session), "" (skipped)
    action: String,
    errors: Vec<String>,
    warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct WordPreview {
    folder: String,
    rows: Vec<WordRow>,
    problems: Vec<String>,
    ok: usize,
    failed: usize,
    truncated: bool,
}

fn folder_name(dir: &Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.to_string_lossy().into_owned())
}

/// The Word files of the folder (not its subfolders), sorted by name; `.doc` and others are listed only to say so.
fn files_in(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|_| crate::error::CoreError { code: "invalid".into(), message: "Der Ordner ließ sich nicht lesen.".into() })?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            // "~$…" are Word's lock files while a document is open.
            !name.starts_with("~$") && !name.starts_with('.') && (name.ends_with(".docx") || name.ends_with(".doc"))
        })
        .collect();
    files.sort();
    Ok(files)
}

fn check(ctx: &Ctx, dir: &Path, args: &WordArgs) -> Result<WordPreview> {
    let mut preview = WordPreview { folder: folder_name(dir), rows: Vec::new(), problems: Vec::new(), ok: 0, failed: 0, truncated: false };
    let toks = match parse_pattern(&args.pattern) {
        Ok(t) => t,
        Err(e) => {
            preview.problems.push(e);
            return Ok(preview);
        }
    };
    let fields = settings::fields(ctx)?;
    let Some((field_id, field)) = fields.iter().find(|(id, _)| *id == args.field_id).or(fields.first()) else {
        preview.problems.push("Es gibt noch keine Sitzungsfelder (Einstellungen → Sitzungen → Sitzungsfelder).".into());
        return Ok(preview);
    };
    let mut files = files_in(dir)?;
    if files.is_empty() {
        preview.problems.push("In diesem Ordner sind keine Word-Dateien (.docx).".into());
        return Ok(preview);
    }
    if files.len() > MAX_FILES {
        files.truncate(MAX_FILES);
        preview.truncated = true;
    }
    let clients = client_index(ctx, MatchBy::Kuerzel)?;
    // (client, date) → existing session ids, oldest first
    let mut existing: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (id, f) in ctx.store.list(SESSION)? {
        let client = f.get("client_id").and_then(Value::as_str).unwrap_or("").to_string();
        let date = f.get("date").and_then(Value::as_str).unwrap_or("").to_string();
        existing.entry((client, date)).or_default().push(id);
    }
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();

    for path in files {
        let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut row = WordRow { file: file.clone(), kuerzel: String::new(), client: String::new(), date: String::new(), chars: 0, snippet: String::new(), action: String::new(), errors: Vec::new(), warnings: Vec::new() };
        let lower = file.to_lowercase();
        if !lower.ends_with(".docx") {
            row.errors.push("altes Word-Format (.doc): bitte in Word als .docx speichern".into());
        } else {
            let stem = &file[..file.len() - ".docx".len()];
            match match_name(&toks, stem) {
                None => row.errors.push("Dateiname passt nicht zum Muster".into()),
                Some(c) => {
                    row.kuerzel = c.short.clone();
                    let iso = format!("{:04}-{:02}-{:02}", c.year, c.month, c.day);
                    if parse_date(&iso).is_none() {
                        row.errors.push(format!("{:02}.{:02}.{:04} ist kein gültiges Datum", c.day, c.month, c.year));
                    } else {
                        row.date = iso.clone();
                    }
                    match clients.get(&norm(&c.short)).map(Vec::as_slice) {
                        Some([(id, client)]) => {
                            row.client = client.full_name();
                            if !row.date.is_empty() {
                                let key = (id.clone(), iso);
                                if !seen.insert(key.clone()) {
                                    row.errors.push("noch eine Datei für dieselbe Sitzung (gleiches Kürzel und Datum)".into());
                                } else {
                                    import_file(ctx, &path, &key, existing.get(&key), field_id, &field.label, &mut row)?;
                                }
                            }
                        }
                        Some([_, _, ..]) => row.errors.push(format!("Kürzel „{}“ haben mehrere Klient:innen", c.short)),
                        _ => row.errors.push(format!("keine Klient:in mit Kürzel „{}“", c.short)),
                    }
                }
            }
        }
        if row.errors.is_empty() {
            preview.ok += 1;
        } else {
            row.action.clear();
            preview.failed += 1;
        }
        preview.rows.push(row);
    }
    Ok(preview)
}

/// Reads one file and saves it into the session (the caller's transaction decides whether it stays).
fn import_file(ctx: &Ctx, path: &Path, key: &(String, String), sessions: Option<&Vec<String>>, field_id: &str, label: &str, row: &mut WordRow) -> Result<()> {
    let text = match docx_text(path) {
        Ok(t) => t,
        Err(e) => {
            row.errors.push(format!("Datei {e}"));
            return Ok(());
        }
    };
    if text.trim().is_empty() {
        row.errors.push("Datei enthält keinen Text".into());
        return Ok(());
    }
    row.chars = text.chars().count();
    row.snippet = text.split_whitespace().take(14).collect::<Vec<_>>().join(" ");
    let entries = json!({ field_id: {"text": text} });
    // An existing session of that day whose field is still empty takes the text.
    let mut target = None;
    for id in sessions.into_iter().flatten() {
        let current = session::get(ctx, id)?;
        let have = current.get("entries").and_then(|e| e.get(field_id)).and_then(|e| e.get("text")).and_then(Value::as_str).unwrap_or("").to_string();
        if have.trim() == text.trim() {
            row.errors.push("schon übernommen (gleicher Text in dieser Sitzung)".into());
            return Ok(());
        }
        if have.trim().is_empty() {
            target = Some(id.clone());
            break;
        }
    }
    let mut patch = Map::new();
    patch.insert("entries".into(), entries);
    match &target {
        Some(id) => {
            row.action = "fill".into();
            session::save(ctx, Some(id), &patch)?;
        }
        None => {
            if sessions.is_some_and(|s| !s.is_empty()) {
                row.warnings.push(format!("an diesem Tag gibt es schon eine Sitzung mit Text in „{label}“: neue Sitzung angelegt"));
            }
            row.action = "new".into();
            patch.insert("client_id".into(), json!(key.0));
            patch.insert("date".into(), json!(key.1));
            session::save(ctx, None, &patch)?;
        }
    }
    Ok(())
}

impl Core {
    /// The folder the shell's dialog returned; kept in memory until the vault locks.
    pub(crate) fn import_word_folder(&self, args: &FolderArgs) -> Result<Value> {
        let dir = PathBuf::from(&args.path);
        if args.path.is_empty() || !dir.is_dir() {
            return invalid("Bitte einen Ordner wählen.");
        }
        let files = files_in(&dir)?;
        let docx = files.iter().filter(|p| p.to_string_lossy().to_lowercase().ends_with(".docx")).count();
        let mut state = self.state();
        state.ready()?;
        state.word_dir = Some(dir.clone());
        Ok(json!({"folder": folder_name(&dir), "files": docx, "old_format": files.len() - docx}))
    }

    fn word_dir(&self) -> Result<PathBuf> {
        let state = self.state();
        state.ready()?;
        state.word_dir.clone().ok_or_else(|| crate::error::CoreError { code: "invalid".into(), message: "Bitte zuerst einen Ordner wählen.".into() })
    }

    /// Reads and checks every file, writes nothing.
    pub(crate) fn import_word_preview(&self, args: &WordArgs) -> Result<Value> {
        let dir = self.word_dir()?;
        Ok(serde_json::to_value(self.dry_run(|ctx| check(ctx, &dir, args))?)?)
    }

    /// Checks again and takes over every file that can be, in one transaction.
    pub(crate) fn import_word_run(&self, args: &WordArgs) -> Result<Value> {
        let dir = self.word_dir()?;
        self.write(|ctx| {
            let preview = check(ctx, &dir, args)?;
            if let Some(problem) = preview.problems.first() {
                return invalid(problem.clone());
            }
            if preview.ok == 0 {
                return invalid("Nichts zu importieren: keine Datei lässt sich übernehmen. Bitte die Vorschau prüfen.");
            }
            let filled = preview.rows.iter().filter(|r| r.action == "fill").count();
            Ok(json!({"created": preview.ok - filled, "filled": filled, "skipped": preview.failed}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_match_file_names() {
        let toks = parse_pattern("X_$kürzel_$datum[dd.mm.yyyy]").unwrap();
        assert_eq!(match_name(&toks, "X_NiMu_05.03.2026"), Some(Caught { short: "NiMu".into(), day: 5, month: 3, year: 2026 }));
        assert_eq!(match_name(&toks, "x_Ni_Mu_05.03.2026").map(|c| c.short), Some("Ni_Mu".into()), "the code may hold the separator");
        assert_eq!(match_name(&toks, "X_NiMu_5.3.2026"), None, "dd needs two digits");
        assert_eq!(match_name(&toks, "Y_NiMu_05.03.2026"), None);
        let toks = parse_pattern("$datum[jjjjmmtt] $kuerzel *").unwrap();
        assert_eq!(match_name(&toks, "20261231 KiPr Protokoll"), Some(Caught { short: "KiPr".into(), day: 31, month: 12, year: 2026 }));
        let toks = parse_pattern("$kürzel-$datum[d.m.yy]").unwrap();
        assert_eq!(match_name(&toks, "PaBe-7.11.25"), Some(Caught { short: "PaBe".into(), day: 7, month: 11, year: 2025 }));
        let toks = parse_pattern("$kürzel_$datum").unwrap();
        assert_eq!(match_name(&toks, "AdVo_01.02.2024").map(|c| (c.day, c.month)), Some((1, 2)), "default format dd.mm.yyyy");
    }

    #[test]
    fn bad_patterns_say_why() {
        assert!(parse_pattern("X_$datum[dd.mm.yyyy]").unwrap_err().contains("$kürzel"));
        assert!(parse_pattern("$kürzel_$datum[dd.mm]").unwrap_err().contains("Jahr"));
        assert!(parse_pattern("$kürzel*_$datum").unwrap_err().contains("fester Text"));
        assert!(parse_pattern("$name_$datum").unwrap_err().contains("Unbekannte Variable"));
        assert!(parse_pattern("$kürzel_$datum[ddd.mm.yyyy]").is_err());
        assert!(parse_pattern("$kürzel_$datum[dd.mm.yyyy").is_err());
    }

    #[test]
    fn docx_text_keeps_paragraphs() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.docx");
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="{W}"><w:body>
            <w:p><w:r><w:t>Erste</w:t></w:r><w:r><w:t xml:space="preserve"> Zeile</w:t></w:r></w:p>
            <w:p/><w:p/><w:p><w:r><w:t>A</w:t><w:tab/><w:t>B</w:t><w:br/><w:t>C</w:t></w:r><w:del><w:r><w:delText>weg</w:delText></w:r></w:del></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Zelle</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:body></w:document>"#
        );
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        zip.finish().unwrap();
        assert_eq!(docx_text(&path).unwrap(), "Erste Zeile\n\nA\tB\nC\nZelle");
        std::fs::write(dir.path().join("b.docx"), b"not a zip").unwrap();
        assert!(docx_text(&dir.path().join("b.docx")).is_err());
    }
}
