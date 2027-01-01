//! Evolve self-healing data pipelines and `std.bio` genetic pipeline prototype (RFC 0008).
//!
//! - [`engine`]: multi-stage pipeline execution with per-record quarantine, `@conserved`
//!   fail-closed gates, and RFC 0006 live-swapping integration.
//! - [`quarantine`]: isolated bad/drifted records with replay after gene promotion.
//! - [`lesson`]: RFC 0002-compliant `evo.lesson/v0` structured failure records with
//!   default SHA-256 input fingerprinting and non-failing sinks.
//! - [`lineage`]: SHA-256 dataset/stage provenance digests and serializable run reports.
//! - [`bio`]: genetic and bioinformatics building blocks (`DnaSequence`, `RnaSequence`,
//!   FASTA, live-swappable VCF genotype parsing, RFC 0005-style uncertain climate
//!   projections, and plant climate-adaptation screening).

pub mod bio;
pub mod engine;
pub mod lesson;
pub mod lineage;
pub mod quarantine;
