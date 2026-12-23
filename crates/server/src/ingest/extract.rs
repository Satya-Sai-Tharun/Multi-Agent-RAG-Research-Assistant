//! Text extraction. Parsers meet hostile files, so they run in a child process
//! (`rag extract`), which can be killed and whose crash harms nothing else.

use std::{
    io::{Cursor, Read, Write},
    path::Path,
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use quick_xml::{Reader, escape::resolve_predefined_entity, events::Event};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;

use super::Failure;

const TIME_LIMIT: Duration = Duration::from_secs(120);
const MAX_OUTPUT: u64 = 64 * 1024 * 1024;
#[cfg(unix)]
const MAX_MEMORY: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Pdf,
    Html,
    /// Plain text and Markdown.
    Text,
    Docx,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct Page {
    /// Absent for sources without pages, such as web pages.
    pub number: Option<i32>,
    pub text: String,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
enum Output {
    Pages(Vec<Page>),
    PasswordProtected,
    Unreadable,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Html => "html",
            Self::Text => "text",
            Self::Docx => "docx",
        }
    }

    /// What an uploaded file is, judged by its name. Anything unknown must be a PDF.
    pub fn of_upload(name: &str) -> Self {
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        match extension.to_ascii_lowercase().as_str() {
            "txt" | "md" | "markdown" => Self::Text,
            "docx" => Self::Docx,
            _ => Self::Pdf,
        }
    }

    /// How every file of this kind starts. Empty for text, which has no signature.
    pub fn signature(self) -> &'static [u8] {
        match self {
            Self::Pdf => b"%PDF-",
            Self::Docx => b"PK\x03\x04",
            Self::Html | Self::Text => b"",
        }
    }

    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "pdf" => Self::Pdf,
            "html" => Self::Html,
            "text" => Self::Text,
            "docx" => Self::Docx,
            _ => bail!("unknown kind of file"),
        })
    }
}

/// `rag extract <kind>`: reads the file on stdin and writes JSON to stdout.
pub fn child_main(kind: Kind) -> Result<()> {
    // ponytail: no memory limit on Windows, where only development happens.
    #[cfg(unix)]
    rlimit::Resource::AS.set(MAX_MEMORY, MAX_MEMORY)?;
    let mut bytes = Vec::new();
    std::io::stdin().lock().read_to_end(&mut bytes)?;
    let output = extract(kind, bytes);
    std::io::stdout()
        .lock()
        .write_all(&serde_json::to_vec(&output)?)?;
    Ok(())
}

/// Runs `rag extract` on a stored file.
pub async fn run(program: &Path, kind: Kind, file: &Path) -> Result<Vec<Page>, Failure> {
    let internal = |error: anyhow::Error| Failure::Transient("internal", error);
    let input = std::fs::File::open(file)
        .context("cannot open the stored file")
        .map_err(internal)?;
    let mut child = tokio::process::Command::new(program)
        .args(["extract", kind.name()])
        // The child handles untrusted input, so it gets no database URLs or keys.
        .env_clear()
        .stdin(Stdio::from(input))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("cannot start the extractor")
        .map_err(internal)?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| internal(anyhow!("the extractor has no output")))?;

    let work = async {
        let mut json = Vec::new();
        stdout.take(MAX_OUTPUT + 1).read_to_end(&mut json).await?;
        if json.len() as u64 > MAX_OUTPUT {
            return Ok(None);
        }
        let status = child.wait().await?;
        Ok::<_, std::io::Error>(Some((json, status)))
    };
    match tokio::time::timeout(TIME_LIMIT, work).await {
        Err(_) => Err(Failure::Permanent("extraction_timed_out")),
        Ok(Err(error)) => Err(internal(error.into())),
        Ok(Ok(None)) => Err(Failure::Permanent("too_much_text")),
        // A crash is caused by the file, so running it again would not help.
        Ok(Ok(Some((_, status)))) if !status.success() => {
            Err(Failure::Permanent("unreadable_file"))
        }
        Ok(Ok(Some((json, _)))) => {
            match serde_json::from_slice(&json).map_err(|error| internal(error.into()))? {
                Output::Pages(pages) => Ok(pages),
                Output::PasswordProtected => Err(Failure::Permanent("password_protected")),
                Output::Unreadable => Err(Failure::Permanent("unreadable_file")),
            }
        }
    }
}

fn extract(kind: Kind, bytes: Vec<u8>) -> Output {
    let whole = |text: String| {
        Output::Pages(vec![Page {
            number: None,
            text: clean(&text),
        }])
    };
    match kind {
        Kind::Pdf => pdf(bytes).unwrap_or(Output::Unreadable),
        Kind::Html => html2text::config::plain_no_decorate()
            .string_from_read(bytes.as_slice(), 120)
            .map_or(Output::Unreadable, whole),
        // Guessing the encoding of anything else could quietly change the words.
        Kind::Text => String::from_utf8(bytes).map_or(Output::Unreadable, |text| {
            whole(text.trim_start_matches('\u{feff}').to_owned())
        }),
        Kind::Docx => docx(bytes).map_or(Output::Unreadable, whole),
    }
}

fn pdf(bytes: Vec<u8>) -> Result<Output> {
    // The parser reads what it can of a cut-off file and returns the lost pages as blank.
    let end = &bytes[bytes.len().saturating_sub(1024)..];
    if !end.windows(5).any(|part| part == b"%%EOF") {
        return Ok(Output::Unreadable);
    }
    let document = pdf_oxide::PdfDocument::from_bytes(bytes)?;
    // Without this check a protected file reads as pages with no text. Many files are
    // encrypted with an empty password and open normally.
    if document.is_encrypted() && !document.authenticate(b"").unwrap_or(false) {
        return Ok(Output::PasswordProtected);
    }
    let pages = (0..document.page_count()?)
        .map(|index| {
            Ok(Page {
                number: Some(i32::try_from(index + 1)?),
                text: clean(&document.extract_text(index)?),
            })
        })
        .collect::<Result<_>>()?;
    Ok(Output::Pages(pages))
}

/// The text of the main part, with headings marked as in Markdown and table cells
/// separated by tabs. ponytail: headers, footers, footnotes and comments are left out.
fn docx(bytes: Vec<u8>) -> Result<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut xml = String::new();
    // A small file can unpack to an enormous one. A cut-off part is not valid XML.
    archive
        .by_name("word/document.xml")?
        .take(MAX_OUTPUT)
        .read_to_string(&mut xml)?;

    let mut reader = Reader::from_str(&xml);
    let mut text = String::new();
    let mut in_text = false;
    let mut cells = 0_u32;
    let mut open = 0_u32;
    loop {
        let event = reader.read_event()?;
        match event {
            Event::Start(_) => open += 1,
            Event::End(_) => open = open.saturating_sub(1),
            _ => {}
        }
        match event {
            Event::Start(tag) => match tag.local_name().as_ref() {
                "t" => in_text = true,
                "tc" => cells += 1,
                // Repeats the text of a shape for old versions of Word.
                "Fallback" => {
                    reader.read_to_end(tag.name())?;
                    open -= 1;
                }
                _ => {}
            },
            Event::Empty(tag) => match tag.local_name().as_ref() {
                "tab" => text.push('\t'),
                "br" | "cr" => text.push('\n'),
                "pStyle" => {
                    let style = tag.try_get_attribute("w:val")?;
                    let level = style
                        .as_ref()
                        .and_then(|style| style.value.strip_prefix("Heading"))
                        .and_then(|level| level.parse().ok());
                    if let Some(level @ 1..=6) = level {
                        text.push_str(&format!("\n{} ", "#".repeat(level)));
                    }
                }
                _ => {}
            },
            Event::End(tag) => match tag.local_name().as_ref() {
                "t" => in_text = false,
                "p" => text.push(if cells > 0 { ' ' } else { '\n' }),
                "tc" => {
                    cells = cells.saturating_sub(1);
                    text.push('\t');
                }
                "tr" => text.push('\n'),
                _ => {}
            },
            Event::Text(part) if in_text => text.push_str(&part),
            Event::GeneralRef(part) if in_text => {
                let character = match part.resolve_char_ref()? {
                    Some(character) => character.to_string(),
                    None => resolve_predefined_entity(&part)
                        .context("unknown entity")?
                        .to_owned(),
                };
                text.push_str(&character);
            }
            // The parser accepts a file that simply stops.
            Event::Eof if open > 0 => bail!("the document is cut off"),
            Event::Eof => return Ok(text),
            _ => {}
        }
    }
}

/// Postgres text cannot hold NUL, and other control characters are extraction noise.
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::pdf::render;

    #[test]
    fn reads_every_page_of_a_pdf() {
        let output = extract(Kind::Pdf, render(&["first page", "second page"]));
        let page = |n, text: &str| Page {
            number: Some(n),
            text: text.into(),
        };
        assert_eq!(
            output,
            Output::Pages(vec![page(1, "first page"), page(2, "second page")])
        );
    }

    #[test]
    fn broken_pdfs_are_unreadable_not_empty() {
        let whole = render(&["some text"]);
        for bytes in [
            &b""[..],
            b"%PDF-1.7\n",
            &whole[..whole.len() / 3],
            &whole[..whole.len() - 40],
        ] {
            assert_eq!(extract(Kind::Pdf, bytes.to_vec()), Output::Unreadable);
        }
    }

    #[test]
    fn text_must_be_utf8() {
        let text = |bytes: &[u8]| extract(Kind::Text, bytes.to_vec());
        assert_eq!(
            text("\u{feff}# Café\n".as_bytes()),
            Output::Pages(vec![Page {
                number: None,
                text: "# Café\n".into()
            }])
        );
        assert_eq!(text(b"Caf\xe9"), Output::Unreadable);
    }

    fn word(document: &str) -> Vec<u8> {
        let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        archive.start_file("word/document.xml", options).unwrap();
        archive.write_all(document.as_bytes()).unwrap();
        archive.finish().unwrap().into_inner()
    }

    #[test]
    fn docx_keeps_headings_tables_and_special_characters() {
        let body = r#"<w:document xmlns:w="w" xmlns:mc="mc"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Limits</w:t></w:r></w:p>
            <w:p><w:r><w:t xml:space="preserve">Up to </w:t></w:r><w:r><w:t>5 &lt; 6 &#233; R&amp;D</w:t></w:r><w:del><w:r><w:delText>old</w:delText></w:r></w:del></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Oslo</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>210</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <mc:AlternateContent><mc:Choice><w:p><w:r><w:t>Box</w:t></w:r></w:p></mc:Choice><mc:Fallback><w:p><w:r><w:t>Box</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent>
            </w:body></w:document>"#;
        let text = docx(word(body)).unwrap();
        assert_eq!(text, "\n## Limits\nUp to 5 < 6 é R&D\nOslo \t210 \t\nBox\n");
    }

    #[test]
    fn broken_word_files_are_unreadable_not_empty() {
        let whole = word("<w:document><w:p></w:p></w:document>");
        for bytes in [
            b"PK\x03\x04 nonsense".to_vec(),
            whole[..whole.len() / 2].to_vec(),
            word("<w:document><w:p>"),
            word("<w:document><w:t>a</w:p></w:document>"),
        ] {
            assert_eq!(extract(Kind::Docx, bytes), Output::Unreadable);
        }
    }

    #[test]
    fn html_gives_text_without_scripts() {
        let html = b"<html><script>alert(1)</script><h1>Title</h1><p>Body \0text</p></html>";
        let Output::Pages(pages) = extract(Kind::Html, html.to_vec()) else {
            panic!("no pages");
        };
        assert!(pages[0].text.contains("Title") && pages[0].text.contains("Body"));
        assert!(!pages[0].text.contains("alert") && !pages[0].text.contains('\0'));
    }
}
