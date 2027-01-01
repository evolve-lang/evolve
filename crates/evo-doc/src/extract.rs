//! Walk a parsed Evolve file and build an `evo.document/v0` document.

use evo_syntax::{SyntaxKind, SyntaxNode, parse};
use rowan::NodeOrToken;
use sha2::{Digest, Sha256};

use crate::{
    Audience, CapabilityGrant, Declaration, Document, FitnessClause, OwnedInvariant, Redaction,
    SafetySurface, SyntaxErrorView, TrainingPlan,
};

/// Parses `src` and extracts a literate document. Never fails: syntax errors are
/// recorded on the document.
pub fn extract(src: &str, audience: Audience) -> Document {
    let parsed = parse(src);
    let root = parsed.syntax();
    let preamble_comments = leading_comments(&root);
    let preamble = preamble_comments.join("\n");
    let title = preamble_comments.first().cloned().unwrap_or_default();

    let mut declarations = Vec::new();
    let mut training_plans = Vec::new();
    let mut holdout_secrets = Vec::new();

    for node in root.children() {
        let start = usize::from(node.text_range().start());
        match node.kind() {
            SyntaxKind::SCHEMA_DEF
            | SyntaxKind::FN_DEF
            | SyntaxKind::GENE_DEF
            | SyntaxKind::MODULE_DEF
            | SyntaxKind::PIPELINE_DEF => {
                declarations.push(extract_declaration(
                    &node,
                    attached_comments(src, start, &preamble_comments),
                ));
            }
            SyntaxKind::FITNESS_DEF => {
                let (plan, secrets) = extract_fitness(
                    &node,
                    src,
                    attached_comments(src, start, &preamble_comments),
                    audience,
                );
                holdout_secrets.extend(secrets);
                training_plans.push(plan);
            }
            _ => {}
        }
    }

    let mut doc = Document {
        schema: "evo.document/v0",
        audience,
        source_hash: sha256_hex(src.as_bytes()),
        title,
        preamble,
        declarations,
        training_plans,
        safety: SafetySurface {
            conserved: Vec::new(),
            capabilities: Vec::new(),
            invariants: Vec::new(),
        },
        syntax_errors: syntax_errors(src, parsed.errors()),
        redaction: Redaction {
            policy: audience.as_str().to_string(),
            fields_redacted: if audience == Audience::Agent && !holdout_secrets.is_empty() {
                vec!["training_plans.clauses.holdout".to_string()]
            } else {
                Vec::new()
            },
        },
    };
    fill_safety(&mut doc);
    if audience == Audience::Agent {
        redact_prose(&mut doc, &holdout_secrets);
    }
    doc
}

fn extract_declaration(node: &SyntaxNode, comments: Vec<String>) -> Declaration {
    let kind = match node.kind() {
        SyntaxKind::SCHEMA_DEF => "schema",
        SyntaxKind::FN_DEF => "def",
        SyntaxKind::GENE_DEF => "gene",
        SyntaxKind::MODULE_DEF => "module",
        SyntaxKind::PIPELINE_DEF => "pipeline",
        _ => "def",
    };
    let name = declaration_name(node).unwrap_or_default();
    let decorators = node
        .children()
        .filter(|n| n.kind() == SyntaxKind::DECORATOR)
        .map(|n| collapse_ws(&n.text().to_string()))
        .collect::<Vec<_>>();
    let docstring = if kind == "schema" {
        None
    } else {
        body_docstring(node)
    };
    let (fields, invariants) = if kind == "schema" {
        schema_members(node)
    } else {
        (Vec::new(), Vec::new())
    };
    Declaration {
        kind: kind.to_string(),
        name,
        signature: signature_of(node),
        decorators,
        docstring,
        comments,
        fields,
        invariants,
    }
}

fn extract_fitness(
    node: &SyntaxNode,
    src: &str,
    mut comments: Vec<String>,
    audience: Audience,
) -> (TrainingPlan, Vec<String>) {
    let gene = declaration_name(node).unwrap_or_default();
    let mut clauses = Vec::new();
    let mut secrets = Vec::new();
    comments.extend(indented_comments_in(src, node));
    if let Some(block) = node.children().find(|n| n.kind() == SyntaxKind::BLOCK) {
        for clause in block.children() {
            match clause.kind() {
                SyntaxKind::FITNESS_CLAUSE => {
                    let kind = first_ident(&clause).unwrap_or_else(|| "examples".to_string());
                    let text = clause_payload(&clause);
                    if kind == "holdout" {
                        secrets.extend(string_literals(&clause));
                        clauses.push(holdout_clause(&clause, audience));
                    } else {
                        clauses.push(FitnessClause {
                            kind,
                            text: Some(text),
                            redacted: None,
                            fingerprint: None,
                        });
                    }
                }
                SyntaxKind::SCORE_CLAUSE => {
                    clauses.push(FitnessClause {
                        kind: "score".to_string(),
                        text: Some(clause_payload(&clause)),
                        redacted: None,
                        fingerprint: None,
                    });
                }
                SyntaxKind::INVARIANT_CLAUSE => {
                    clauses.push(FitnessClause {
                        kind: "invariant".to_string(),
                        text: Some(clause_payload(&clause)),
                        redacted: None,
                        fingerprint: None,
                    });
                }
                _ => {}
            }
        }
    }
    (
        TrainingPlan {
            gene,
            comments,
            clauses,
        },
        secrets,
    )
}

fn holdout_clause(clause: &SyntaxNode, audience: Audience) -> FitnessClause {
    let source = collapse_ws(&clause.text().to_string());
    match audience {
        Audience::Human => FitnessClause {
            kind: "holdout".to_string(),
            text: Some(clause_payload(clause)),
            redacted: None,
            fingerprint: None,
        },
        Audience::Agent => FitnessClause {
            kind: "holdout".to_string(),
            text: None,
            redacted: Some(true),
            fingerprint: Some(sha256_hex(source.as_bytes())),
        },
    }
}

fn fill_safety(doc: &mut Document) {
    for decl in &doc.declarations {
        if decl.decorators.iter().any(|d| d.starts_with("@conserved")) {
            doc.safety.conserved.push(decl.name.clone());
        }
        let grants: Vec<String> = decl
            .decorators
            .iter()
            .filter(|d| d.starts_with("@capabilities"))
            .cloned()
            .collect();
        if !grants.is_empty() {
            doc.safety.capabilities.push(CapabilityGrant {
                declaration: decl.name.clone(),
                grants,
            });
        }
        for expr in &decl.invariants {
            doc.safety.invariants.push(OwnedInvariant {
                owner: decl.name.clone(),
                expr: expr.clone(),
            });
        }
    }
    for plan in &doc.training_plans {
        for clause in &plan.clauses {
            if clause.kind == "invariant"
                && let Some(expr) = &clause.text
            {
                doc.safety.invariants.push(OwnedInvariant {
                    owner: plan.gene.clone(),
                    expr: expr.clone(),
                });
            }
        }
    }
}

fn redact_prose(doc: &mut Document, secrets: &[String]) {
    if secrets.is_empty() {
        return;
    }
    doc.title = redact_text(&doc.title, secrets);
    doc.preamble = redact_text(&doc.preamble, secrets);
    for decl in &mut doc.declarations {
        if let Some(docstring) = &mut decl.docstring {
            *docstring = redact_text(docstring, secrets);
        }
        for comment in &mut decl.comments {
            *comment = redact_text(comment, secrets);
        }
    }
    for plan in &mut doc.training_plans {
        for comment in &mut plan.comments {
            *comment = redact_text(comment, secrets);
        }
    }
}

fn redact_text(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "[holdout redacted]");
        }
    }
    out
}

fn leading_comments(root: &SyntaxNode) -> Vec<String> {
    let src = root.text().to_string();
    let mut comments = Vec::new();
    for line in src.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if comments.is_empty() {
                continue;
            }
            break;
        }
        if line.starts_with('#') {
            comments.push(comment_text(trimmed));
        } else {
            break;
        }
    }
    comments
}

/// Column-0 comment lines immediately above `decl_start`, with no blank line
/// between the last comment and the declaration. Preamble comments are omitted.
fn attached_comments(src: &str, decl_start: usize, preamble: &[String]) -> Vec<String> {
    let before = &src[..decl_start.min(src.len())];
    let mut lines: Vec<&str> = before.lines().collect();
    // `decl_start` points at the declaration, so the last split line is the
    // partial line that ends at the declaration (usually empty or indentation).
    if before.ends_with('\n') || before.ends_with('\r') {
        // lines() already dropped the trailing empty piece
    } else if let Some(last) = lines.last()
        && last.trim().is_empty()
    {
        lines.pop();
    }
    let mut comments = Vec::new();
    for line in lines.iter().rev() {
        if line.trim().is_empty() {
            break;
        }
        if line.starts_with('#') {
            comments.push(comment_text(line.trim()));
        } else {
            break;
        }
    }
    comments.reverse();
    if !preamble.is_empty() && comments == preamble {
        return Vec::new();
    }
    comments
}

fn indented_comments_in(src: &str, node: &SyntaxNode) -> Vec<String> {
    let range = node.text_range();
    let start = usize::from(range.start());
    let end = usize::from(range.end()).min(src.len());
    src[start..end]
        .lines()
        .filter(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with('#') && line.starts_with(' ')
        })
        .map(|line| comment_text(line.trim()))
        .collect()
}

fn declaration_name(node: &SyntaxNode) -> Option<String> {
    node.children_with_tokens().find_map(|child| match child {
        NodeOrToken::Token(tok) if tok.kind() == SyntaxKind::IDENT => Some(tok.text().to_string()),
        _ => None,
    })
}

fn signature_of(node: &SyntaxNode) -> String {
    let mut text = String::new();
    for child in node.children_with_tokens() {
        match child {
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::DECORATOR => {}
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::BLOCK => break,
            NodeOrToken::Node(n) => text.push_str(&n.text().to_string()),
            NodeOrToken::Token(tok) if tok.kind() == SyntaxKind::NEWLINE => break,
            NodeOrToken::Token(tok) => text.push_str(tok.text()),
        }
    }
    collapse_ws(text.trim().trim_end_matches(':').trim())
}

fn body_docstring(node: &SyntaxNode) -> Option<String> {
    let block = node.children().find(|n| n.kind() == SyntaxKind::BLOCK)?;
    let stmt = block.children().next()?;
    if stmt.kind() != SyntaxKind::EXPR_STMT {
        return None;
    }
    let literal = stmt.children().next()?;
    if literal.kind() != SyntaxKind::LITERAL || stmt.children().count() != 1 {
        return None;
    }
    let token = literal.children_with_tokens().find_map(|c| match c {
        NodeOrToken::Token(tok) if tok.kind() == SyntaxKind::STRING => Some(tok),
        _ => None,
    })?;
    Some(unquote_string(token.text()))
}

fn schema_members(node: &SyntaxNode) -> (Vec<String>, Vec<String>) {
    let mut fields = Vec::new();
    let mut invariants = Vec::new();
    let Some(block) = node.children().find(|n| n.kind() == SyntaxKind::BLOCK) else {
        return (fields, invariants);
    };
    for child in block.children() {
        match child.kind() {
            SyntaxKind::FIELD_DECL => fields.push(collapse_ws(&child.text().to_string())),
            SyntaxKind::INVARIANT_CLAUSE => {
                invariants.push(clause_payload(&child));
            }
            _ => {}
        }
    }
    (fields, invariants)
}

fn first_ident(node: &SyntaxNode) -> Option<String> {
    node.children_with_tokens().find_map(|child| match child {
        NodeOrToken::Token(tok) if tok.kind() == SyntaxKind::IDENT => Some(tok.text().to_string()),
        _ => None,
    })
}

fn clause_payload(node: &SyntaxNode) -> String {
    let mut text = String::new();
    let mut skipped_head = false;
    for child in node.children_with_tokens() {
        match child {
            NodeOrToken::Token(tok) if !skipped_head && tok.kind() == SyntaxKind::IDENT => {
                skipped_head = true;
            }
            NodeOrToken::Token(_) if !skipped_head => {}
            NodeOrToken::Token(tok)
                if matches!(tok.kind(), SyntaxKind::NEWLINE | SyntaxKind::EQ) =>
            {
                if tok.kind() == SyntaxKind::EQ {
                    skipped_head = true;
                }
            }
            NodeOrToken::Token(tok) => text.push_str(tok.text()),
            NodeOrToken::Node(n) => text.push_str(&n.text().to_string()),
        }
    }
    collapse_ws(text.trim())
}

fn string_literals(node: &SyntaxNode) -> Vec<String> {
    node.descendants_with_tokens()
        .filter_map(|el| match el {
            NodeOrToken::Token(tok) if tok.kind() == SyntaxKind::STRING => {
                Some(unquote_string(tok.text()))
            }
            _ => None,
        })
        .collect()
}

fn comment_text(raw: &str) -> String {
    let trimmed = raw.strip_prefix('#').unwrap_or(raw);
    trimmed.strip_prefix(' ').unwrap_or(trimmed).to_string()
}

fn collapse_ws(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn unquote_string(raw: &str) -> String {
    let mut s = raw;
    for prefix in ["r", "R", "b", "B"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest;
            break;
        }
    }
    let body = if let Some(inner) = s
        .strip_prefix("\"\"\"")
        .and_then(|t| t.strip_suffix("\"\"\""))
    {
        inner
    } else if let Some(inner) = s.strip_prefix("'''").and_then(|t| t.strip_suffix("'''")) {
        inner
    } else if let Some(inner) = s.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        inner
    } else if let Some(inner) = s.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        inner
    } else {
        s
    };
    body.replace("\\n", "\n")
        .replace("\\t", "\t")
        .replace("\\\"", "\"")
        .replace("\\'", "'")
        .replace("\\\\", "\\")
}

fn syntax_errors(src: &str, errors: &[evo_syntax::SyntaxError]) -> Vec<SyntaxErrorView> {
    errors
        .iter()
        .map(|err| {
            let offset = usize::from(err.range.start()).min(src.len());
            let before = &src[..offset];
            let line = before.matches('\n').count() + 1;
            let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
            SyntaxErrorView {
                line,
                col,
                message: err.message.clone(),
            }
        })
        .collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}
