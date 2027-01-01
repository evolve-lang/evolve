//! Dataset and stage provenance reports (RFC 0008).

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageProvenance {
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gene: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epoch: Option<u64>,
    pub records_in: usize,
    pub records_out: usize,
    pub records_quarantined: usize,
    pub input_digest: String,
    pub output_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuarantineEntry {
    pub record_id: String,
    pub stage: String,
    pub error_kind: String,
    pub lesson_id: String,
    pub input_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConservedCheckSummary {
    pub name: String,
    pub passed: usize,
    pub rejected: usize,
}

/// Immutable audit and lineage report for one pipeline execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PipelineRunReport {
    pub pipeline: String,
    pub run_id: String,
    pub started_at: String,
    pub finished_at: String,
    pub input_digest: String,
    pub output_digest: String,
    pub stages: Vec<StageProvenance>,
    pub quarantined: Vec<QuarantineEntry>,
    pub conserved_checks: Vec<ConservedCheckSummary>,
}

impl PipelineRunReport {
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}
