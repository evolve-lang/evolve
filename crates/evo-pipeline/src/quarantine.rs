//! Per-record quarantine store for self-healing pipelines (RFC 0008).
//!
//! When a stage encounters a malformed, drifted, or invariant-violating record,
//! the record is quarantined instead of aborting healthy records. Quarantined
//! records retain their payload locally so they can be replayed after a gene heals.

use serde::Serialize;

use crate::lineage::QuarantineEntry;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuarantinedRecord<T> {
    pub record_id: String,
    pub stage: String,
    pub error_kind: String,
    pub message: String,
    pub input_fingerprint: String,
    pub lesson_id: String,
    pub payload: T,
}

#[derive(Debug, Clone)]
pub struct Quarantine<T> {
    records: Vec<QuarantinedRecord<T>>,
}

impl<T> Default for Quarantine<T> {
    fn default() -> Self {
        Self {
            records: Vec::new(),
        }
    }
}

impl<T> Quarantine<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, record: QuarantinedRecord<T>) {
        self.records.push(record);
    }

    pub fn records(&self) -> &[QuarantinedRecord<T>] {
        &self.records
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Removes and returns quarantined payloads for replay after a gene heals.
    pub fn drain_payloads(&mut self) -> Vec<T> {
        self.records.drain(..).map(|r| r.payload).collect()
    }

    /// Redacted summary safe to embed in a provenance report (omits raw payloads).
    pub fn summary(&self) -> Vec<QuarantineEntry> {
        self.records
            .iter()
            .map(|r| QuarantineEntry {
                record_id: r.record_id.clone(),
                stage: r.stage.clone(),
                error_kind: r.error_kind.clone(),
                lesson_id: r.lesson_id.clone(),
                input_fingerprint: r.input_fingerprint.clone(),
            })
            .collect()
    }
}
