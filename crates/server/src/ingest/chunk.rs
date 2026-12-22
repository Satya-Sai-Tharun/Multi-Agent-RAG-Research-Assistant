use super::extract::Page;

/// Small enough that several fit in a small model's context.
const MAX_TOKENS: usize = 300;

#[derive(Debug, PartialEq)]
pub struct Chunk {
    pub page: Option<i32>,
    pub heading: Option<String>,
    pub text: String,
    pub tokens: usize,
}

/// Chunks never cross a page, so each one can be cited by page.
pub fn split(pages: &[Page]) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    for page in pages {
        let mut heading: Option<String> = None;
        let mut text = String::new();
        let mut tokens = 0;
        let mut flush = |text: &mut String, tokens: &mut usize, heading: &Option<String>| {
            let done = std::mem::take(text);
            let count = std::mem::take(tokens);
            if done.contains(char::is_alphanumeric) {
                chunks.push(Chunk {
                    page: page.number,
                    heading: heading.clone(),
                    text: done.trim().to_owned(),
                    tokens: count,
                });
            }
        };
        let lines: Vec<&str> = page.text.lines().map(str::trim).collect();
        for (i, line) in lines.iter().enumerate() {
            let starts_block = i == 0 || lines[i - 1].is_empty();
            let has_body = lines.get(i + 1).is_some_and(|next| !next.is_empty())
                || lines.get(i + 2).is_some_and(|next| !next.is_empty());
            if starts_block && has_body && is_heading(line) {
                flush(&mut text, &mut tokens, &heading);
                heading = Some(line.trim_start_matches('#').trim().to_owned());
                continue;
            }
            for piece in pieces(line) {
                let size = estimate_tokens(&piece);
                if tokens + size > MAX_TOKENS {
                    flush(&mut text, &mut tokens, &heading);
                }
                text.push_str(&piece);
                text.push('\n');
                tokens += size;
            }
        }
        flush(&mut text, &mut tokens, &heading);
    }
    chunks
}

/// ponytail: a guess from the text alone, because the extractor does not report font
/// sizes here. A wrong guess only changes where a chunk starts.
fn is_heading(line: &str) -> bool {
    if line.starts_with("# ") || line.starts_with("## ") || line.starts_with("### ") {
        return true;
    }
    line.chars().count() <= 80
        && line
            .chars()
            .next()
            .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())
        && line.contains(char::is_alphabetic)
        && !line.ends_with(['.', ',', ';', ':', '?', '!'])
}

/// The line itself, or parts of it if it alone would exceed a chunk.
fn pieces(line: &str) -> Vec<String> {
    if estimate_tokens(line) <= MAX_TOKENS {
        return vec![line.to_owned()];
    }
    let mut parts = vec![String::new()];
    let mut size = 0;
    for word in line.split_inclusive(char::is_whitespace) {
        // Text without spaces, such as Japanese, arrives here as one long word.
        let letters: Vec<char> = word.chars().collect();
        for part in letters.chunks(MAX_TOKENS / 2) {
            let part: String = part.iter().collect();
            let cost = estimate_tokens(&part);
            if size + cost > MAX_TOKENS {
                parts.push(String::new());
                size = 0;
            }
            if let Some(last) = parts.last_mut() {
                last.push_str(&part);
            }
            size += cost;
        }
    }
    parts
}

/// ponytail: an estimate that leans high, so that a budget built on it is safe for any
/// model. Use the model's own tokenizer if the wasted space starts to matter.
pub fn estimate_tokens(text: &str) -> usize {
    text.split_whitespace()
        .map(|word| {
            let letters = word.chars().filter(|c| c.is_ascii_alphanumeric()).count();
            let others = word.chars().count() - letters;
            letters.div_ceil(4) + others
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(number: i32, text: &str) -> Page {
        Page {
            number: Some(number),
            text: text.into(),
        }
    }

    #[test]
    fn keeps_pages_apart_and_headings_with_their_text() {
        let chunks = split(&[
            page(1, "Travel\nBook trains early.\n\nMeals\nLunch is 15 euros."),
            page(2, "continued without a heading."),
        ]);
        let seen: Vec<_> = chunks
            .iter()
            .map(|c| (c.page, c.heading.as_deref(), c.text.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (Some(1), Some("Travel"), "Book trains early."),
                (Some(1), Some("Meals"), "Lunch is 15 euros."),
                (Some(2), None, "continued without a heading."),
            ]
        );
    }

    #[test]
    fn loses_no_text_and_respects_the_limit() {
        let words: String = (0..2000).map(|i| format!("word{i} ")).collect();
        let kana = "あ".repeat(1000);
        for text in [words.as_str(), kana.as_str(), &words.replace(' ', "\n")] {
            let chunks = split(&[page(1, text)]);
            assert!(chunks.len() > 1);
            assert!(
                chunks.iter().all(|c| c.tokens <= MAX_TOKENS),
                "{:?}",
                chunks.iter().map(|c| c.tokens).max()
            );
            let strip = |s: &str| s.split_whitespace().collect::<String>();
            let joined: String = chunks.iter().map(|c| strip(&c.text)).collect();
            assert_eq!(joined, strip(text));
        }
    }

    #[test]
    fn blank_pages_give_no_chunks() {
        assert_eq!(split(&[page(1, ""), page(2, " \n\n -- \n")]), []);
    }
}
