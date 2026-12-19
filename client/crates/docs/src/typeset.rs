//! Typst as a library: a tiny in-memory world with the bundled fonts.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::LazyLock;

use typst::diag::{FileError, FileResult, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World};
use typst_layout::PagedDocument;

use crate::DocError;

/// DejaVu Sans is the face of today's invoices (WeasyPrint `font-family: "DejaVu Sans"`); the Mono cut is for
/// the recovery key. The others are the invoice fonts the practice can choose (`INVOICE_FONTS`). Free licences,
/// see `fonts/LICENSE`.
const FONT_FILES: [&[u8]; 19] = [
    include_bytes!("../fonts/DejaVuSans.ttf"),
    include_bytes!("../fonts/DejaVuSans-Bold.ttf"),
    include_bytes!("../fonts/DejaVuSans-Oblique.ttf"),
    include_bytes!("../fonts/DejaVuSans-BoldOblique.ttf"),
    include_bytes!("../fonts/DejaVuSansMono.ttf"),
    include_bytes!("../fonts/DejaVuSansMono-Bold.ttf"),
    include_bytes!("../fonts/OpenSans-Regular.ttf"),
    include_bytes!("../fonts/OpenSans-Bold.ttf"),
    include_bytes!("../fonts/OpenSans-Italic.ttf"),
    include_bytes!("../fonts/SourceSans3-Regular.ttf"),
    include_bytes!("../fonts/SourceSans3-Bold.ttf"),
    include_bytes!("../fonts/Roboto-Regular.ttf"),
    include_bytes!("../fonts/Roboto-Bold.ttf"),
    include_bytes!("../fonts/Comfortaa-Regular.ttf"),
    include_bytes!("../fonts/Comfortaa-Bold.ttf"),
    include_bytes!("../fonts/LibertinusSerif-Regular.otf"),
    include_bytes!("../fonts/LibertinusSerif-Bold.otf"),
    include_bytes!("../fonts/LibertinusSerif-Italic.otf"),
    include_bytes!("../fonts/LibertinusSerif-BoldItalic.otf"),
];

/// The fonts an invoice may be set in (family names as Typst knows them); the first is the default.
pub const INVOICE_FONTS: [&str; 6] = ["DejaVu Sans", "Open Sans", "Source Sans 3", "Roboto", "Comfortaa", "Libertinus Serif"];

/// Immutable, built once: the standard library and the parsed fonts.
struct Base {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
}

static BASE: LazyLock<Base> = LazyLock::new(|| {
    let fonts: Vec<Font> = FONT_FILES.iter().flat_map(|data| Font::iter(Bytes::new(*data))).collect();
    Base { library: LazyHash::new(Library::default()), book: LazyHash::new(FontBook::from_fonts(&fonts)), fonts }
});

struct DocWorld {
    main: Source,
    /// Virtual files next to the template: `data.json`, images.
    files: Vec<(String, Bytes)>,
}

fn file_id(name: &str) -> Option<FileId> {
    Some(RootedPath::new(VirtualRoot::Project, VirtualPath::new(name).ok()?).intern())
}

impl World for DocWorld {
    fn library(&self) -> &LazyHash<Library> {
        &BASE.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &BASE.book
    }

    fn main(&self) -> FileId {
        self.main.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            Ok(self.main.clone())
        } else {
            Err(FileError::NotSource)
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        // Only the files handed in exist: a template can never read from disk.
        if matches!(id.root(), VirtualRoot::Project) {
            let wanted = id.vpath().get_without_slash();
            if let Some((_, data)) = self.files.iter().find(|(name, _)| name == wanted) {
                return Ok(data.clone());
            }
        }
        Err(FileError::AccessDenied)
    }

    fn font(&self, index: usize) -> Option<Font> {
        BASE.fonts.get(index).cloned()
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        None // dates come in as text; nothing in a document depends on the clock
    }
}

fn messages(diagnostics: &[SourceDiagnostic]) -> String {
    let mut out: Vec<String> = Vec::new();
    for d in diagnostics {
        let mut line = d.message.to_string();
        for hint in &d.hints {
            line.push_str(&format!(" (hint: {})", hint.v));
        }
        out.push(line);
    }
    if out.is_empty() {
        out.push("unknown error".into());
    }
    out.join("; ")
}

/// Compiles a Typst source with the given virtual files to PDF bytes.
///
/// `source` is always one of our own templates; everything that comes from the user travels in `files`
/// (JSON, images) and is only ever read as data.
pub(crate) fn pdf(source: &str, files: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, DocError> {
    pdf_paged(source, files).map(|(bytes, _)| bytes)
}

/// Like [`pdf`], also answering the number of pages.
pub(crate) fn pdf_paged(source: &str, files: Vec<(String, Vec<u8>)>) -> Result<(Vec<u8>, usize), DocError> {
    let main_id = file_id("main.typ").ok_or_else(|| DocError::Typeset("bad main path".into()))?;
    let world = DocWorld {
        main: Source::new(main_id, source.to_string()),
        files: files.into_iter().map(|(name, data)| (name, Bytes::new(data))).collect(),
    };
    // Typst reports problems as diagnostics; the guard is for bugs in it or in an image decoder.
    let result = catch_unwind(AssertUnwindSafe(|| {
        let document = typst::compile::<PagedDocument>(&world).output.map_err(|e| messages(e.as_slice()))?;
        let pages = document.pages().len();
        typst_pdf::pdf(&document, &typst_pdf::PdfOptions::default()).map(|b| (b, pages)).map_err(|e| messages(e.as_slice()))
    }));
    match result {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(text)) => Err(DocError::Typeset(text)),
        Err(_) => Err(DocError::Typeset("the typesetter panicked".into())),
    }
}

/// "png" or "jpg" by the first bytes (the same test today's app uses for the letterhead file).
pub(crate) fn image_kind(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::pdf_text;

    #[test]
    fn compiles_a_plain_document() {
        let bytes = pdf("#set text(font: \"DejaVu Sans\")\nGrüß Gott", vec![]).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
        assert!(pdf_text(&bytes).contains("Grüß Gott"));
    }

    #[test]
    fn compile_errors_are_errors_not_panics() {
        for bad in ["#let x = (", "#unknown-function()", "#panic(\"boom\")", "#json(\"missing.json\")", "#read(\"/etc/passwd\")"] {
            match pdf(bad, vec![]) {
                Err(DocError::Typeset(text)) => assert!(!text.is_empty()),
                other => panic!("{bad}: {other:?}"),
            }
        }
    }

    #[test]
    fn templates_cannot_read_outside_their_files() {
        assert!(pdf("#read(\"../../../etc/hostname\")", vec![]).is_err());
        assert!(pdf("#import \"@preview/cetz:0.3.0\"", vec![]).is_err());
        let ok = pdf("#read(\"a.txt\")", vec![("a.txt".into(), b"hallo".to_vec())]).unwrap();
        assert!(pdf_text(&ok).contains("hallo"));
    }

    #[test]
    fn all_bundled_fonts_load() {
        assert_eq!(BASE.fonts.len(), 19);
        assert!(BASE.book.contains_family("dejavu sans"));
        assert!(BASE.book.contains_family("dejavu sans mono"));
    }
}
