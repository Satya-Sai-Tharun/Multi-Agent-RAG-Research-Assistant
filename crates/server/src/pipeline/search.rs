use std::collections::HashMap;

use uuid::Uuid;

use crate::db::Passage;

/// The usual constant for reciprocal rank fusion. It softens the lead of rank 1.
const K: f64 = 60.0;

pub struct Ranked {
    pub passage: Passage,
    pub score: f64,
}

/// What to search for. A follow-up such as "What about 2025?" finds little on its own, so
/// it is also searched together with the question before it.
///
/// A planner model was tried here and removed: on the golden set it answered no better
/// and took half of the total time. See evals/README.md.
pub fn queries(previous: Option<&String>, question: &str) -> Vec<String> {
    let mut queries = vec![question.to_owned()];
    queries.extend(previous.map(|previous| format!("{previous} {question}")));
    queries
}

/// Merges ranked lists by rank alone, so their scores need not be comparable.
pub fn fuse(lists: Vec<Vec<Passage>>) -> Vec<Ranked> {
    let mut merged: HashMap<Uuid, Ranked> = HashMap::new();
    for list in lists {
        for (rank, passage) in list.into_iter().enumerate() {
            merged
                .entry(passage.chunk_id)
                .or_insert(Ranked {
                    passage,
                    score: 0.0,
                })
                .score += 1.0 / (K + rank as f64 + 1.0);
        }
    }
    let mut ranked: Vec<Ranked> = merged.into_values().collect();
    // The ID breaks ties, so the same search always gives the same order.
    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.passage.chunk_id.cmp(&b.passage.chunk_id))
    });
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::synthesize::tests::passage;

    #[test]
    fn a_passage_found_twice_beats_one_found_first_once() {
        let ids: Vec<u128> = fuse(vec![
            vec![passage(1), passage(2)],
            vec![passage(3), passage(2)],
        ])
        .iter()
        .map(|ranked| ranked.passage.chunk_id.as_u128())
        .collect();
        assert_eq!(ids, [2, 1, 3]);
    }
}
