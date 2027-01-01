//! End-to-end genetic data pipeline for researching new climate-resilient plant species.
//!
//! Pipeline stages (RFC 0008):
//! 1. `ingest_and_qc`: validates FASTA DNA loci and accession metadata; quarantines malformed inputs.
//! 2. `motif_and_genotype_extract`: scans abiotic stress promoter motifs (`DRE/CRT`, `ABRE`, `HSE`,
//!    `MYB`) and parses VCF allele dosages via the live-swappable [`VcfGeneRuntime`] (RFC 0006).
//! 3. `climate_resilience_score`: computes drought, heat, and composite resilience with first-order
//!    `±` uncertainty propagation under a [`ClimateScenario`] (RFC 0005).
//! 4. `conserved_biosafety_gate`: `@conserved` fail-closed ecological & sequencing-quality gate
//!    (RFC 0004).

use std::sync::Arc;

use evo_runtime::live::Origin;
use serde::Serialize;

use crate::{
    bio::{
        climate::{ClimateScenario, Uncertain},
        sequence::{AlphabetMode, DnaSequence, StressMotifProfile, parse_fasta_record},
        vcf::{PARSE_GENOTYPE_GENE, VcfGeneRuntime},
    },
    engine::{PipelineRunner, StageError, StageSpec},
    lesson::{MemoryLessonSink, PipelineLesson},
    lineage::PipelineRunReport,
    quarantine::Quarantine,
};

/// Field-trial physiological measurements with `±` measurement uncertainty.
#[derive(Debug, Clone, Serialize)]
pub struct FieldTelemetry {
    /// Intrinsic water-use efficiency (`umol CO2 / mmol H2O`).
    pub water_use_efficiency: Uncertain,
    /// Mean mature root depth (`cm`).
    pub root_depth_cm: Uncertain,
    /// Leaf photosystem-II thermal tolerance threshold (`degC`).
    pub thermal_tolerance_c: Uncertain,
}

/// Raw plant species accession entering the screening pipeline.
#[derive(Debug, Clone, Serialize)]
pub struct SpeciesAccession {
    pub species_id: String,
    pub taxon: String,
    pub common_name: String,
    pub origin_biome: String,
    /// FASTA-formatted promoter/coding locus sequence for stress-response genes.
    pub fasta_locus: String,
    /// Raw VCF genotype strings (`GT` field) across climate-adaptation marker loci.
    pub vcf_genotypes: Vec<String>,
    /// Mean sequencing read depth (`DP`).
    pub read_depth: u32,
    /// Mean Phred variant call quality (`QUAL`).
    pub phred_qual: f64,
    /// Ecological invasiveness risk score in `[0.0, 1.0]`.
    pub invasive_risk: f64,
    /// True if homology screen flagged known allergen or mammalian/livestock toxin markers.
    pub has_toxin_or_allergen_marker: bool,
    pub telemetry: FieldTelemetry,
}

/// Intermediate record after FASTA & accession QC.
#[derive(Debug, Clone, Serialize)]
struct QcAccession {
    accession: SpeciesAccession,
    sequence: DnaSequence,
}

/// Intermediate record after stress-motif & VCF allele extraction.
#[derive(Debug, Clone, Serialize)]
struct ExtractedFeatures {
    accession: SpeciesAccession,
    motifs: StressMotifProfile,
    mean_alt_dosage: f64,
    called_loci: usize,
    gc_content: f64,
}

/// Quantitative climate resilience score with honest `±` uncertainty.
#[derive(Debug, Clone, Serialize)]
pub struct AdaptationScore {
    pub composite: Uncertain,
    pub drought_index: Uncertain,
    pub heat_index: Uncertain,
    pub drought_motifs: usize,
    pub heat_motifs: usize,
    pub mean_alt_dosage: f64,
    pub gc_content: f64,
}

/// Candidate plant species that passed scoring and all `@conserved` biosafety gates.
#[derive(Debug, Clone, Serialize)]
pub struct AdaptationCandidate {
    pub species_id: String,
    pub taxon: String,
    pub common_name: String,
    pub origin_biome: String,
    pub score: AdaptationScore,
    /// `P(composite > 1.0)` under the scenario's propagated uncertainty.
    pub prob_viable_under_scenario: f64,
}

/// Scored record carrying its original accession so the `@conserved` gate can inspect
/// biosafety fields and quarantine the original payload on rejection.
#[derive(Debug, Clone, Serialize)]
struct ScoredRecord {
    accession: SpeciesAccession,
    candidate: AdaptationCandidate,
}

/// `@conserved` ecological, biosafety, and sequencing-quality invariants (RFC 0004).
///
/// These thresholds are compiled into the conserved skeleton and never mutated by
/// evolution operators; any failure rejects the candidate (fail closed).
#[derive(Debug, Clone, Copy)]
pub struct ConservedBiosafetyGate {
    pub max_invasive_risk: f64,
    pub min_read_depth: u32,
    pub min_phred_qual: f64,
    pub max_relative_uncertainty: f64,
}

impl Default for ConservedBiosafetyGate {
    fn default() -> Self {
        Self {
            max_invasive_risk: 0.30,
            min_read_depth: 15,
            min_phred_qual: 30.0,
            max_relative_uncertainty: 0.35,
        }
    }
}

impl ConservedBiosafetyGate {
    fn verify(&self, rec: &ScoredRecord) -> Result<(), StageError> {
        let acc = &rec.accession;
        if acc.invasive_risk > self.max_invasive_risk {
            return Err(StageError::new(
                "bio.InvasiveRiskExceeded",
                format!(
                    "invasive_risk {:.2} exceeds @conserved limit {:.2}",
                    acc.invasive_risk, self.max_invasive_risk
                ),
            ));
        }
        if acc.has_toxin_or_allergen_marker {
            return Err(StageError::new(
                "bio.BiosafetyMarkerDetected",
                "flagged allergen or toxin homology marker (fail-closed @conserved gate)",
            ));
        }
        if acc.read_depth < self.min_read_depth || acc.phred_qual < self.min_phred_qual {
            return Err(StageError::new(
                "bio.InsufficientSequencingQuality",
                format!(
                    "depth {} / qual {:.1} below @conserved minimum ({} / {:.1})",
                    acc.read_depth, acc.phred_qual, self.min_read_depth, self.min_phred_qual
                ),
            ));
        }
        let rel_u = rec.candidate.score.composite.relative_uncertainty();
        if !rel_u.is_finite() || rel_u > self.max_relative_uncertainty {
            return Err(StageError::new(
                "bio.ExcessiveUncertainty",
                format!(
                    "relative uncertainty {:.2} exceeds @conserved limit {:.2}",
                    rel_u, self.max_relative_uncertainty
                ),
            ));
        }
        Ok(())
    }
}

/// Result of one execution of [`PlantAdaptationPipeline`].
#[derive(Debug)]
pub struct PlantPipelineOutcome {
    pub candidates: Vec<AdaptationCandidate>,
    pub quarantine: Quarantine<SpeciesAccession>,
    pub report: PipelineRunReport,
    pub lessons: Vec<PipelineLesson>,
}

/// Self-healing genetic data pipeline for screening climate-resilient plant species.
pub struct PlantAdaptationPipeline {
    project: String,
    origin: Origin,
    alphabet: AlphabetMode,
    gate: ConservedBiosafetyGate,
    vcf_runtime: VcfGeneRuntime,
}

impl PlantAdaptationPipeline {
    pub fn new(project: impl Into<String>, alphabet: AlphabetMode) -> Result<Self, String> {
        let project = project.into();
        let vcf_runtime = VcfGeneRuntime::new(&project)?;
        Ok(Self {
            project,
            origin: Origin::Staging,
            alphabet,
            gate: ConservedBiosafetyGate::default(),
            vcf_runtime,
        })
    }

    pub fn vcf_runtime(&self) -> &VcfGeneRuntime {
        &self.vcf_runtime
    }

    pub fn with_biosafety_gate(mut self, gate: ConservedBiosafetyGate) -> Self {
        self.gate = gate;
        self
    }

    /// Executes all 4 stages over a batch of plant accessions under `scenario`.
    pub fn run(
        &self,
        accessions: Vec<SpeciesAccession>,
        scenario: &ClimateScenario,
    ) -> PlantPipelineOutcome {
        let lesson_sink = Arc::new(MemoryLessonSink::new());
        let mut quarantine = Quarantine::<SpeciesAccession>::new();
        let mut runner = PipelineRunner::start(
            "bio.plant.screen_climate_species",
            &self.project,
            self.origin,
            &accessions,
            lesson_sink.clone(),
        );

        // Stage 1: Ingest FASTA sequences and validate accession invariants.
        let alphabet = self.alphabet;
        let qc_passed: Vec<QcAccession> = runner.run_stage(
            StageSpec::plain("ingest_and_qc", "std.bio.plant", "SpeciesAccession"),
            accessions,
            &mut quarantine,
            |acc| acc.species_id.clone(),
            |acc| acc.clone(),
            |acc| {
                if !(0.0..=1.0).contains(&acc.invasive_risk) {
                    return Err(StageError::new(
                        "bio.InvalidAccession",
                        format!("invasive_risk {} out of [0, 1]", acc.invasive_risk),
                    ));
                }
                if acc.vcf_genotypes.is_empty() {
                    return Err(StageError::new(
                        "bio.InvalidAccession",
                        "accession has no VCF marker genotypes",
                    ));
                }
                let fasta = parse_fasta_record(&acc.fasta_locus, alphabet)?;
                Ok(QcAccession {
                    accession: acc,
                    sequence: fasta.sequence,
                })
            },
        );

        // Stage 2: Extract regulatory stress motifs and parse VCF allele dosages via RFC 0006 gene.
        let active_variant = self.vcf_runtime.active_variant();
        let active_epoch = self.vcf_runtime.epoch();
        let extracted: Vec<ExtractedFeatures> =
            runner.run_stage(
                StageSpec::plain("motif_and_genotype_extract", "std.bio.vcf", "QcAccession")
                    .with_gene(PARSE_GENOTYPE_GENE, active_variant, active_epoch),
                qc_passed,
                &mut quarantine,
                |qc| qc.accession.species_id.clone(),
                |qc| qc.accession.clone(),
                |qc| {
                    let motifs = qc.sequence.scan_stress_motifs();
                    let gc_content = qc.sequence.gc_content();
                    let mut dosage_sum = 0.0;
                    let mut called_loci = 0usize;
                    for raw_gt in &qc.accession.vcf_genotypes {
                        if let Some(d) = self.vcf_runtime.parse_genotype_dosage(raw_gt)? {
                            dosage_sum += d;
                            called_loci += 1;
                        }
                    }
                    if called_loci == 0 {
                        return Err(StageError::new(
                            "bio.AllGenotypesMissing",
                            "all VCF loci were missing; cannot estimate adaptive allele dosage",
                        ));
                    }
                    Ok(ExtractedFeatures {
                        accession: qc.accession,
                        motifs,
                        mean_alt_dosage: dosage_sum / called_loci as f64,
                        called_loci,
                        gc_content,
                    })
                },
            );

        // Stage 3: Score climate resilience with RFC 0005-style `±` uncertainty propagation.
        let severity = scenario.stress_severity();
        let scored: Vec<ScoredRecord> = runner.run_stage(
            StageSpec::plain(
                "climate_resilience_score",
                "std.bio.plant",
                "ExtractedFeatures",
            ),
            extracted,
            &mut quarantine,
            |f| f.accession.species_id.clone(),
            |f| f.accession.clone(),
            |feat| {
                let score = compute_adaptation_score(&feat, scenario, severity);
                let prob_viable = score.composite.prob_exceeds(1.0);
                let candidate = AdaptationCandidate {
                    species_id: feat.accession.species_id.clone(),
                    taxon: feat.accession.taxon.clone(),
                    common_name: feat.accession.common_name.clone(),
                    origin_biome: feat.accession.origin_biome.clone(),
                    score,
                    prob_viable_under_scenario: prob_viable,
                };
                Ok(ScoredRecord {
                    accession: feat.accession,
                    candidate,
                })
            },
        );

        // Stage 4: `@conserved` ecological, biosafety, and sequencing-quality gate (fail closed).
        let gate = self.gate;
        let verified = runner.run_conserved_gate(
            StageSpec::plain("conserved_biosafety_gate", "std.bio.plant", "ScoredRecord"),
            scored,
            &mut quarantine,
            |s| s.accession.species_id.clone(),
            |s| s.accession.clone(),
            |s| gate.verify(s),
        );

        let mut candidates: Vec<AdaptationCandidate> =
            verified.into_iter().map(|s| s.candidate).collect();
        // Deterministic ranking by nominal composite resilience descending, tie-broken by species_id.
        candidates.sort_by(|a, b| {
            b.score
                .composite
                .nominal
                .total_cmp(&a.score.composite.nominal)
                .then_with(|| a.species_id.cmp(&b.species_id))
        });

        let report = runner.finish(&candidates, quarantine.summary());
        let lessons = lesson_sink.lessons();

        PlantPipelineOutcome {
            candidates,
            quarantine,
            report,
            lessons,
        }
    }

    /// Replays quarantined accessions (for example after promoting a healed VCF parser gene).
    pub fn replay_quarantined(
        &self,
        quarantine: &mut Quarantine<SpeciesAccession>,
        scenario: &ClimateScenario,
    ) -> PlantPipelineOutcome {
        let payloads = quarantine.drain_payloads();
        self.run(payloads, scenario)
    }
}

fn compute_adaptation_score(
    feat: &ExtractedFeatures,
    scenario: &ClimateScenario,
    severity: Uncertain,
) -> AdaptationScore {
    let drought_motifs = feat.motifs.total_drought_motifs();
    let heat_motifs = feat.motifs.total_heat_motifs();
    let tel = &feat.accession.telemetry;

    // Normalize physiological measurements into dimensionless trait indices with `±` propagation.
    let wue_norm = tel.water_use_efficiency.scale(1.0 / 6.0);
    let root_norm = tel.root_depth_cm.scale(1.0 / 120.0);
    let motif_drought = Uncertain::exact((drought_motifs as f64 / 4.0).min(1.5));
    let allele_boost = Uncertain::exact(feat.mean_alt_dosage / 2.0);

    let drought_index = Uncertain::weighted_sum(&[
        (0.35, wue_norm),
        (0.25, root_norm),
        (0.20, motif_drought),
        (0.20, allele_boost),
    ]);

    // Thermal headroom above 36 degC + projected warming (`delta_temp_c`).
    let required_temp = Uncertain::exact(36.0) + scenario.delta_temp_c;
    let thermal_margin = (tel.thermal_tolerance_c - required_temp).scale(0.12);
    let motif_heat = Uncertain::exact((heat_motifs as f64 / 2.0).min(1.2));
    let heat_index = Uncertain::weighted_sum(&[
        (0.55, thermal_margin + Uncertain::exact(0.85)),
        (0.25, motif_heat),
        (0.20, allele_boost),
    ]);

    // Composite resilience scales trait indices against climate stress severity.
    let raw_trait = Uncertain::weighted_sum(&[(0.55, drought_index), (0.45, heat_index)]);
    // Mild modulation by scenario stress severity (uncertain).
    let demand_adjustment = Uncertain::exact(1.35) - severity.scale(0.20);
    let composite = raw_trait * demand_adjustment;

    AdaptationScore {
        composite,
        drought_index,
        heat_index,
        drought_motifs,
        heat_motifs,
        mean_alt_dosage: feat.mean_alt_dosage,
        gc_content: feat.gc_content,
    }
}
