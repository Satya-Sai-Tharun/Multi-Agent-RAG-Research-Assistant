# Evaluation

Measures any running version of the system over HTTP, so the Python prototype and the Rust server are judged by the same questions.

- `corpus/`: seven synthetic documents, 22 pages. Halden Instruments and everything in them is invented. A form feed separates pages; the client turns each file into a PDF.
- `golden.jsonl`: 50 questions. 28 single facts, 8 that need two pages, 4 follow-ups, 10 the documents cannot answer.
- `results/`: saved runs, including every answer.

## Run it

Start a server with **empty** storage. The client refuses to run if documents are present, and deletes only what it uploaded.

```bash
cargo run -p server -- eval --label my-run --api http://localhost:8000/api
```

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

**Reading it:** the right page is usually found, but the answer is still wrong about 4 times in 10. The model often summarises unrelated chunks instead of answering. It invents an answer to most questions the documents cannot answer, sometimes with a citation: one run credits "Canberra is the capital of Australia" to the Kestrel 200 manual. That fits the prompt problems in [ARCHITECTURE.md §1](../ARCHITECTURE.md#1-limitations-today) (items 2 and 8), but the cause has not been isolated.

**To replace the prototype,** the Rust server must reach at least the better of the two runs, with the same models, averaged over at least two runs: recall@5 0.875, accuracy 0.600, declined unanswerable 0.300.

## Limits

- **Noisy.** 16 of 50 questions changed between right and wrong across the two runs. Do not read meaning into a difference of a few points; repeat runs.
- **Small.** The corpus has about 30 chunks, so recall is easier here than in real use.
- **Keyword scoring.** An answer is correct if it contains the expected terms, even if it also says something false. Declining is detected from set phrases, so an unusual wording is missed. Read the saved answers.
- **Clean PDFs.** They do not test extraction; that is gate 2 in the plan.
