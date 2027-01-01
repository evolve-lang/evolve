//! RFC 0009 extraction, holdout redaction, and schema validation.

use std::{
    fs,
    path::{Path, PathBuf},
};

use evo_doc::{Audience, extract, render_json};
use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

const SAMPLE: &str = "\
# Screen drought-tolerant sorghum.
# Training goal: raise rank correlation on visible trials.

@capabilities(none)
gene def score_resilience(motifs: int, dosage: float) -> float:
    \"\"\"Score climate resilience from drought motifs and alternate-allele dosage.\"\"\"
    return float(motifs) + dosage

# Visible trials only. Holdout stays hidden from operators and agents.
fitness score_resilience:
    examples  \"data/trials/examples.jsonl\"
    holdout   \"data/trials/holdout.jsonl\"
    score     = rank_correlation
    invariant result >= 0.0

@conserved
def biosafety_gate() -> bool:
    \"\"\"Reject invasive or toxic candidates.\"\"\"
    return true
";

#[test]
fn extracts_docstrings_comments_and_pairs_fitness_with_its_gene() {
    let doc = extract(SAMPLE, Audience::Human);
    assert!(doc.syntax_errors.is_empty(), "{:?}", doc.syntax_errors);
    assert_eq!(doc.title, "Screen drought-tolerant sorghum.");
    assert!(doc.preamble.contains("Training goal"));
    let gene = doc
        .declarations
        .iter()
        .find(|d| d.name == "score_resilience")
        .expect("gene");
    assert_eq!(gene.kind, "gene");
    assert_eq!(
        gene.docstring.as_deref(),
        Some("Score climate resilience from drought motifs and alternate-allele dosage.")
    );
    let gate = doc
        .declarations
        .iter()
        .find(|d| d.name == "biosafety_gate")
        .expect("gate");
    assert!(doc.safety.conserved.iter().any(|n| n == "biosafety_gate"));
    assert_eq!(
        gate.docstring.as_deref(),
        Some("Reject invasive or toxic candidates.")
    );
    assert_eq!(doc.training_plans.len(), 1);
    assert_eq!(doc.training_plans[0].gene, "score_resilience");
    assert!(
        doc.training_plans[0]
            .comments
            .iter()
            .any(|c| c.contains("Visible trials only"))
    );
    let holdout = doc.training_plans[0]
        .clauses
        .iter()
        .find(|c| c.kind == "holdout")
        .expect("holdout");
    assert_eq!(
        holdout.text.as_deref(),
        Some("\"data/trials/holdout.jsonl\"")
    );
}

#[test]
fn agent_document_redacts_holdout_paths() {
    let doc = extract(SAMPLE, Audience::Agent);
    let json = render_json(&doc).expect("json");
    assert!(
        !json.contains("data/trials/holdout.jsonl"),
        "agent JSON leaked holdout path:\n{json}"
    );
    assert!(json.contains("data/trials/examples.jsonl"));
    let holdout = &doc.training_plans[0]
        .clauses
        .iter()
        .find(|c| c.kind == "holdout")
        .expect("holdout");
    assert_eq!(holdout.redacted, Some(true));
    assert!(holdout.text.is_none());
    assert_eq!(holdout.fingerprint.as_ref().map(String::len), Some(64));
    validate_against_schema(&doc);
}

#[test]
fn syntax_errors_still_yield_a_partial_document() {
    let src = "gene def broken(\n";
    let doc = extract(src, Audience::Agent);
    assert!(!doc.syntax_errors.is_empty());
    assert_eq!(doc.schema, "evo.document/v0");
    validate_against_schema(&doc);
}

#[test]
fn plant_climate_example_exports_and_hides_holdout_from_agents() {
    let path = repo_root().join("examples/plant_climate_pipeline.evo");
    let src = fs::read_to_string(&path).expect("read plant example");
    let parse = evo_syntax::parse(&src);
    assert!(parse.errors().is_empty(), "{}", parse.render_errors(&src));

    let human = extract(&src, Audience::Human);
    assert!(human.syntax_errors.is_empty());
    assert!(
        human
            .training_plans
            .iter()
            .any(|p| p.gene == "score_resilience"
                && p.clauses.iter().any(|c| c.kind == "holdout"
                    && c.text
                        .as_deref()
                        .is_some_and(|t| t.contains("plant_adaptation_holdout"))))
    );

    let agent = extract(&src, Audience::Agent);
    let json = render_json(&agent).expect("json");
    assert!(
        !json.contains("plant_adaptation_holdout"),
        "agent JSON leaked holdout path"
    );
    validate_against_schema(&agent);
    validate_against_schema(&human);
}

fn validate_against_schema(doc: &evo_doc::Document) {
    let schema_path = repo_root().join("spec/document.schema.json");
    let schema_json: Value =
        serde_json::from_str(&fs::read_to_string(&schema_path).expect("read document.schema.json"))
            .expect("parse document.schema.json");
    let validator = jsonschema::validator_for(&schema_json).expect("compile document schema");
    let value = serde_json::to_value(doc).expect("serialize document");
    if let Err(err) = validator.validate(&value) {
        panic!("document failed spec/document.schema.json: {err}\n{value:#}");
    }
}
