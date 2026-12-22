//! Text extraction. Parsers meet hostile files, so they run in a child process
//! (`rag extract`), which can be killed and whose crash harms nothing else.

use std::{
    io::{Read, Write},
    path::Path,
    process::Stdio,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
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
    Text,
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
        }
    }

    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "pdf" => Self::Pdf,
            "html" => Self::Html,
            "text" => Self::Text,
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
        Kind::Text => whole(String::from_utf8_lossy(&bytes).into_owned()),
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
    fn html_gives_text_without_scripts() {
        let html = b"<html><script>alert(1)</script><h1>Title</h1><p>Body \0text</p></html>";
        let Output::Pages(pages) = extract(Kind::Html, html.to_vec()) else {
            panic!("no pages");
        };
        assert!(pages[0].text.contains("Title") && pages[0].text.contains("Body"));
        assert!(!pages[0].text.contains("alert") && !pages[0].text.contains('\0'));
    }
}
