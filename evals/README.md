# Evaluation

Measures a running server over HTTP, the way a browser uses it.

- `corpus/`: seven synthetic documents, 22 pages. Halden Instruments and everything in them is invented. A form feed separates pages; the client turns each file into a PDF.
- `golden.jsonl`: 50 questions. 28 single facts, 8 that need two pages, 4 follow-ups, 10 the documents cannot answer.
- `results/`: saved runs, including every answer.

## Run it

Use a server and worker with a **new, empty database**. The client creates the owner account itself, refuses to run if documents are present, and deletes only what it uploaded.

```bash
cargo run -p server -- eval --label my-run --api http://localhost:8080
```

The address must equal `RAG_PUBLIC_URL`. For a follow-up question the client first asks the earlier questions, so the server is judged on its own conversation.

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

- **Short conversations only.** Follow-ups here have one earlier question. In two browser tests, a broad fourth question about the Kestrel manuals got "not found", although they cover it. One of the two questions was repeated alone and after a single earlier question, and was answered 15 times out of 15. The cause is not known yet.
- **Noisy.** 16 of 50 questions changed between right and wrong across the two runs. Do not read meaning into a difference of a few points; repeat runs.
- **Small.** The corpus has 22 to 30 chunks, so recall is easier here than in real use.
- **Keyword scoring.** An answer is correct if it contains the expected terms, even if it also says something false. Declining is detected from set phrases, so an unusual wording is missed. Read the saved answers.
- **Clean PDFs.** They do not test extraction; [extraction.md](./extraction.md) does.
