# Evaluation

Measures a running server over HTTP, the way a browser uses it.

- `corpus/`: 26 synthetic documents, 70 pages. Halden Instruments and everything in them is invented. A form feed separates pages; the client turns each file into a PDF.
- `golden.jsonl`: 140 questions. 67 single facts, 11 in words the documents do not use, 17 that need several pages, 4 follow-ups, 5 broad ones, 12 at the end of a longer conversation, 24 the documents cannot answer. The first 50 are the original set.
- `results/`: saved runs, including every answer.

## Run it

Use a server and worker with a **new, empty database**. The client creates the owner account itself, refuses to run if documents are present, and deletes only what it uploaded.

```bash
cargo run -p server -- eval --label my-run --api http://localhost:8080
```

The address must equal `RAG_PUBLIC_URL`. For a follow-up question the client first asks the earlier questions, so the server is judged on its own conversation.

## Stage 5: what did not help, 2026-12-23

Same machine and models as below. The set is now 140 questions on 26 documents, so these numbers do not compare with the 50-question ones. The two baseline runs are saved as `results/stage5-base-run1.json` and `run2.json`.

| Change | Recall@5 | MRR | Accuracy | Declined answerable | Declined unanswerable | Complete answer, p50 |
|---|---|---|---|---|---|---|
| **None, run 1** | 0.940 | 0.835 | 0.931 | 0.026 | 0.875 | 0.50 s |
| **None, run 2** | 0.940 | 0.830 | 0.922 | 0.026 | 0.875 | 0.55 s |
| Short sections joined, three earlier questions searched, run 1 | 0.951 | 0.860 | 0.922 | 0.017 | 0.875 | 0.70 s |
| The same, run 2 | 0.951 | 0.850 | 0.914 | 0.017 | 0.875 | 0.82 s |
| Three earlier questions searched | 0.944 | 0.832 | 0.931 | 0.026 | 0.875 | 0.57 s |
| Short sections joined, up to 200 tokens | 0.943 | 0.860 | 0.897 | 0.017 | 0.833 | 0.72 s |
| Five passages instead of eight | 0.940 | 0.834 | 0.853 | 0.060 | 0.917 | 0.42 s |
| Earlier questions marked as already answered | 0.940 | 0.828 | 0.914 | 0.034 | 0.875 | 0.61 s |
| Reranker (`llama3.2:3b` orders 12 passages, 8 used) | 0.971 | 0.758 | 0.905 | 0.026 | 0.958 | 1.05 s |
| Planner (`llama3.2:3b` adds up to 3 searches) | 0.897 | 0.774 | 0.871 | 0.043 | 0.917 | 0.97 s |

**Nothing was kept.** No change raised accuracy, and one question is 0.009. Apart from the baseline and the first change, each row is a single run.

- **Joined sections find more but answer no better.** Search alone, measured without the answer model, put 0.986 of the expected pages in the top 8, against 0.958. The small model then did worse with the longer passages.
- **The reranker declines more unanswerable questions,** 23 of 24 against 21, but declines or misses more answerable ones and doubles the time.
- **No evidence threshold works.** Cutting off weak matches at a cosine similarity of 0.65 would stop 5 of 22 unanswerable questions and also 9 of 100 answerable ones.
- **A verifier by `llama3.2:3b` is unusable.** It caught 66 of 66 sentences with a changed number, but also rejected 37 of 74 correct ones, at 2 s each.

These results are for these models and this corpus. Try the reranker and verifier again with a larger model.

## Rust server, 2026-12-23

The same models as the prototype, except that nothing uses `llama3.2:1b` any more. `RAG_CONTEXT_TOKENS=4096`, same machine, a new database for each run.

| Metric | Prototype, better run | Rust, run 1 | Rust, run 2 |
|---|---|---|---|
| Recall@5 (pages) | 0.875 | 0.975 | 0.975 |
| MRR | 0.701 | 0.892 | 0.904 |
| Answer accuracy | 0.600 | 0.975 | 1.000 |
| Declined an answerable question | 0.025 | 0.025 | 0.000 |
| Declined an unanswerable question | 0.300 | 1.000 | 1.000 |
| First token, p50 / p95 | 4.4 s / 6.6 s | 0.7 s / 1.8 s | 0.3 s / 1.1 s |
| Complete answer, p50 / p95 | 7.4 s / 10.0 s | 0.9 s / 1.9 s | 0.4 s / 1.4 s |

**This meets the bar for replacing the prototype.** Do not read it as "97% accurate": the corpus is small and clean, and the scoring is by keyword (see Limits). The answer prompt was also changed once after reading wrong answers from this same set, which had an accuracy of 0.875 before. The faults were general (answers of only `[1]`, unresolved follow-ups), but a fresh set of questions would be a fairer test.

**The planner was removed.** One run each, with the same prompt:

| | Accuracy | Recall@5 | Complete answer, p50 |
|---|---|---|---|
| Planner `llama3.2:1b` | 0.950 | 0.988 | 1.0 s |
| Planner `llama3.2:3b` | 0.950 | 0.975 | 1.4 s |
| No planner | 0.975 | 0.975 | 0.6 s |

The differences in quality are one question, so they are noise; the time is not. With only about 22 chunks, almost any search finds the right page. Splitting a question into several searches may matter in a large collection, so test it again with a larger corpus.

## Prototype baseline, 2026-12-23

Two runs, restarting the server in between. `llama3.2:3b` answers, `llama3.2:1b` plans, `nomic-embed-text` embeds; `CHUNK_SIZE=500`, `CHUNK_OVERLAP=50`, `TOP_K=8`. Ollama 0.40.25, RTX 5050 Laptop GPU with 8 GB, Windows 11.

| Metric | Run 1 | Run 2 |
|---|---|---|
| Recall@5 (pages) | 0.875 | 0.863 |
| MRR | 0.701 | 0.674 |
| Answer accuracy | 0.575 | 0.600 |
| Declined an answerable question | 0.050 | 0.025 |
| Declined an unanswerable question | 0.300 | 0.200 |
| First token, p50 / p95 | 4.4 s / 16.7 s | 4.4 s / 6.6 s |
| Complete answer, p50 / p95 | 7.8 s / 21.7 s | 7.4 s / 10.0 s |

**Reading it:** the right page is usually found, but the answer is still wrong about 4 times in 10. The model often summarises unrelated chunks instead of answering. It invents an answer to most questions the documents cannot answer, sometimes with a citation: one run credits "Canberra is the capital of Australia" to the Kestrel 200 manual. The prototype put text invented by its planner next to the real passages and never counted tokens, which would explain this, but the cause was not isolated.

**To replace the prototype,** the Rust server had to reach at least the better of the two runs, with the same models, averaged over at least two runs: recall@5 0.875, accuracy 0.600, declined unanswerable 0.300.

## Limits

- **Short conversations only.** Follow-ups here have one earlier question. In two browser tests, a broad fourth question about the Kestrel manuals got "not found", although they cover it. One of the two questions was repeated alone and after a single earlier question, and was answered 15 times out of 15. The cause is not known. The 12 long conversations added in stage 5 were all answered correctly, so the set does not reproduce it.
- **Noisy.** 16 of 50 questions changed between right and wrong across the two runs. Do not read meaning into a difference of a few points; repeat runs.
- **Small.** The corpus has 70 pages and about 200 chunks, so recall is easier here than in real use.
- **Keyword scoring.** An answer is correct if it contains the expected terms, even if it also says something false. Declining is detected from set phrases, so an unusual wording is missed. Read the saved answers.
- **Clean PDFs.** They do not test extraction; [extraction.md](./extraction.md) does.
