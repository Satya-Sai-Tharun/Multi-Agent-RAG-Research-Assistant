# PDF extractor choice (gate 2), 2026-12-23

**Chosen: `pdf_oxide`** (0.3.78, MIT or Apache-2.0, pure Rust).

Compared with PDFium (through `pypdfium2` 5.16.0) and PyMuPDF 2.3, each file in its own process with a 40-second limit. `pdf_oxide` was scored through its Python package 0.3.79 and then tried from Rust.

- **25 generated files:** the golden-set corpus, seven scripts, a table, two columns drawn in interleaved order, rotation, a scan, encryption, five damaged files.
- **41 public files** from [py-pdf/sample-files](https://github.com/py-pdf/sample-files) (CC-BY-SA-4.0, not copied here).

Scores are word overlap (F1) and word order (sequence similarity), 1.0 being perfect.

| | `pdf_oxide` | PDFium | PyMuPDF |
|---|---|---|---|
| Known text, 18 files: overlap / order | **0.968 / 0.962** | 0.950 / 0.923 | 0.951 / 0.924 |
| Public files, agreement with PyMuPDF | 0.920 / 0.869 | 0.913 / 0.889 | reference |
| Golden-set corpus, 7 files | 1.000 | 1.000 | 1.000 |
| Interleaved columns, order | **1.000** | 0.516 | 0.516 |
| Crashes or timeouts | 0 | 0 | 0 |
| Total time | 4.1 s | 1.2 s | 1.4 s |

Agreement with PyMuPDF is not accuracy: several differences are words that PyMuPDF splits at a line break and `pdf_oxide` joins.

## Known weaknesses

- **Telugu** scores 0.42 (the others 0.22), so it is not usable with any of them. Hindi, Chinese, Japanese, Greek and Cyrillic score 1.0 on one short sample each.
- **Arabic** differs from PyMuPDF and was not checked against known text.
- **Formulas** come out differently from PyMuPDF.
- **Truncated files** are refused; PyMuPDF can repair some of them.
- **Scans** give no text. There is no OCR, so they fail with `no_text_found`.
- From Rust, a password-protected file reads as **empty pages without an error**. `extract.rs` checks for encryption first.
- It is a young project and has a long compile time, about 80 seconds, once per clean build.
