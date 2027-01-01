//! Export a literate planning document from an Evolve file.
//!
//! cargo run -p evo-doc --example doc -- --format md examples/plant_climate_pipeline.evo

use std::env;
use std::fs;
use std::process;

use evo_doc::{Audience, extract, render_json, render_markdown};

fn main() {
    let mut format = None;
    let mut audience = None;
    let mut path = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--format" => {
                format = Some(args.next().unwrap_or_else(|| usage()));
            }
            "--audience" => {
                audience = Some(args.next().unwrap_or_else(|| usage()));
            }
            "-h" | "--help" => usage(),
            other if other.starts_with('-') => usage(),
            other => {
                if path.is_some() {
                    usage();
                }
                path = Some(other.to_string());
            }
        }
    }
    let Some(path) = path else {
        usage();
    };
    let format = format.unwrap_or_else(|| "md".to_string());
    let audience = match audience.as_deref() {
        Some("human") => Audience::Human,
        Some("agent") => Audience::Agent,
        Some(_) => usage(),
        None if format == "json" => Audience::Agent,
        None => Audience::Human,
    };
    let src = fs::read_to_string(&path).unwrap_or_else(|err| {
        eprintln!("{path}: {err}");
        process::exit(1);
    });
    let doc = extract(&src, audience);
    match format.as_str() {
        "json" => match render_json(&doc) {
            Ok(text) => println!("{text}"),
            Err(err) => {
                eprintln!("json: {err}");
                process::exit(1);
            }
        },
        "md" => print!("{}", render_markdown(&doc)),
        _ => usage(),
    }
    if !doc.syntax_errors.is_empty() {
        for err in &doc.syntax_errors {
            eprintln!("{}:{}: {}", err.line, err.col, err.message);
        }
    }
}

fn usage() -> ! {
    eprintln!("usage: doc [--format md|json] [--audience human|agent] <file.evo>");
    process::exit(1);
}
