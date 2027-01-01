//! Extract literate planning and training documents from Evolve programs (RFC 0009).
//!
//! The `.evo` file is the source of truth. [`extract`] walks the lossless CST and
//! returns an [`Document`] for a human or an agent. Agent documents redact
//! `holdout` clauses (RFC 0003).

mod extract;
mod render;

pub use extract::extract;
pub use render::{render_json, render_markdown};

use serde::Serialize;

/// A derived planning and training document (`evo.document/v0`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Document {
    pub schema: &'static str,
    pub audience: Audience,
    pub source_hash: String,
    pub title: String,
    pub preamble: String,
    pub declarations: Vec<Declaration>,
    pub training_plans: Vec<TrainingPlan>,
    pub safety: SafetySurface,
    pub syntax_errors: Vec<SyntaxErrorView>,
    pub redaction: Redaction,
}

/// Who the document is for. Agents never see holdout paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Audience {
    Human,
    Agent,
}

impl Audience {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
        }
    }
}

/// One extracted declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Declaration {
    pub kind: String,
    pub name: String,
    pub signature: String,
    pub decorators: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docstring: Option<String>,
    pub comments: Vec<String>,
    pub fields: Vec<String>,
    pub invariants: Vec<String>,
}

/// One `fitness` block, paired with its gene name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrainingPlan {
    pub gene: String,
    pub comments: Vec<String>,
    pub clauses: Vec<FitnessClause>,
}

/// One fitness clause. Agent holdout clauses omit `text`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FitnessClause {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redacted: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
}

/// Conserved names, capability grants, and invariants visible in the program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SafetySurface {
    pub conserved: Vec<String>,
    pub capabilities: Vec<CapabilityGrant>,
    pub invariants: Vec<OwnedInvariant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CapabilityGrant {
    pub declaration: String,
    pub grants: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OwnedInvariant {
    pub owner: String,
    pub expr: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SyntaxErrorView {
    pub line: usize,
    pub col: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Redaction {
    pub policy: String,
    pub fields_redacted: Vec<String>,
}
