---
rfc: 0009
title: "Literate documents extracted from Evolve programs"
status: draft
authors: [maison-protocol]
created: 2027-01-01
phase: Seed
requires: [0001, 0003, 0004, 0008]
spec: [spec/document.schema.json]
---

# RFC 0009: Literate documents extracted from Evolve programs

## Summary

An Evolve program is also its planning and training document. This RFC specifies `evo.document/v0`: a read-only view extracted from a `.evo` file's comments, docstrings, declarations, and `fitness` blocks. Humans read it as Markdown. Agents read it as JSON, with every `holdout` clause redacted. The `.evo` file stays the only source of truth. MCP serving of the same document is deferred.

## Motivation

[Use case 2](../docs/use-cases.md#2-ai-coding-agents-that-actually-learn) needs agents that plan from structured intent, not from a second notebook that drifts away from the code. Today a training plan, a safety note, and the gene that implements them live in different files. An agent that trains or repairs a gene then guesses which examples are visible, which invariants are hard, and which ecological gate must not move.

RFC 0001 already gives the literacy primitives: `#` comments, and a string literal as the first statement of a `def`, `gene`, or `module` body, or of a later declaration block. This RFC says how those pieces become one document, and which parts an agent must not see.

## Guide-level explanation

Write the plan in the program:

```evo
# Screen drought-tolerant sorghum under a dry 2050 scenario.
# Training goal: raise rank correlation on visible trials without weakening the biosafety gate.

@capabilities(none)
gene def score_resilience(motifs: int, dosage: float) -> float:
    """Score climate resilience from drought motifs and alternate-allele dosage."""
    w_motif = ~0.35 in 0.10..=0.70
    return w_motif * float(motifs) + (1.0 - w_motif) * dosage

# Visible trials only. Holdout stays hidden from operators and agents.
fitness score_resilience:
    examples  "data/trials/examples.jsonl"
    holdout   "data/trials/holdout.jsonl"
    score     = rank_correlation
    invariant result >= 0.0
```

A human export keeps the holdout path. An agent export records that a holdout exists and a SHA-256 of the clause, and never the path:

```bash
evo doc --format md --audience human screen.evo
evo doc --format json --audience agent screen.evo
```

Until a full `evo` CLI exists, the prototype is `cargo run -p evo-doc --example doc`.

## Reference-level explanation

### Source of truth

The document is derived. Editing the Markdown or JSON does not change the program. The exporter reads one `.evo` file. It does not open paths named by `examples`, `holdout`, or any other clause.

### Literacy rules

1. **File preamble.** Comment-only lines at the start of the file, before the first statement. Blank lines inside that run are allowed. The preamble ends at the first statement. The document title is the first preamble line with a leading `#` and one following space removed; if there is no preamble, the title is empty.
2. **Attached comments.** Comment-only lines immediately above a declaration, or above its first decorator, with no blank line between the last comment and that declaration. A blank line breaks attachment. Preamble comments are not also attached to the first declaration.
3. **Docstring.** The first statement of a `def`, `gene def`, `module`, or `pipeline` body, when that statement is a single string literal. Fitness and schema bodies are clauses, so they have no docstring; their intent comes from attached comments.
4. **Fitness comments.** Attached comments above the `fitness` block, plus comment-only lines inside the block.
5. **Trailing comments** on a statement line are not attached to the next declaration.

Declarations extracted: `schema`, `def`, `gene def`, `module`, and `pipeline`. Each record carries the name, a signature (the declaration head, without the body), decorator source texts, the docstring if any, attached comments, and for schemas the field and invariant texts.

Each `fitness` block becomes a training plan named for its gene. Clauses keep their kind: `examples`, `holdout`, `benchmark`, `simulate`, `replay`, `score`, or `invariant`.

### Document model (`spec/document.schema.json`)

`evo.document/v0` is a JSON object with:

- `schema`: `evo.document/v0`
- `audience`: `human` or `agent`
- `source_hash`: lowercase hex SHA-256 of the `.evo` bytes
- `title`, `preamble`
- `declarations`, `training_plans`
- `safety`: conserved declaration names, capability decorator texts, and invariant texts with their owner
- `syntax_errors`: `line`, `col`, `message` for each parse error
- `redaction`: `policy` (`human` or `agent`) and `fields_redacted`

A parse error does not suppress the document. The exporter returns the partial view plus `syntax_errors`. An unreadable file produces no document.

### Audience redaction

- `human`: `holdout` clauses include the clause text as written.
- `agent`: each `holdout` clause is `{ "kind": "holdout", "redacted": true, "fingerprint": "<sha256>" }`. The fingerprint is the SHA-256 of the clause source text. The path and contents are omitted. Any holdout path string that appeared in that clause is also replaced with `[holdout redacted]` if it occurs in the preamble, a docstring, or a comment of the agent document.

RFC 0003: holdout is never shown to operators or agents.

### Prototype command

```text
doc [--format md|json] [--audience human|agent] <file.evo>
```

Defaults: Markdown uses `human`; JSON uses `agent`. Exit status is 1 when the file cannot be read. Parse errors are printed and included in the document; they do not by themselves change the exit status, so a partial plan can still be inspected.

## Safety and failure modes

| Failure mode | Consequence if unchecked | Guardrail |
|---|---|---|
| Agent document includes a holdout path | The agent trains on the hidden set and games fitness | Agent audience redacts holdout clauses and holdout path strings (RFC 0003) |
| Exporter opens dataset files named in fitness clauses | Secrets or holdout rows leak into the document | The exporter reads only the `.evo` file |
| Document is treated as editable source | Plan and program diverge | The document is derived; `source_hash` ties it to the `.evo` bytes |
| Mutation widens what the exporter can read | A variant reads arbitrary files | Exporter is a separate read-only tool; gene capabilities default to none (RFC 0004) |
| Broken source yields no plan | An agent sees nothing after a syntax error | Partial document plus `syntax_errors`; unreadable files fail closed |
| Holdout mentioned only in a comment | Path still leaks to an agent | Agent redaction also rewrites holdout path strings found in comments and prose fields |

## Drawbacks

- Fitness blocks cannot carry a docstring without a grammar change, so training intent depends on comments.
- Comment attachment is positional. A blank line silently drops a comment from a declaration.
- Redacting holdout paths from comments can hide a sentence an author meant a human reviewer to see; human audience keeps the original text.

## Alternatives

- **Separate planning notebooks:** familiar, but they drift from the program.
- **New `doc` or `plan` syntax:** clearer markup, but RFC 0001 already defines comments and docstrings.
- **Serve the document only over MCP:** useful later; this RFC defines the document first so MCP has a stable payload.

## Prior art

Python docstrings and `pydoc`, Rust `///` and `rustdoc`, literate programming (Knuth), Jupyter notebooks. Evolve keeps one source file and extracts the document, rather than weaving code out of prose.

## Unresolved questions

1. Should `fitness` gain an optional leading docstring, matching other declaration blocks?
2. Should schema fields accept a trailing or attached comment as field documentation in v0, or wait for a later revision?
3. When MCP lands, is `docs.export` one tool, or do agents receive the document as an MCP resource?

## Test plan

- Docstring and attached-comment extraction for `def`, `gene def`, and `pipeline`.
- Fitness clauses pair with the named gene; a `holdout` path is present for `human` and absent for `agent`.
- Agent JSON validates against `spec/document.schema.json` and does not contain holdout paths from the source.
- A file with syntax errors still yields a document whose `syntax_errors` match the parser.
- `examples/plant_climate_pipeline.evo` parses cleanly and exports both audiences.
- Every `evo` sample in this RFC parses under `evo-syntax`.
