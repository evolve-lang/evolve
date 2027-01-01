//! Markdown and JSON renderings of an [`crate::Document`].

use crate::{Audience, Document, FitnessClause};

/// Pretty JSON for `evo.document/v0`.
pub fn render_json(doc: &Document) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(doc)
}

/// Human-readable Markdown. Holdout text is included only for [`Audience::Human`].
pub fn render_markdown(doc: &Document) -> String {
    let mut out = String::new();
    let title = if doc.title.is_empty() {
        "Evolve document"
    } else {
        doc.title.as_str()
    };
    out.push_str("# ");
    out.push_str(title);
    out.push_str("\n\n");
    if !doc.preamble.is_empty() {
        out.push_str(&doc.preamble);
        out.push_str("\n\n");
    }
    out.push_str(&format!(
        "Audience: `{}`. Source SHA-256: `{}`.\n\n",
        doc.audience.as_str(),
        doc.source_hash
    ));

    if !doc.declarations.is_empty() {
        out.push_str("## Declarations\n\n");
        for decl in &doc.declarations {
            out.push_str(&format!("### `{}` ({})\n\n", decl.name, decl.kind));
            if !decl.comments.is_empty() {
                for comment in &decl.comments {
                    out.push_str(comment);
                    out.push('\n');
                }
                out.push('\n');
            }
            if !decl.decorators.is_empty() {
                for decorator in &decl.decorators {
                    out.push_str("- `");
                    out.push_str(decorator);
                    out.push_str("`\n");
                }
                out.push('\n');
            }
            out.push_str("```evo\n");
            out.push_str(&decl.signature);
            out.push_str("\n```\n\n");
            if let Some(docstring) = &decl.docstring {
                out.push_str(docstring);
                out.push_str("\n\n");
            }
            if !decl.fields.is_empty() {
                out.push_str("Fields:\n\n");
                for field in &decl.fields {
                    out.push_str("- `");
                    out.push_str(field);
                    out.push_str("`\n");
                }
                out.push('\n');
            }
            if !decl.invariants.is_empty() {
                out.push_str("Invariants:\n\n");
                for invariant in &decl.invariants {
                    out.push_str("- `");
                    out.push_str(invariant);
                    out.push_str("`\n");
                }
                out.push('\n');
            }
        }
    }

    if !doc.training_plans.is_empty() {
        out.push_str("## Training plans\n\n");
        for plan in &doc.training_plans {
            out.push_str(&format!("### Fitness for `{}`\n\n", plan.gene));
            for comment in &plan.comments {
                out.push_str(comment);
                out.push('\n');
            }
            if !plan.comments.is_empty() {
                out.push('\n');
            }
            for clause in &plan.clauses {
                out.push_str("- ");
                out.push_str(&render_clause(clause, doc.audience));
                out.push('\n');
            }
            out.push('\n');
        }
    }

    out.push_str("## Safety\n\n");
    if doc.safety.conserved.is_empty() {
        out.push_str("No `@conserved` declarations.\n\n");
    } else {
        out.push_str("Conserved:\n\n");
        for name in &doc.safety.conserved {
            out.push_str("- `");
            out.push_str(name);
            out.push_str("`\n");
        }
        out.push('\n');
    }
    if !doc.safety.capabilities.is_empty() {
        out.push_str("Capabilities:\n\n");
        for grant in &doc.safety.capabilities {
            out.push_str(&format!(
                "- `{}`: {}\n",
                grant.declaration,
                grant.grants.join(", ")
            ));
        }
        out.push('\n');
    }
    if !doc.safety.invariants.is_empty() {
        out.push_str("Invariants:\n\n");
        for invariant in &doc.safety.invariants {
            out.push_str(&format!("- `{}`: `{}`\n", invariant.owner, invariant.expr));
        }
        out.push('\n');
    }

    if !doc.syntax_errors.is_empty() {
        out.push_str("## Syntax errors\n\n");
        for err in &doc.syntax_errors {
            out.push_str(&format!("- {}:{}: {}\n", err.line, err.col, err.message));
        }
    }
    out
}

fn render_clause(clause: &FitnessClause, audience: Audience) -> String {
    if clause.kind == "holdout" && (audience == Audience::Agent || clause.redacted == Some(true)) {
        let fingerprint = clause.fingerprint.as_deref().unwrap_or("");
        return format!("`holdout` redacted (fingerprint `{fingerprint}`)");
    }
    let text = clause.text.as_deref().unwrap_or("");
    format!("`{}` {}", clause.kind, text)
}
