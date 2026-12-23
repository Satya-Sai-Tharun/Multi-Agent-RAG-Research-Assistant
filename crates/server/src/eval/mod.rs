//! Scores a running server against the golden set, over HTTP only, so the same
//! questions measure the Python prototype and the Rust server.

mod client;
pub mod pdf;
mod score;

use std::{fs, path::PathBuf, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use client::Client;
use score::Summary;

pub struct Options {
    api: String,
    label: String,
    evals: PathBuf,
}

impl Options {
    pub fn parse(args: &[String]) -> Result<Self> {
        let mut api = "http://localhost:8000/api".to_owned();
        let mut label = None;
        let mut evals = PathBuf::from("evals");
        for pair in args.chunks(2) {
            let [flag, value] = pair else {
                bail!("{} needs a value", pair[0]);
            };
            match flag.as_str() {
                "--api" => api = value.trim_end_matches('/').to_owned(),
                "--label" => label = Some(value.clone()),
                "--evals" => evals = value.into(),
                other => bail!("unknown option {other}"),
            }
        }
        let label = label.context("--label is required; it names the results file")?;
        ensure!(
            !label.is_empty()
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)),
            "--label may contain only letters, digits, '-', '_' and '.'"
        );
        Ok(Self { api, label, evals })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub doc: String,
    pub page: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Question {
    pub id: String,
    pub kind: String,
    pub question: String,
    /// Pages holding the answer. Empty means the documents cannot answer it.
    pub expect: Vec<Page>,
    /// Every entry must appear in the answer; `a|b` accepts either.
    pub contains: Vec<String>,
    #[serde(default)]
    pub history: Vec<Message>,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub id: String,
    pub kind: String,
    pub answerable: bool,
    pub recall_at_5: f64,
    pub reciprocal_rank: f64,
    pub correct: bool,
    pub abstained: bool,
    pub first_token_ms: Option<u64>,
    pub total_ms: u64,
    pub retrieved: Vec<Page>,
    pub answer: String,
    pub error: Option<String>,
}

#[derive(Serialize)]
struct Report {
    label: String,
    summary: Summary,
    outcomes: Vec<Outcome>,
}

pub async fn run(options: Options) -> Result<()> {
    let golden = fs::read_to_string(options.evals.join("golden.jsonl"))?;
    let questions = golden
        .lines()
        .map(serde_json::from_str::<Question>)
        .collect::<Result<Vec<_>, _>>()
        .context("golden.jsonl")?;

    let client = Client::new(options.api)?;
    // Other documents would change every score, and we must never delete a user's own.
    let existing = client.total_chunks().await?;
    ensure!(
        existing == 0,
        "the server already holds {existing} chunks; evaluate against an empty one"
    );

    let mut uploaded = Vec::new();
    let result = ingest_and_ask(&client, &options.evals, &questions, &mut uploaded).await;
    for id in &uploaded {
        if let Err(e) = client.delete(id).await {
            eprintln!("could not delete eval document {id}: {e:#}");
        }
    }
    let outcomes = result?;

    let summary = Summary::new(&outcomes);
    println!("{}", serde_json::to_string_pretty(&summary)?);
    let dir = options.evals.join("results");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{}.json", options.label));
    let report = Report {
        label: options.label,
        summary,
        outcomes,
    };
    fs::write(&path, serde_json::to_string_pretty(&report)? + "\n")?;
    println!("wrote {}", path.display());
    Ok(())
}

async fn ingest_and_ask(
    client: &Client,
    evals: &std::path::Path,
    questions: &[Question],
    uploaded: &mut Vec<String>,
) -> Result<Vec<Outcome>> {
    let mut files: Vec<PathBuf> = fs::read_dir(evals.join("corpus"))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    files.sort();
    for path in files {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context("corpus file name")?
            .to_owned();
        let text = fs::read_to_string(&path)?;
        let pages: Vec<&str> = text.split('\u{c}').collect();
        let id = client.upload(&name, pdf::render(&pages)).await?;
        uploaded.push(id.clone());
        let chunks = client.wait_ready(&id, Duration::from_secs(120)).await?;
        ensure!(chunks > 0, "{name} was ingested with no chunks");
        println!("ingested {name}: {chunks} chunks");
    }

    let mut outcomes = Vec::with_capacity(questions.len());
    for q in questions {
        let reply = client.ask(q).await;
        let outcome = score::score(q, reply);
        println!(
            "{} {:<12} recall@5={:.2} correct={} abstained={} {} ms{}",
            outcome.id,
            outcome.kind,
            outcome.recall_at_5,
            outcome.correct,
            outcome.abstained,
            outcome.total_ms,
            outcome
                .error
                .as_deref()
                .map(|e| format!(" ERROR {e}"))
                .unwrap_or_default()
        );
        outcomes.push(outcome);
    }
    Ok(outcomes)
}
