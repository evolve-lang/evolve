//! Runnable end-to-end demo: genetic data pipeline for researching new plant species
//! for climate-change adaptation (RFC 0008 + RFC 0006 live swapping + RFC 0002 Lessons).
//!
//! Run with:
//!   cargo run -p evo-pipeline --example plant_climate_adaptation

use evo_pipeline::bio::{
    climate::{ClimateScenario, Uncertain},
    plant::{FieldTelemetry, PlantAdaptationPipeline, SpeciesAccession},
    sequence::AlphabetMode,
};

fn main() -> Result<(), String> {
    let scenario = ClimateScenario::ssp5_85_arid();
    let pipeline = PlantAdaptationPipeline::new("plant-climate-lab", AlphabetMode::Iupac)?;

    println!("=== Evolve Genetic Data Pipeline: Plant Climate-Adaptation Research ===");
    println!(
        "Scenario: {} (dT = {} degC, rain = {} mm/yr, VPD = {} kPa)",
        scenario.name, scenario.delta_temp_c, scenario.annual_rain_mm, scenario.vpd_kpa
    );
    println!(
        "Active VCF gene: {} (epoch {})\n",
        pipeline.vcf_runtime().active_variant(),
        pipeline.vcf_runtime().epoch()
    );

    // ------------------------------------------------------------------ Batch 1: Baseline run
    let batch1 = vec![
        SpeciesAccession {
            species_id: "SP-001".into(),
            taxon: "Sorghum propinquum x bicolor".into(),
            common_name: "Arid-adapted wild sorghum hybrid".into(),
            origin_biome: "Sahel dryland".into(),
            fasta_locus:
                ">SP-001 DREB2A_promoter\nATGCCGACTTGACGTGCAAGAAACTTCCGACCGTATAACTGGAAATTTTC".into(),
            vcf_genotypes: vec!["1/1".into(), "0/1".into(), "1/1".into()],
            read_depth: 42,
            phred_qual: 58.0,
            invasive_risk: 0.12,
            has_toxin_or_allergen_marker: false,
            telemetry: FieldTelemetry {
                water_use_efficiency: Uncertain::new(6.8, 0.4),
                root_depth_cm: Uncertain::new(145.0, 12.0),
                thermal_tolerance_c: Uncertain::new(45.5, 0.8),
            },
        },
        SpeciesAccession {
            species_id: "SP-002".into(),
            taxon: "Chenopodium pallidicaule".into(),
            common_name: "High-Andean salt-tolerant kaniwa".into(),
            origin_biome: "Altiplano".into(),
            fasta_locus: ">SP-002 ABF3_promoter\nCCGACGTACGTGCCTAACTGGAAACTTTCGTACGTG".into(),
            vcf_genotypes: vec!["0/1".into(), "1/1".into(), "0/1".into()],
            read_depth: 36,
            phred_qual: 51.2,
            invasive_risk: 0.08,
            has_toxin_or_allergen_marker: false,
            telemetry: FieldTelemetry {
                water_use_efficiency: Uncertain::new(5.9, 0.3),
                root_depth_cm: Uncertain::new(112.0, 9.0),
                thermal_tolerance_c: Uncertain::new(43.2, 0.7),
            },
        },
        SpeciesAccession {
            species_id: "SP-003".into(),
            taxon: "Prosopis juliflora".into(),
            common_name: "Aggressive arid mesquite (ecological risk)".into(),
            origin_biome: "Hyper-arid scrub".into(),
            fasta_locus: ">SP-003 DREB1_promoter\nCCGACCCGACACGTGGTGAAGGTTCTAACTG".into(),
            vcf_genotypes: vec!["1/1".into(), "1/1".into(), "1/1".into()],
            read_depth: 48,
            phred_qual: 61.0,
            invasive_risk: 0.84, // exceeds @conserved limit of 0.30
            has_toxin_or_allergen_marker: false,
            telemetry: FieldTelemetry {
                water_use_efficiency: Uncertain::new(7.4, 0.4),
                root_depth_cm: Uncertain::new(180.0, 15.0),
                thermal_tolerance_c: Uncertain::new(47.0, 0.6),
            },
        },
    ];

    let out1 = pipeline.run(batch1, &scenario);
    println!("--- Batch 1 (baseline diploid VCF format) ---");
    println!(
        "Verified candidates: {} | Quarantined: {} | Lessons emitted: {}",
        out1.candidates.len(),
        out1.quarantine.len(),
        out1.lessons.len()
    );
    for (rank, cand) in out1.candidates.iter().enumerate() {
        println!(
            "  #{}: {} ({}) -> resilience {} (P>1.0 = {:.1}%, drought_motifs={}, heat_motifs={}, dosage={:.2})",
            rank + 1,
            cand.species_id,
            cand.taxon,
            cand.score.composite,
            cand.prob_viable_under_scenario * 100.0,
            cand.score.drought_motifs,
            cand.score.heat_motifs,
            cand.score.mean_alt_dosage
        );
    }
    for q in out1.quarantine.records() {
        println!(
            "  [quarantined] {} at `{}` ({}): {}",
            q.record_id, q.stage, q.error_kind, q.message
        );
    }
    println!(
        "  Batch 1 lineage input_digest:  {}...",
        &out1.report.input_digest[..16]
    );
    println!(
        "  Batch 1 lineage output_digest: {}...\n",
        &out1.report.output_digest[..16]
    );

    // ------------------------------------------------- Batch 2: Sequencing-lab format drift
    let batch2 = vec![
        SpeciesAccession {
            species_id: "SP-004".into(),
            taxon: "Solanum sitiens".into(),
            common_name: "Atacama hyper-arid wild tomato relative".into(),
            origin_biome: "Atacama desert".into(),
            fasta_locus: ">SP-004 HSFA2_DREB_locus\nCCGACRYACGTGTTGAAGCTTCGAAATTTTCACCGACTAACTG"
                .into(),
            // New sequencing caller emits phased & multi-allelic VCF genotypes + phased missing:
            vcf_genotypes: vec!["0|2".into(), "1|1".into(), ".|.".into()],
            read_depth: 54,
            phred_qual: 64.5,
            invasive_risk: 0.05,
            has_toxin_or_allergen_marker: false,
            telemetry: FieldTelemetry {
                water_use_efficiency: Uncertain::new(7.2, 0.35),
                root_depth_cm: Uncertain::new(138.0, 10.0),
                thermal_tolerance_c: Uncertain::new(46.8, 0.7),
            },
        },
        SpeciesAccession {
            species_id: "SP-005".into(),
            taxon: "Setaria italica x viridis".into(),
            common_name: "Heat-tolerant foxtail millet line".into(),
            origin_biome: "Steppe margin".into(),
            fasta_locus: ">SP-005 DREB_locus\nATGCCGACGTACGTGGAAGCTTC".into(),
            // Still uses baseline unphased format: must keep landing even when SP-004 drifts!
            vcf_genotypes: vec!["0/1".into(), "1/1".into()],
            read_depth: 33,
            phred_qual: 49.0,
            invasive_risk: 0.14,
            has_toxin_or_allergen_marker: false,
            telemetry: FieldTelemetry {
                water_use_efficiency: Uncertain::new(6.1, 0.4),
                root_depth_cm: Uncertain::new(108.0, 8.0),
                thermal_tolerance_c: Uncertain::new(44.1, 0.8),
            },
        },
    ];

    let mut out2 = pipeline.run(batch2, &scenario);
    println!(
        "--- Batch 2 (sequencing caller switched SP-004 to phased multi-allelic `0|2`, `.|.`) ---"
    );
    println!(
        "Verified candidates: {} (healthy row SP-005 still landed!) | Quarantined: {} | Lessons: {}",
        out2.candidates.len(),
        out2.quarantine.len(),
        out2.lessons.len()
    );
    for q in out2.quarantine.records() {
        println!(
            "  [quarantined] {} at `{}` ({}): {} [lesson={}]",
            q.record_id, q.stage, q.error_kind, q.message, q.lesson_id
        );
    }

    // ----------------------------------------- RFC 0006 Human-approved signed live swap + replay
    println!("\n--- Promoting healed VCF gene (`gen-1`) with Ed25519 human approval ---");
    let poll = pipeline
        .vcf_runtime()
        .promote_healed_v1("human:botanist-lead");
    println!(
        "Live swap applied: {} | Refused: {} | Active variant: {} (epoch {})",
        poll.applied.len(),
        poll.refused.len(),
        pipeline.vcf_runtime().active_variant(),
        pipeline.vcf_runtime().epoch()
    );

    let replayed = pipeline.replay_quarantined(&mut out2.quarantine, &scenario);
    println!("\n--- Replay of quarantined Batch 2 accessions after live swap ---");
    println!(
        "Recovered candidates: {} | Remaining quarantined: {}",
        replayed.candidates.len(),
        replayed.quarantine.len()
    );
    for cand in &replayed.candidates {
        println!(
            "  RECOVERED {} ({}) -> resilience {} (P>1.0 = {:.1}%, drought_motifs={}, heat_motifs={}, dosage={:.2})",
            cand.species_id,
            cand.taxon,
            cand.score.composite,
            cand.prob_viable_under_scenario * 100.0,
            cand.score.drought_motifs,
            cand.score.heat_motifs,
            cand.score.mean_alt_dosage
        );
    }

    Ok(())
}
