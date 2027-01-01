//! VCF genotype parsing backed by an RFC 0006 live-swappable gene (`evo-runtime`).
//!
//! Starts with `gen-0` (strict unphased diploid `0/0`, `0/1`, `1/1`), demonstrates
//! format-drift quarantine when a sequencing center switches to phased/multi-allelic
//! genotypes (`0|2`, `.|.`), and promotes `gen-1` via a signed Ed25519
//! [`PromotionRecord`] without restarting the pipeline.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use ed25519_dalek::SigningKey;
use evo_runtime::live::{
    Action, Approval, Batch, CallError, Code, Compiler, Ctx, EventKind, Failure, Gate,
    GeneManifest, Identity, LineageEvent, LiveConfig, Manifest, ManualClock, MemoryLog, Origin,
    PollReport, PromotionRecord, Runtime,
    footprint::{contract_hash, footprint, footprint_with, module_names},
    record::sha256_hex,
};
use serde::Serialize;

use crate::{engine::StageError, lesson::now_rfc3339};

pub const PARSE_GENOTYPE_GENE: &str = "bio.vcf.parse_genotype";

/// Module source containing the `@conserved` biosafety anchor and the `gen-0` gene.
pub const PARSE_GENOTYPE_MODULE: &str = "\
gene def parse_genotype(raw: str) -> float | none:
    parts = raw.split(\"/\")
    return float(int(parts[0]) + int(parts[1]))
";

/// `gen-0`: baseline unphased diploid VCF genotype parser.
pub const PARSE_GENOTYPE_V0: &str = "\
gene def parse_genotype(raw: str) -> float | none:
    parts = raw.split(\"/\")
    return float(int(parts[0]) + int(parts[1]))
";

/// `gen-1`: healed parser supporting phased (`|`), multi-allelic (`0|2`), and missing (`./.`, `.|.`).
pub const PARSE_GENOTYPE_V1: &str = "\
gene def parse_genotype(raw: str) -> float | none:
    text = raw.strip()
    sep = \"|\" if \"|\" in text else \"/\"
    parts = text.split(sep)
    return float(len(parts))
";

/// Faulty variant (`gen-2`) used in tests to exercise RFC 0006 probation auto-revert
/// (returns a negative dosage, violating `0.0 <= dosage <= 2.0`).
pub const PARSE_GENOTYPE_BAD_V2: &str = "\
gene def parse_genotype(raw: str) -> float | none:
    text = raw.strip()
    return -1.0
";

/// Value exchanged across [`evo_runtime::live::Runtime`] calls for VCF genotype parsing.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum VcfValue {
    Raw(String),
    Dosage(Option<f64>),
}

/// Parsed genotype representation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Genotype {
    HomozygousRef,
    Heterozygous,
    HomozygousAlt,
    MultiAllelic { alt_dosage: f64, phased: bool },
    Missing,
}

/// One typed VCF variant call record.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VariantCall {
    pub chrom: String,
    pub pos: u64,
    pub ref_allele: String,
    pub alt_allele: String,
    pub raw_gt: String,
    pub dosage: Option<f64>,
    pub depth: u32,
    pub qual: f64,
}

#[derive(Default)]
struct VcfCompiler {
    implementations: Mutex<BTreeMap<String, Code<VcfValue>>>,
}

impl VcfCompiler {
    fn register(
        &self,
        source: &str,
        code: impl Fn(&Ctx<VcfValue>, VcfValue) -> Result<VcfValue, Failure> + Send + Sync + 'static,
    ) {
        if let Ok(mut map) = self.implementations.lock() {
            map.insert(source.to_string(), Arc::new(code));
        }
    }
}

impl Compiler<VcfValue> for VcfCompiler {
    fn compile(&self, _gene: &str, source: &str) -> Result<Code<VcfValue>, String> {
        self.implementations
            .lock()
            .ok()
            .and_then(|map| map.get(source).cloned())
            .ok_or_else(|| "unknown variant source in VcfCompiler".to_string())
    }
}

/// Live-swappable VCF genotype gene runtime backed by [`evo_runtime::live::Runtime`].
///
/// Configured in [`Origin::Staging`] with Ed25519 signature verification and
/// probation auto-revert enabled (RFC 0004 & RFC 0006).
pub struct VcfGeneRuntime {
    runtime: Runtime<VcfValue>,
    compiler: Arc<VcfCompiler>,
    log: Arc<MemoryLog>,
    signing_key: SigningKey,
    manifest: Manifest,
    promo_dir: PathBuf,
    batch_seq: AtomicUsize,
}

impl Drop for VcfGeneRuntime {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.promo_dir);
    }
}

impl VcfGeneRuntime {
    /// Starts a live runtime at `gen-0` with Ed25519 trust and dosage invariants enforced.
    pub fn new(project: &str) -> Result<Self, String> {
        static DIR_COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir_id = DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let promo_dir =
            std::env::temp_dir().join(format!("evo-pipeline-vcf-{}-{dir_id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&promo_dir);
        std::fs::create_dir_all(&promo_dir).map_err(|e| format!("create promo dir: {e}"))?;

        let signing_key = SigningKey::from_bytes(&[0x42; 32]);
        let verifying_key = signing_key.verifying_key();

        let manifest = build_manifest();
        let config = LiveConfig {
            origins: BTreeSet::from([Origin::Staging, Origin::Dev]),
            source: Some(promo_dir.clone()),
            trust: vec![verifying_key],
            probation: Duration::from_secs(30 * 60),
            invariant_sampling: 1.0,
            max_draining: 4,
            retain_warm: 2,
            auto_revert: true,
            gates: BTreeMap::new(),
            frozen: false,
        };

        let log = Arc::new(MemoryLog::new());
        let compiler = Arc::new(VcfCompiler::default());
        compiler.register(PARSE_GENOTYPE_V0, |_, arg| exec_v0(arg));
        compiler.register(PARSE_GENOTYPE_V1, |_, arg| exec_v1(arg));
        compiler.register(PARSE_GENOTYPE_BAD_V2, |_, arg| exec_bad_v2(arg));

        let clock = Arc::new(ManualClock::default());
        let runtime = Runtime::builder(
            config,
            Identity::new(project, "bio-pipeline-worker", Origin::Staging),
            manifest.clone(),
            compiler.clone(),
        )
        .events(log.clone())
        .lessons(log.clone())
        .clock(clock)
        .incumbent(PARSE_GENOTYPE_GENE, |_: &Ctx<VcfValue>, arg: VcfValue| {
            exec_v0(arg)
        })
        .invariant(
            PARSE_GENOTYPE_GENE,
            "dosage_in_bounds",
            |_input, output| match output {
                VcfValue::Dosage(None) => true,
                VcfValue::Dosage(Some(d)) => d.is_finite() && (0.0..=2.0).contains(d),
                VcfValue::Raw(_) => false,
            },
        )
        .start()
        .map_err(|e| format!("failed to start live runtime: {e:?}"))?;

        Ok(Self {
            runtime,
            compiler,
            log,
            signing_key,
            manifest,
            promo_dir,
            batch_seq: AtomicUsize::new(0),
        })
    }

    pub fn active_variant(&self) -> String {
        self.runtime
            .incumbent(PARSE_GENOTYPE_GENE)
            .unwrap_or_else(|| "unknown".to_string())
    }

    pub fn epoch(&self) -> u64 {
        self.runtime.epoch()
    }

    pub fn extinct_variants(&self) -> BTreeSet<String> {
        self.runtime.extinct(PARSE_GENOTYPE_GENE)
    }

    pub fn runtime_events(&self, kind: EventKind) -> Vec<LineageEvent> {
        self.log
            .events()
            .into_iter()
            .filter(|e| e.kind == kind)
            .collect()
    }

    /// Calls the currently active genotype-parsing gene variant through RFC 0006 pinning.
    pub fn parse_genotype_dosage(&self, raw: &str) -> Result<Option<f64>, StageError> {
        match self
            .runtime
            .call(PARSE_GENOTYPE_GENE, VcfValue::Raw(raw.to_string()))
        {
            Ok(VcfValue::Dosage(d)) => Ok(d),
            Ok(VcfValue::Raw(_)) => Err(StageError::new(
                "bio.VcfContractViolation",
                "gene returned unexpected Raw value instead of Dosage",
            )),
            Err(CallError::Failed(failure)) => Err(StageError::new(failure.kind, failure.message)),
            Err(CallError::InvariantViolated {
                invariant, variant, ..
            }) => Err(StageError::new(
                "bio.InvariantViolated",
                format!(
                    "gene variant `{variant}` violated invariant `{invariant}` (auto-revert triggered)"
                ),
            )),
            Err(other) => Err(StageError::new(
                "bio.RuntimeError",
                format!("runtime dispatch error: {other:?}"),
            )),
        }
    }

    /// Promotes `gen-1` (healed phased/multi-allelic/missing parser) via a human-approved,
    /// Ed25519-signed RFC 0006 [`PromotionRecord`], and polls the live runtime.
    pub fn promote_healed_v1(&self, approver: &str) -> PollReport {
        self.promote_source(1, PARSE_GENOTYPE_V1, approver)
    }

    /// Promotes the intentionally faulty `gen-2` variant (returns `-1.0`) for testing
    /// probation auto-revert on invariant violation.
    pub fn promote_faulty_v2(&self, approver: &str) -> PollReport {
        self.promote_source(2, PARSE_GENOTYPE_BAD_V2, approver)
    }

    /// Publishes an unsigned promotion record (expected to be refused in `Origin::Staging`).
    pub fn publish_unsigned_v1(&self, approver: &str) -> PollReport {
        let record = self.build_record(1, PARSE_GENOTYPE_V1, approver);
        self.write_and_poll(vec![record])
    }

    fn promote_source(&self, generation: u32, source: &str, approver: &str) -> PollReport {
        let mut record = self.build_record(generation, source, approver);
        record.sign(&self.signing_key);
        self.write_and_poll(vec![record])
    }

    fn build_record(&self, generation: u32, source: &str, approver: &str) -> PromotionRecord {
        let gm = &self.manifest.genes[PARSE_GENOTYPE_GENE];
        let variant = variant_id(generation, source);
        PromotionRecord {
            action: Action::Promote,
            gene: PARSE_GENOTYPE_GENE.to_string(),
            variant: variant.clone(),
            source: source.to_string(),
            source_hash: sha256_hex(source.as_bytes()),
            params: BTreeMap::new(),
            approval: Some(Approval {
                variant,
                gate: Gate::Human,
                actor: approver.to_string(),
                time: now_rfc3339(),
            }),
            contract_hash: gm.contract_hash.clone(),
            capabilities: BTreeSet::new(),
            footprint: footprint_with(source, PARSE_GENOTYPE_GENE, &gm.module_names)
                .unwrap_or_default(),
            conserved: self.manifest.conserved.clone(),
            language_version: self.manifest.language_version.clone(),
            signature: None,
        }
    }

    fn write_and_poll(&self, records: Vec<PromotionRecord>) -> PollReport {
        let seq = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let path = self.promo_dir.join(format!("{seq:04}.json"));
        let _ = write_batch(&path, records);
        // Ensure compiler stays referenced (live runtime holds its own Arc).
        let _ = &self.compiler;
        self.runtime.poll_source()
    }
}

fn write_batch(path: &Path, records: Vec<PromotionRecord>) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(&Batch { records }).expect("batch serializes");
    std::fs::write(path, text)
}

fn variant_id(generation: u32, source: &str) -> String {
    format!(
        "{PARSE_GENOTYPE_GENE}@gen-{generation}#{}",
        &sha256_hex(source.as_bytes())[..6]
    )
}

fn build_manifest() -> Manifest {
    let gm = GeneManifest {
        incumbent: variant_id(0, PARSE_GENOTYPE_V0),
        source_hash: sha256_hex(PARSE_GENOTYPE_V0.as_bytes()),
        params: BTreeMap::new(),
        contract_hash: contract_hash(PARSE_GENOTYPE_MODULE, PARSE_GENOTYPE_GENE)
            .expect("valid v0 gene contract"),
        capabilities: BTreeSet::new(),
        footprint: footprint(PARSE_GENOTYPE_MODULE, PARSE_GENOTYPE_GENE)
            .expect("valid v0 gene footprint"),
        module_names: module_names(PARSE_GENOTYPE_MODULE).expect("valid module names"),
        frozen: false,
    };
    Manifest {
        language_version: "0.6.2".to_string(),
        frozen_build: false,
        conserved: BTreeMap::from([(
            "bio.plant.biosafety_gate".to_string(),
            sha256_hex(b"conserved:biosafety_gate:v1"),
        )]),
        genes: BTreeMap::from([(PARSE_GENOTYPE_GENE.to_string(), gm)]),
    }
}

/// `gen-0` implementation: strict unphased biallelic diploid (`0/0`, `0/1`, `1/1`).
fn exec_v0(arg: VcfValue) -> Result<VcfValue, Failure> {
    let VcfValue::Raw(raw) = arg else {
        return Err(Failure::new(
            "bio.TypeError",
            "expected raw genotype string",
        ));
    };
    let text = raw.trim();
    if !text.contains('/') || text.contains('|') {
        return Err(Failure::new(
            "bio.VcfFormatDrift",
            format!("expected unphased `/` diploid genotype, got `{text}`"),
        ));
    }
    let parts: Vec<&str> = text.split('/').collect();
    if parts.len() != 2 {
        return Err(Failure::new(
            "bio.VcfFormatDrift",
            format!("expected 2 alleles separated by `/`, got `{text}`"),
        ));
    }
    let mut sum = 0u32;
    for allele in parts {
        match allele {
            "0" => {}
            "1" => sum += 1,
            other => {
                return Err(Failure::new(
                    "bio.VcfFormatDrift",
                    format!("unsupported allele `{other}` in `{text}` (gen-0 only parses 0/1)"),
                ));
            }
        }
    }
    Ok(VcfValue::Dosage(Some(f64::from(sum))))
}

/// `gen-1` healed implementation: supports unphased (`/`), phased (`|`),
/// multi-allelic (`0|2`, `2/1` -> any non-zero allele counts as alternate), and
/// missing calls (`./.`, `.|.`, `./1`).
fn exec_v1(arg: VcfValue) -> Result<VcfValue, Failure> {
    let VcfValue::Raw(raw) = arg else {
        return Err(Failure::new(
            "bio.TypeError",
            "expected raw genotype string",
        ));
    };
    let text = raw.trim();
    let sep = if text.contains('|') && !text.contains('/') {
        '|'
    } else if text.contains('/') && !text.contains('|') {
        '/'
    } else {
        return Err(Failure::new(
            "bio.InvalidGenotype",
            format!("genotype `{text}` must use either `/` or `|`"),
        ));
    };
    let parts: Vec<&str> = text.split(sep).collect();
    if parts.len() != 2 {
        return Err(Failure::new(
            "bio.InvalidGenotype",
            format!("expected diploid genotype, got `{text}`"),
        ));
    }
    if parts.contains(&".") {
        // Validate any non-missing allele before returning None.
        for &p in &parts {
            if p != "." && p.parse::<u32>().is_err() {
                return Err(Failure::new(
                    "bio.InvalidGenotype",
                    format!("invalid allele `{p}` in `{text}`"),
                ));
            }
        }
        return Ok(VcfValue::Dosage(None));
    }
    let mut alt_count = 0.0;
    for allele in parts {
        let idx: u32 = allele.parse().map_err(|_| {
            Failure::new(
                "bio.InvalidGenotype",
                format!("non-integer allele `{allele}` in `{text}`"),
            )
        })?;
        if idx > 0 {
            alt_count += 1.0;
        }
    }
    Ok(VcfValue::Dosage(Some(alt_count)))
}

/// Faulty `gen-2` implementation: violates `dosage_in_bounds` invariant.
fn exec_bad_v2(_arg: VcfValue) -> Result<VcfValue, Failure> {
    Ok(VcfValue::Dosage(Some(-1.0)))
}
