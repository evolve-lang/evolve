---
rfc: 0008
title: "Self-healing data pipelines and std.bio conventions"
status: draft
authors: [maison-protocol]
created: 2027-01-01
phase: Branch
requires: [0001, 0002, 0003, 0004, 0005, 0006]
spec: [spec/grammar.ebnf]
---

# RFC 0008: Self-healing data pipelines and `std.bio` conventions

## Summary

Specifies Evolve's first-class `pipeline` declaration block for typed, provenance-tracked, self-healing data pipelines, and defines the `std.bio` library conventions for genetic and bioinformatics pipelines (such as screening candidate plant species for climate-change adaptation). Keeps `pipeline` as a general-purpose soft keyword and expresses genetic domain data through `schema`s, string macros (`dna"..."`, `rna"..."`), RFC 0005 units and uncertainty, and `@conserved` biosafety gates rather than adding domain-specific core keywords.

## Motivation

Data pipelines sit at the center of both Evolve's beachhead use case ([use case 1](../docs/use-cases.md#1-self-healing-data-pipelines)) and scientific discovery ([use case 4](../docs/use-cases.md#4-scientific-computing-with-honest-uncertainty)). Genetic and ecological pipelines make every failure mode sharper:

1. **Format and schema drift are routine.** Sequencing centers upgrade callers and switch VCF genotypes from unphased diploid (`0/1`) to phased multi-allelic (`0|2`) or change missing markers (`./.` to `.|.`) mid-season. A single drifted sample should not abort an entire screening run.
2. **Uncertainty and provenance are scientific requirements.** Ranking a new drought-tolerant plant species under a `+3.2 ± 0.5 degC` warming scenario is meaningless unless measurement error propagates honestly and every candidate carries a verifiable digest of its input datasets and active gene variants.
3. **Hard ecological and biosafety limits must never evolve.** Adaptive scoring models may tune how drought motifs and allele dosages are weighted, yet invasive-species caps, allergen/toxin checks, and sequencing coverage minimums must stay conserved and fail closed.

`pipeline` has been reserved as a soft keyword since RFC 0001, and `docs/use-cases.md#1` has waited on a formal grammar and runtime specification.

## Guide-level explanation

A `pipeline` block names a reproducible, staged data workflow. It accepts optional typed parameters and an optional return type, and composes ordinary functions, evolvable `gene` stages, `attempt / learn` quarantine handlers, and `@conserved` gates:

```evo
from std.bio import (DnaSequence, VariantCall, fasta_records, parse_vcf, count_motif)

schema Accession:
    species_id: str
    taxon: str
    locus_seq: DnaSequence
    read_depth: int
    phred_qual: float
    invasive_risk: float
    has_toxin_marker: bool
    invariant read_depth >= 0
    invariant 0.0 <= invasive_risk <= 1.0

schema ClimateScenario:
    name: str
    delta_temp: float
    annual_rain_mm: float
    vpd_kpa: float

schema AdaptationCandidate:
    species_id: str
    taxon: str
    resilience_score: float
    drought_motifs: int
    invariant resilience_score >= 0.0

@conserved
def biosafety_gate(acc: Accession, score: float, rel_uncertainty: float) -> bool:
    if acc.invasive_risk > 0.30 or acc.has_toxin_marker:
        return false
    if acc.read_depth < 15 or acc.phred_qual < 30.0:
        return false
    return rel_uncertainty <= 0.35

@capabilities(none)
@heal(strategies=[mutate.structural, ask_agent], budget=20, approve="human")
gene def parse_genotype_dosage(gt: str) -> float | none:
    raw = gt.strip()
    if raw == "./.":
        return none
    parts = raw.split("/")
    return float(int(parts[0]) + int(parts[1]))

@capabilities(none)
gene def score_resilience(drought_motifs: int, dosage: float, scenario: ClimateScenario) -> float:
    w_motif = ~0.35 in 0.10..=0.70
    w_dosage = ~0.65 in 0.20..=0.90
    heat_factor = 1.0 + 0.08 * scenario.delta_temp
    return (w_motif * float(drought_motifs) + w_dosage * dosage) * heat_factor

fitness score_resilience:
    examples  "data/trials/plant_adaptation_examples.parquet"
    holdout   "data/trials/plant_adaptation_holdout.parquet"
    score     = rank_correlation - 0.05 * mean_uncertainty
    invariant result >= 0.0

@capabilities(fs.read("data/"), fs.write("out/"))
pipeline screen_climate_species(reads_uri: str, scenario: ClimateScenario) -> DataFrame[AdaptationCandidate]:
    drought_box = dna"CCGAC"
    attempt:
        records = read"data/accessions.parquet"
        scored = records
          |> with(motifs = count_motif.(_.locus_seq, drought_box))
          |> with(dosage = parse_genotype_dosage.(_.genotype))
          |> with(score = score_resilience.(_.motifs, _.dosage, scenario))
          |> filter(biosafety_gate(_.acc, _.score, _.rel_uncertainty))
    learn err:
        remember err
        quarantine(err.bad_rows)
        scored = err.partial_result
    scored |> write"out/candidates.parquet"
    return scored
```

Key properties shown above:

- **Partial progress via quarantine.** If one sequencing batch drifts, `attempt / learn` records a structured RFC 0002 Lesson, isolates only the offending records into the quarantine store, and lets valid accessions continue.
- **Live-swappable gene stages.** `parse_genotype_dosage` and `score_resilience` execute through RFC 0006 dispatch points; once a human approves a healed variant, quarantined records can be replayed against the new incumbent without restarting the pipeline.
- **Conserved ecological guardrails.** `biosafety_gate` is `@conserved`: no mutation operator can weaken invasive-risk, toxin, or sequencing-quality thresholds.

## Reference-level explanation

### Syntax (`spec/grammar.ebnf`)

`pipeline` is promoted from a reserved soft keyword to a declaration soft keyword, alongside `module`, `schema`, and `fitness`:

```text
compound_stmt:
    | decorator* (func_def | gene_def | module_def | schema_def | pipeline_def)
    | fitness_def
    | ...

pipeline_def:    "pipeline" NAME ['(' [params] ')'] ['->' type] ':' block
```

Disambiguation follows RFC 0001's statement-start soft-keyword rule: `pipeline` starts a `pipeline_def` only at the start of a statement (after optional decorators) when immediately followed by a `NAME`. Everywhere else (`pipeline = build()`, `run(pipeline)`, `cfg.pipeline`), `pipeline` remains an ordinary identifier.

### Execution, quarantine, and partial results

A pipeline executes as a sequence of named stages over a batch or stream of typed records:

1. **Per-record isolation:** When a stage raises a typed error on record \(i\), the stage catches it at the record boundary, records a `QuarantinedRecord` containing the record identifier, stage name, error kind, message, and SHA-256 fingerprint of the canonical input encoding, and emits an RFC 0002 Lesson (`evo.lesson/v0`) with `redaction.policy = "default"`.
2. **Never fail on Lesson sink errors:** Consistent with RFC 0002, failure to write a Lesson or lineage event must never abort pipeline execution.
3. **Replay after healing:** Quarantined records retain a local replay handle (or raw payload when local storage permits) so that after a gene stage is promoted and live-swapped (RFC 0006), the operator may replay only quarantined records without re-running clean records.

### Provenance and data lineage

Every pipeline run produces an immutable `PipelineRunReport` recording:

- `pipeline`: fully qualified pipeline name and run identifier (ULID).
- `started_at` / `finished_at`: RFC 3339 UTC timestamps.
- `input_digest` / `output_digest`: SHA-256 digests over canonical serialized batch inputs and outputs.
- `stages`: ordered list of `StageProvenance` entries containing `stage`, optional `gene`, active `variant` ID and RFC 0006 `epoch`, `records_in`, `records_out`, `records_quarantined`, and stage input/output digests.
- `quarantined`: summary of quarantined record IDs, stages, and Lesson IDs.
- `conserved_checks`: pass/fail counts for every `@conserved` gate.

### `std.bio` conventions (library, not core syntax)

Genetic pipelines reuse Evolve's existing syntax primitives rather than introducing biology-only keywords:

- **Sequence string macros:** `dna"..."` and `rna"..."` follow RFC 0001 user string macros. Strict mode validates `A, C, G, T, N` (or `U` for RNA); extended IUPAC mode accepts degenerate ambiguity codes (`R, Y, S, W, K, M, B, D, H, V`). Invalid symbols raise `InvalidSequenceError` and trigger quarantine + Lesson capture.
- **Standard record schemas:** `FastaRecord`, `VariantCall`, `Genotype`, `ClimateScenario`, and `AdaptationCandidate` live in `std.bio` (prototyped in Rust in `crates/evo-pipeline/src/bio/`).
- **Units and uncertainty (RFC 0005):** Climate variables (`delta_temp` in `degC` or `K`, `annual_rain` in `mm`, `vpd` in `kPa`) and trait resilience scores carry `±` uncertainty with first-order propagation, so ranking candidates explicitly accounts for confidence intervals.

### Integration with RFC 0006 live swapping

Evolvable stages inside a pipeline call genes through `evo_runtime::live::Runtime`. Each pipeline batch pins one snapshot epoch for consistent execution across stages; between batches (or during replay), `Runtime::poll_source` may publish a signed promotion batch after passing all eleven RFC 0006 swap checks. If a newly promoted gene violates an invariant during probation, the runtime automatically reverts to the previous incumbent and marks the faulty variant extinct.

## Safety and failure modes

| Failure mode | Consequence if unchecked | RFC 0004 / RFC 0006 guardrail |
|---|---|---|
| Sequencing/VCF format drift | Pipeline crashes and drops an entire field season's batch | Per-record quarantine + RFC 0002 Lesson; healthy rows proceed |
| Corrupted FASTA / invalid nucleotide bases | Silent garbage motifs or out-of-bounds scoring | Strict alphabet validation rejects invalid bases and quarantines the record |
| Evolved scoring weights weaken ecological safety | Recommends invasive or toxic plant species for field trials | Biosafety & invasive-risk gates are `@conserved`; conserved hashes verified before promotion; gate failures fail closed |
| Variant overfits one climate station | High score on training sites, poor real-world survival | Holdout split, bootstrap CI margin, and regression Lessons (RFC 0003) |
| Sensitive sample metadata or location coordinates leak into Lessons | Exposes endangered wild-species GPS coordinates or proprietary germplasm | Default redaction (`redaction.policy = "default"`): Lessons store SHA-256 input fingerprints, never raw payloads unless opted in |
| Variant tries to exfiltrate genomic data over network | Unauthorized I/O from a parsing/scoring gene | Default capability is `@capabilities(none)`; capabilities live on the outer pipeline, never widened by mutations |
| Unapproved automatic promotion in production | Unreviewed heuristic drives experimental breeding trials | Default promotion gate is `approve="human"` enforced from `evo.toml` |

## Drawbacks

- Adding `pipeline` as a soft keyword increases the parser's declaration surface by one rule, though the keyword was already reserved in RFC 0001.
- Per-record quarantine adds bookkeeping overhead compared to fail-fast batch transforms; high-throughput numeric loops should validate schema boundaries once per chunk.
- Provenance hashing over large raw FASTA/VCF files can become I/O-bound unless streamed incrementally.

## Alternatives

- **Plain `def` functions with a pipeline library:** Simpler grammar, but loses first-class static visibility of pipeline boundaries, capability scoping, and provenance reporting, and leaves `docs/use-cases.md#1` unparseable.
- **Dedicated bioinformatics keywords (`genome`, `sequence`, `trait`):** Cleaner for one domain, but violates Evolve's Zen by bloating core syntax for a single vertical when `schema`, `dna"..."` macros, and `std.bio` already express it cleanly.

## Prior art

Nextflow and Snakemake (scientific and bioinformatics workflow pipelines with provenance), Dagster and Prefect (typed data pipelines with asset lineage), Biopython and BioJulia (typed biological sequences and bioinformatics data structures), Apache Arrow / Polars (lazy columnar execution).

## Unresolved questions

1. **Chunked vs. row-level quarantine:** Should `pipeline` expose a configurable `quarantine_limit` (e.g., fail closed if > 20% of a batch is quarantined, signaling a systemic outage rather than isolated bad rows)?
2. **Distributed execution:** How should `StageProvenance` digests merge when a pipeline stage runs partitioned across workers?
3. **Custom scientific units:** RFC 0005 leaves custom unit declarations (`degC`, `ppm`, `bp`, `cM`) open; `std.bio` will adopt whichever unit-declaration mechanism RFC 0005 settles.

## Test plan

- **Syntax & conformance:**
  - `tests/syntax/ok/pipeline.evo` parses cleanly and round-trips byte-for-byte.
  - `tests/syntax/err/pipeline_errors.evo` emits expected diagnostics and still round-trips.
  - `docs/use-cases.md#1` is removed from `tests/syntax/docs-allowlist.txt` and parses cleanly in CI.
  - Every `evo` block in this RFC and in `examples/plant_climate_pipeline.evo` parses cleanly.
- **Runtime & Lesson schema (`crates/evo-pipeline`):**
  - Every emitted Lesson validates against `spec/lesson.schema.json`.
  - Format-drift batch quarantines drifting records, promotes a signed RFC 0006 healed variant, live-swaps without restart, and recovers quarantined records on replay.
  - Probation invariant violation triggers automatic RFC 0006 revert.
  - `@conserved` biosafety gate fails closed on invasive risk, toxin markers, low sequencing depth/quality, and excessive uncertainty.
- **EvoBench:**
  - Case `0002-vcf-genotype-drift` fails on the baseline parser (exit 1) and heals cleanly (exit 0) when a candidate handles phased, multi-allelic, and missing genotypes while honoring invariants.
