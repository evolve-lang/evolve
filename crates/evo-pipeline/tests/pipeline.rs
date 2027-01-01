//! RFC 0008 integration tests: genetic data pipeline, RFC 0002 Lesson JSON Schema
//! validation, RFC 0006 live swapping & probation auto-revert, `@conserved` biosafety
//! gates, uncertainty propagation, and `.evo` example parse verification.

use std::{
    fs,
    path::{Path, PathBuf},
};

use evo_pipeline::{
    bio::{
        climate::{ClimateScenario, Uncertain},
        plant::{FieldTelemetry, PlantAdaptationPipeline, SpeciesAccession},
        sequence::{AlphabetMode, DnaSequence, parse_fasta_record},
    },
    lesson::PipelineLesson,
};
use evo_runtime::live::EventKind;
use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn validate_lessons_against_schema(lessons: &[PipelineLesson]) {
    let schema_path = repo_root().join("spec/lesson.schema.json");
    let schema_json: Value =
        serde_json::from_str(&fs::read_to_string(&schema_path).expect("read lesson.schema.json"))
            .expect("parse lesson.schema.json");
    let validator = jsonschema::validator_for(&schema_json).expect("compile lesson schema");

    for lesson in lessons {
        let value = serde_json::to_value(lesson).expect("serialize lesson");
        if let Err(err) = validator.validate(&value) {
            panic!("Lesson failed spec/lesson.schema.json validation: {err}\nlesson={value:#}");
        }
        assert_eq!(lesson.redaction.policy, "default");
        for input in &lesson.inputs {
            assert_eq!(input.fingerprint.len(), 64, "SHA-256 hex fingerprint");
        }
    }
}

fn healthy_accession(id: &str, genotypes: Vec<&str>) -> SpeciesAccession {
    SpeciesAccession {
        species_id: id.into(),
        taxon: "Sorghum propinquum".into(),
        common_name: "Wild arid sorghum".into(),
        origin_biome: "Dryland".into(),
        fasta_locus: format!(">{id} DREB2A\nATGCCGACTTGACGTGCAAGAAACTTCCGACCGTATAACTG"),
        vcf_genotypes: genotypes.into_iter().map(String::from).collect(),
        read_depth: 40,
        phred_qual: 55.0,
        invasive_risk: 0.10,
        has_toxin_or_allergen_marker: false,
        telemetry: FieldTelemetry {
            water_use_efficiency: Uncertain::new(6.6, 0.35),
            root_depth_cm: Uncertain::new(140.0, 10.0),
            thermal_tolerance_c: Uncertain::new(45.0, 0.7),
        },
    }
}

#[test]
fn sequence_parsing_motifs_and_iupac_validation() {
    let strict = DnaSequence::parse("atgCCGACacgtgGAAnnTTCtaactg", AlphabetMode::Strict)
        .expect("strict DNA parses");
    assert_eq!(strict.len(), 27);
    let motifs = strict.scan_stress_motifs();
    assert!(motifs.dre_crt >= 1);
    assert!(motifs.abre >= 1);
    assert!(motifs.hse >= 1);
    assert!(motifs.myb >= 1);
    assert!(strict.transcribe_to_rna().as_str().contains('U'));

    // Degenerate IUPAC base `R` fails in Strict mode, succeeds in Iupac mode.
    assert!(DnaSequence::parse("ATGRCCGAC", AlphabetMode::Strict).is_err());
    let iupac = DnaSequence::parse("ATGRCCGAC", AlphabetMode::Iupac).expect("IUPAC parses");
    assert_eq!(iupac.reverse_complement().as_str(), "GTCGGYCAT");

    // Corrupt base `Z` fails in both modes.
    assert!(DnaSequence::parse("ATGZCCGAC", AlphabetMode::Iupac).is_err());

    let fasta = parse_fasta_record(">SP-99 drought_locus\nCCGAC\nACGTG\n", AlphabetMode::Strict)
        .expect("FASTA parses");
    assert_eq!(fasta.id, "SP-99");
    assert_eq!(fasta.sequence.as_str(), "CCGACACGTG");
}

#[test]
fn uncertain_linear_propagation_and_probability() {
    let a = Uncertain::new(10.0, 0.3);
    let b = Uncertain::new(20.0, 0.4);
    let sum = a + b;
    assert!((sum.nominal - 30.0).abs() < 1e-12);
    assert!((sum.std_dev - 0.5).abs() < 1e-12);

    let p_high = Uncertain::new(2.0, 0.25).prob_exceeds(1.0);
    assert!(p_high > 0.99, "expected >0.99, got {p_high}");

    let p_half = Uncertain::new(1.0, 0.25).prob_exceeds(1.0);
    assert!((p_half - 0.5).abs() < 1e-6);
}

#[test]
fn conserved_biosafety_gate_fails_closed_and_emits_valid_lessons() {
    let scenario = ClimateScenario::ssp5_85_arid();
    let pipeline =
        PlantAdaptationPipeline::new("biosafety-test", AlphabetMode::Iupac).expect("pipeline");

    let good = healthy_accession("SP-OK", vec!["1/1", "0/1"]);

    let mut invasive = healthy_accession("SP-INVASIVE", vec!["1/1"]);
    invasive.invasive_risk = 0.72;

    let mut toxic = healthy_accession("SP-TOXIN", vec!["1/1"]);
    toxic.has_toxin_or_allergen_marker = true;

    let mut low_depth = healthy_accession("SP-LOW-DP", vec!["1/1"]);
    low_depth.read_depth = 6;

    let mut noisy = healthy_accession("SP-NOISY", vec!["1/1"]);
    noisy.telemetry.water_use_efficiency = Uncertain::new(5.0, 4.5);
    noisy.telemetry.root_depth_cm = Uncertain::new(100.0, 95.0);
    noisy.telemetry.thermal_tolerance_c = Uncertain::new(42.0, 35.0);

    let outcome = pipeline.run(vec![good, invasive, toxic, low_depth, noisy], &scenario);

    assert_eq!(outcome.candidates.len(), 1);
    assert_eq!(outcome.candidates[0].species_id, "SP-OK");
    assert_eq!(outcome.quarantine.len(), 4);
    assert_eq!(outcome.lessons.len(), 4);

    let kinds: Vec<&str> = outcome
        .quarantine
        .records()
        .iter()
        .map(|r| r.error_kind.as_str())
        .collect();
    assert!(kinds.contains(&"bio.InvasiveRiskExceeded"));
    assert!(kinds.contains(&"bio.BiosafetyMarkerDetected"));
    assert!(kinds.contains(&"bio.InsufficientSequencingQuality"));
    assert!(kinds.contains(&"bio.ExcessiveUncertainty"));

    validate_lessons_against_schema(&outcome.lessons);
    let report_json = outcome.report.to_json_pretty().expect("report json");
    assert!(report_json.contains("conserved_biosafety_gate"));
}

#[test]
fn format_drift_quarantines_then_heals_via_signed_rfc0006_live_swap_and_replay() {
    let scenario = ClimateScenario::ssp5_85_arid();
    let pipeline =
        PlantAdaptationPipeline::new("drift-heal-test", AlphabetMode::Iupac).expect("pipeline");

    let baseline = healthy_accession("SP-BASE", vec!["0/1", "1/1"]);
    let drifted = healthy_accession("SP-DRIFT", vec!["0|2", "1|1", ".|."]);
    let corrupt_fasta = SpeciesAccession {
        fasta_locus: ">SP-BAD\nATGZZZZZ".into(),
        ..healthy_accession("SP-BAD", vec!["1/1"])
    };

    let mut batch = pipeline.run(vec![baseline, drifted, corrupt_fasta], &scenario);

    // Healthy accession lands; drifted VCF and corrupt FASTA are quarantined.
    assert_eq!(batch.candidates.len(), 1);
    assert_eq!(batch.candidates[0].species_id, "SP-BASE");
    assert_eq!(batch.quarantine.len(), 2);
    validate_lessons_against_schema(&batch.lessons);

    // Unsigned promotion must be refused in Origin::Staging (RFC 0006 check 5).
    let unsigned = pipeline.vcf_runtime().publish_unsigned_v1("human:botanist");
    assert!(unsigned.applied.is_empty());
    assert_eq!(unsigned.refused.len(), 1);
    assert_eq!(pipeline.vcf_runtime().epoch(), 0);

    // Human-approved Ed25519-signed promotion swaps live without restart.
    let promoted = pipeline.vcf_runtime().promote_healed_v1("human:botanist");
    assert_eq!(promoted.applied.len(), 1, "{promoted:?}");
    assert!(promoted.refused.is_empty());
    assert_eq!(pipeline.vcf_runtime().epoch(), 1);
    assert!(pipeline.vcf_runtime().active_variant().contains("@gen-1#"));

    // Replay quarantined records: SP-DRIFT heals cleanly; SP-BAD stays quarantined.
    let replayed = pipeline.replay_quarantined(&mut batch.quarantine, &scenario);
    assert_eq!(replayed.candidates.len(), 1);
    assert_eq!(replayed.candidates[0].species_id, "SP-DRIFT");
    assert_eq!(replayed.quarantine.len(), 1);
    assert_eq!(replayed.quarantine.records()[0].record_id, "SP-BAD");
    validate_lessons_against_schema(&replayed.lessons);
}

#[test]
fn probation_invariant_violation_triggers_automatic_rfc0006_revert() {
    let scenario = ClimateScenario::ssp5_85_arid();
    let pipeline =
        PlantAdaptationPipeline::new("probation-revert", AlphabetMode::Iupac).expect("pipeline");

    // Promote faulty gen-2 that returns negative dosage (-1.0).
    let poll = pipeline.vcf_runtime().promote_faulty_v2("human:botanist");
    assert_eq!(poll.applied.len(), 1, "{poll:?}");
    assert!(pipeline.vcf_runtime().active_variant().contains("@gen-2#"));

    // Running a batch invokes gen-2 under probation -> dosage_in_bounds invariant fails ->
    // runtime reverts automatically to gen-0 and marks gen-2 extinct!
    let outcome = pipeline.run(vec![healthy_accession("SP-1", vec!["0/1"])], &scenario);
    assert_eq!(outcome.candidates.len(), 0);
    assert_eq!(outcome.quarantine.len(), 1);
    assert_eq!(
        outcome.quarantine.records()[0].error_kind,
        "bio.InvariantViolated"
    );
    validate_lessons_against_schema(&outcome.lessons);

    assert!(
        pipeline.vcf_runtime().active_variant().contains("@gen-0#"),
        "expected automatic revert to gen-0, active={}",
        pipeline.vcf_runtime().active_variant()
    );
    assert!(
        !pipeline.vcf_runtime().extinct_variants().is_empty(),
        "faulty variant should be marked extinct"
    );
    assert!(
        !pipeline
            .vcf_runtime()
            .runtime_events(EventKind::Reverted)
            .is_empty(),
        "expected Reverted lineage event"
    );
}

#[test]
fn plant_climate_evo_example_parses_cleanly_and_round_trips() {
    let path = repo_root().join("examples/plant_climate_pipeline.evo");
    let src = fs::read_to_string(&path).expect("read examples/plant_climate_pipeline.evo");
    let parsed = evo_syntax::parse(&src);
    assert!(
        parsed.errors().is_empty(),
        "examples/plant_climate_pipeline.evo has syntax errors:\n{}",
        parsed.render_errors(&src)
    );
    assert_eq!(parsed.syntax().to_string(), src, "lossless CST round-trip");
}
