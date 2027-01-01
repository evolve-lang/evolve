//! Core self-healing pipeline runner with quarantine, Lessons, and `@conserved` gates.

use std::sync::Arc;

use evo_runtime::live::Origin;
use serde::Serialize;

use crate::{
    lesson::{
        LessonInput, LessonSite, PipelineLesson, PipelineLessonSink, digest_json, now_rfc3339, ulid,
    },
    lineage::{ConservedCheckSummary, PipelineRunReport, QuarantineEntry, StageProvenance},
    quarantine::{Quarantine, QuarantinedRecord},
};

/// Typed stage failure that routes a record into quarantine and emits a Lesson.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageError {
    pub kind: String,
    pub message: String,
}

impl StageError {
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
        }
    }
}

/// Metadata identifying a pipeline stage and (optionally) the RFC 0006 gene variant it ran.
#[derive(Debug, Clone)]
pub struct StageSpec {
    pub name: String,
    pub module: String,
    pub gene: Option<String>,
    pub variant: Option<String>,
    pub epoch: Option<u64>,
    pub input_type: String,
}

impl StageSpec {
    pub fn plain(
        name: impl Into<String>,
        module: impl Into<String>,
        input_type: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            module: module.into(),
            gene: None,
            variant: None,
            epoch: None,
            input_type: input_type.into(),
        }
    }

    pub fn with_gene(
        mut self,
        gene: impl Into<String>,
        variant: impl Into<String>,
        epoch: u64,
    ) -> Self {
        self.gene = Some(gene.into());
        self.variant = Some(variant.into());
        self.epoch = Some(epoch);
        self
    }
}

/// Runs stages for one pipeline invocation while collecting provenance and emitting Lessons.
pub struct PipelineRunner {
    pipeline: String,
    project: String,
    origin: Origin,
    run_id: String,
    started_at: String,
    input_digest: String,
    stages: Vec<StageProvenance>,
    conserved_checks: Vec<ConservedCheckSummary>,
    lesson_sink: Arc<dyn PipelineLessonSink>,
}

impl PipelineRunner {
    pub fn start<I: Serialize>(
        pipeline: impl Into<String>,
        project: impl Into<String>,
        origin: Origin,
        initial_inputs: &[I],
        lesson_sink: Arc<dyn PipelineLessonSink>,
    ) -> Self {
        Self {
            pipeline: pipeline.into(),
            project: project.into(),
            origin,
            run_id: ulid(),
            started_at: now_rfc3339(),
            input_digest: digest_json(&initial_inputs),
            stages: Vec::new(),
            conserved_checks: Vec::new(),
            lesson_sink,
        }
    }

    /// Transforms a batch of records one by one. Failing records are routed into
    /// `quarantine` (preserving `orig_payload`) and emit an RFC 0002 Lesson.
    pub fn run_stage<In, Out, Orig, IdFn, OrigFn, TransformFn>(
        &mut self,
        spec: StageSpec,
        records: Vec<In>,
        quarantine: &mut Quarantine<Orig>,
        id_of: IdFn,
        orig_of: OrigFn,
        mut transform: TransformFn,
    ) -> Vec<Out>
    where
        In: Serialize,
        Out: Serialize,
        IdFn: Fn(&In) -> String,
        OrigFn: Fn(&In) -> Orig,
        TransformFn: FnMut(In) -> Result<Out, StageError>,
    {
        let input_digest = digest_json(&records);
        let records_in = records.len();
        let mut passed = Vec::with_capacity(records_in);
        let mut quarantined_count = 0usize;

        for record in records {
            let record_id = id_of(&record);
            let fingerprint = digest_json(&record);
            let orig_payload = orig_of(&record);

            match transform(record) {
                Ok(out) => passed.push(out),
                Err(err) => {
                    quarantined_count += 1;
                    let mut tags = vec!["pipeline".to_string(), format!("stage:{}", spec.name)];
                    if spec.gene.is_some() {
                        tags.push("gene".to_string());
                    }
                    let lesson = PipelineLesson::new(
                        &self.project,
                        self.origin,
                        &err.kind,
                        "error",
                        format!(
                            "stage `{}` quarantined record `{record_id}`: {}",
                            spec.name, err.message
                        ),
                        LessonSite {
                            module: spec.module.clone(),
                            function: spec.name.clone(),
                            gene: spec.gene.clone(),
                            variant: spec.variant.clone(),
                        },
                        vec![LessonInput {
                            name: "record".to_string(),
                            value_type: spec.input_type.clone(),
                            fingerprint: fingerprint.clone(),
                        }],
                        tags,
                    );
                    let lesson_id = lesson.id.clone();
                    self.lesson_sink.record(lesson);
                    quarantine.push(QuarantinedRecord {
                        record_id,
                        stage: spec.name.clone(),
                        error_kind: err.kind,
                        message: err.message,
                        input_fingerprint: fingerprint,
                        lesson_id,
                        payload: orig_payload,
                    });
                }
            }
        }

        let output_digest = digest_json(&passed);
        self.stages.push(StageProvenance {
            stage: spec.name,
            gene: spec.gene,
            variant: spec.variant,
            epoch: spec.epoch,
            records_in,
            records_out: passed.len(),
            records_quarantined: quarantined_count,
            input_digest,
            output_digest,
        });
        passed
    }

    /// Runs a `@conserved` fail-closed invariant gate over a batch of records.
    /// Any record failing the gate is quarantined and produces a `conserved`-tagged Lesson.
    pub fn run_conserved_gate<T, Orig, IdFn, OrigFn, CheckFn>(
        &mut self,
        spec: StageSpec,
        records: Vec<T>,
        quarantine: &mut Quarantine<Orig>,
        id_of: IdFn,
        orig_of: OrigFn,
        check: CheckFn,
    ) -> Vec<T>
    where
        T: Serialize,
        IdFn: Fn(&T) -> String,
        OrigFn: Fn(&T) -> Orig,
        CheckFn: Fn(&T) -> Result<(), StageError>,
    {
        let gate_name = spec.name;
        let module = spec.module;
        let input_type = spec.input_type;
        let input_digest = digest_json(&records);
        let records_in = records.len();
        let mut passed = Vec::with_capacity(records_in);
        let mut rejected = 0usize;

        for record in records {
            let record_id = id_of(&record);
            let fingerprint = digest_json(&record);
            match check(&record) {
                Ok(()) => passed.push(record),
                Err(err) => {
                    rejected += 1;
                    let orig_payload = orig_of(&record);
                    let lesson = PipelineLesson::new(
                        &self.project,
                        self.origin,
                        &err.kind,
                        "error",
                        format!(
                            "@conserved gate `{gate_name}` rejected record `{record_id}`: {}",
                            err.message
                        ),
                        LessonSite {
                            module: module.clone(),
                            function: gate_name.clone(),
                            gene: None,
                            variant: None,
                        },
                        vec![LessonInput {
                            name: "candidate".to_string(),
                            value_type: input_type.clone(),
                            fingerprint: fingerprint.clone(),
                        }],
                        vec![
                            "pipeline".to_string(),
                            "conserved".to_string(),
                            format!("gate:{gate_name}"),
                        ],
                    );
                    let lesson_id = lesson.id.clone();
                    self.lesson_sink.record(lesson);
                    quarantine.push(QuarantinedRecord {
                        record_id,
                        stage: gate_name.clone(),
                        error_kind: err.kind,
                        message: err.message,
                        input_fingerprint: fingerprint,
                        lesson_id,
                        payload: orig_payload,
                    });
                }
            }
        }

        let output_digest = digest_json(&passed);
        self.conserved_checks.push(ConservedCheckSummary {
            name: gate_name.clone(),
            passed: passed.len(),
            rejected,
        });
        self.stages.push(StageProvenance {
            stage: gate_name,
            gene: None,
            variant: None,
            epoch: None,
            records_in,
            records_out: passed.len(),
            records_quarantined: rejected,
            input_digest,
            output_digest,
        });
        passed
    }

    pub fn finish<Out: Serialize>(
        self,
        outputs: &[Out],
        quarantined: Vec<QuarantineEntry>,
    ) -> PipelineRunReport {
        PipelineRunReport {
            pipeline: self.pipeline,
            run_id: self.run_id,
            started_at: self.started_at,
            finished_at: now_rfc3339(),
            input_digest: self.input_digest,
            output_digest: digest_json(&outputs),
            stages: self.stages,
            quarantined,
            conserved_checks: self.conserved_checks,
        }
    }
}
