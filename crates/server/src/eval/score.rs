use anyhow::Result;
use serde::Serialize;

use super::{Outcome, Question, client::Reply};

const K: usize = 5;

/// ponytail: phrase matching, not judgement. Answers are saved with the results,
/// so read them before trusting a surprising number.
const ABSTENTIONS: &[&str] = &[
    "don't have enough information",
    "do not have enough information",
    "not enough information",
    "doesn't contain enough information",
    "does not contain enough information",
    "couldn't find any relevant information",
    "could not find any relevant information",
    "no information about",
    "no information on",
    "not mentioned in",
    "not specified in",
    "not provided in",
    "does not mention",
    "doesn't mention",
    "do not mention",
];

pub fn score(q: &Question, reply: Result<Reply>) -> Outcome {
    let (reply, error) = match reply {
        Ok(reply) => (reply, None),
        Err(e) => (Reply::default(), Some(format!("{e:#}"))),
    };
    let answerable = !q.expect.is_empty();
    let abstained = error.is_none() && abstains(&reply.answer);
    let found = q
        .expect
        .iter()
        .filter(|page| reply.retrieved.iter().take(K).any(|r| r == *page))
        .count();
    let first_hit = reply.retrieved.iter().position(|r| q.expect.contains(r));
    Outcome {
        id: q.id.clone(),
        kind: q.kind.clone(),
        answerable,
        recall_at_5: ratio(found, q.expect.len()),
        reciprocal_rank: first_hit.map_or(0.0, |i| ratio(1, i + 1)),
        correct: error.is_none()
            && if answerable {
                q.contains.iter().all(|c| contains_any(&reply.answer, c))
            } else {
                abstained
            },
        abstained,
        first_token_ms: reply.first_token.map(|d| d.as_millis() as u64),
        total_ms: reply.total.as_millis() as u64,
        retrieved: reply.retrieved,
        answer: reply.answer,
        error,
    }
}

fn abstains(answer: &str) -> bool {
    let answer = answer.to_lowercase().replace('\u{2019}', "'");
    ABSTENTIONS.iter().any(|p| answer.contains(p))
}

fn contains_any(answer: &str, alternatives: &str) -> bool {
    let answer = answer.to_lowercase();
    alternatives
        .to_lowercase()
        .split('|')
        .any(|needle| contains_whole_number(&answer, needle))
}

/// Substring search in which a number never matches inside a longer one,
/// so "5" is not found in "2025".
fn contains_whole_number(text: &str, needle: &str) -> bool {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    text.match_indices(needle).any(|(at, _)| {
        let before = digit(needle.chars().next()) && digit(text[..at].chars().next_back());
        let after =
            digit(needle.chars().next_back()) && digit(text[at + needle.len()..].chars().next());
        !before && !after
    })
}

fn ratio(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

#[derive(Debug, Serialize)]
pub struct Summary {
    questions: usize,
    errors: usize,
    /// Retrieval, over answerable questions.
    recall_at_5: f64,
    mrr: f64,
    /// Share of answerable questions whose answer holds every expected keyword.
    answer_accuracy: f64,
    /// Share of answerable questions the system declined.
    wrongly_abstained: f64,
    /// Share of unanswerable questions the system declined.
    abstention: f64,
    first_token_ms_p50: u64,
    first_token_ms_p95: u64,
    total_ms_p50: u64,
    total_ms_p95: u64,
}

impl Summary {
    pub fn new(outcomes: &[Outcome]) -> Self {
        let (yes, no): (Vec<&Outcome>, Vec<&Outcome>) = outcomes.iter().partition(|o| o.answerable);
        let mean = |f: fn(&Outcome) -> f64| {
            if yes.is_empty() {
                0.0
            } else {
                yes.iter().map(|o| f(o)).sum::<f64>() / yes.len() as f64
            }
        };
        let count = |set: &[&Outcome], f: fn(&Outcome) -> bool| {
            ratio(set.iter().filter(|o| f(o)).count(), set.len())
        };
        let first: Vec<u64> = outcomes.iter().filter_map(|o| o.first_token_ms).collect();
        let total: Vec<u64> = outcomes
            .iter()
            .filter(|o| o.error.is_none())
            .map(|o| o.total_ms)
            .collect();
        Self {
            questions: outcomes.len(),
            errors: outcomes.iter().filter(|o| o.error.is_some()).count(),
            recall_at_5: mean(|o| o.recall_at_5),
            mrr: mean(|o| o.reciprocal_rank),
            answer_accuracy: count(&yes, |o| o.correct),
            wrongly_abstained: count(&yes, |o| o.abstained),
            abstention: count(&no, |o| o.abstained),
            first_token_ms_p50: percentile(&first, 50),
            first_token_ms_p95: percentile(&first, 95),
            total_ms_p50: percentile(&total, 50),
            total_ms_p95: percentile(&total, 95),
        }
    }
}

/// Nearest-rank percentile.
fn percentile(values: &[u64], p: usize) -> u64 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = (sorted.len() * p).div_ceil(100).max(1);
    sorted.get(rank - 1).copied().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::Page;

    fn page(doc: &str, page: u32) -> Page {
        Page {
            doc: doc.into(),
            page,
        }
    }

    fn question(expect: Vec<Page>, contains: &[&str]) -> Question {
        Question {
            id: "q".into(),
            kind: "fact".into(),
            question: String::new(),
            expect,
            contains: contains.iter().map(|s| (*s).into()).collect(),
            history: vec![],
        }
    }

    #[test]
    fn numbers_match_whole_only() {
        assert!(!contains_any("the 2025 policy", "5"));
        assert!(contains_any("after 5 days", "5|five"));
        assert!(contains_any("Five days", "5|five"));
        assert!(contains_any("2.4 degrees", "2.4"));
        assert!(contains_any("corroded relay", "corro"));
    }

    #[test]
    fn scores_partial_retrieval() {
        let reply = Reply {
            answer: "24 and 36 months".into(),
            retrieved: vec![page("x", 1), page("a", 1)],
            ..Reply::default()
        };
        let q = question(vec![page("a", 1), page("b", 1)], &["24", "36"]);
        let o = score(&q, Ok(reply));
        assert_eq!(o.recall_at_5, 0.5);
        assert_eq!(o.reciprocal_rank, 0.5);
        assert!(o.correct && !o.abstained);
    }

    #[test]
    fn an_error_is_not_an_abstention() {
        let o = score(&question(vec![], &[]), Err(anyhow::anyhow!("down")));
        assert!(!o.abstained && !o.correct);
        assert!(o.error.is_some());
    }

    #[test]
    fn curly_apostrophes_still_count_as_abstaining() {
        assert!(abstains("I don\u{2019}t have enough information."));
    }

    #[test]
    fn percentiles_use_nearest_rank() {
        assert_eq!(percentile(&[], 95), 0);
        assert_eq!(percentile(&[7], 50), 7);
        assert_eq!(percentile(&[4, 1, 3, 2], 50), 2);
        assert_eq!(percentile(&[4, 1, 3, 2], 95), 4);
    }
}
