# Agents scaffold: do not extend

Only `state.py` exists here, and nothing runs it. The live agents are in `backend/agents/`. This directory is deleted in [stage 3](../../../ROADMAP.md).

The pipeline is specified in [ARCHITECTURE.md §6](../../../ARCHITECTURE.md#6-query-pipeline). These lessons from the prototype apply to `crates/server/src/pipeline/`:

- **Plan in one call.** The prototype makes 2 calls plus 2 per sub-query, in sequence.
- **Expect malformed model output.** Fall back to searching the raw question.
- **Keep HyDE out of prompts.** It is a search key. The prototype feeds it to the synthesizer.
- **Return errors as errors.** The prototype reports outages as "no relevant information".
- **Build one evidence list.** The prototype's multi-hop path skips deduplication and the chunk limit.
- **Count tokens** before sending a prompt.
- **Check evidence before generating.** A retry after streaming is too late.
- **Cite by number and resolve on the server.** Free-text `[Source: …]` markers cannot be verified.
- **Version prompts,** record the version in the trace, and measure every change.
- **Measure model choices.** Whether a 1B model plans or verifies well enough has not been tested here.
