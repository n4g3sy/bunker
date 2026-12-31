//! Checks what the `silo` crate uses against the specification of the server, so that a change on Silo's side is
//! seen here and not on screen.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use syn::{Attribute, Fields, Item, Type};

/// Types that have another name in the specification, or that are ours.
const NAMES: [(&str, Option<&str>); 7] = [
    // One of two shapes, a success being the one with less.
    ("ProgressSyncResult", Some("ProgressSyncFailure")),
    ("List", None),
    ("Secret", None),
    ("UserState", Some("CatalogItemUserState")),
    ("Chapter", Some("VersionChapter")),
    ("SubtitleTrack", Some("VersionSubtitleTrack")),
    ("ItemDetail", Some("CatalogItemDetail")),
];

pub fn run(args: &[String]) -> Result<()> {
    let spec = args.first().context("usage: cargo xtask contract <openapi.json>")?;
    let spec: Value = serde_json::from_slice(&std::fs::read(spec).with_context(|| format!("cannot read {spec}"))?)?;
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/silo/src");
    let mut wrong = Vec::new();
    let (mut paths, mut fields) = (0, 0);
    for file in std::fs::read_dir(&source)? {
        let text = std::fs::read_to_string(file?.path())?;
        for path in literals(&text) {
            paths += 1;
            if !known_path(&spec, &path) {
                wrong.push(format!("no operation {path}"));
            }
        }
    }
    let types = syn::parse_file(&std::fs::read_to_string(source.join("types.rs"))?)?;
    for item in types.items {
        let Item::Struct(item) = item else { continue };
        let name = item.ident.to_string();
        let schema = match NAMES.iter().find(|n| n.0 == name) {
            Some((_, None)) => continue,
            Some((_, Some(other))) => other,
            None => name.as_str(),
        };
        let schema = &spec["components"]["schemas"][schema];
        let Some(properties) = schema["properties"].as_object() else {
            wrong.push(format!("no schema {name}"));
            continue;
        };
        let required = |field: &str| schema["required"].as_array().is_some_and(|r| r.iter().any(|v| v == field));
        let whole = has(&item.attrs, "default");
        // What is only sent may leave out what is optional, and must have the rest.
        let read = derives(&item.attrs, "Deserialize");
        let Fields::Named(named) = item.fields else { continue };
        if !read {
            let ours: Vec<String> = named.named.iter().filter_map(|f| Some(f.ident.as_ref()?.to_string())).collect();
            let sent = |field: &&Value| ours.iter().any(|o| field.as_str() == Some(o.trim_start_matches("r#")));
            let missing = schema["required"].as_array().into_iter().flatten().filter(|field| !sent(field));
            wrong.extend(missing.map(|field| format!("{name} does not send {field}")));
        }
        for field in named.named {
            let ident = field.ident.context("a field has a name")?.to_string();
            let field_name = ident.trim_start_matches("r#");
            if has(&field.attrs, "flatten") {
                continue;
            }
            fields += 1;
            if !properties.contains_key(field_name) {
                wrong.push(format!("{name}.{field_name} does not exist"));
            } else if read
                && !(whole || optional(&field.ty) || has(&field.attrs, "default") || has(&field.attrs, "skip_ser"))
                && !required(field_name)
            {
                wrong.push(format!("{name}.{field_name} may be absent, and we need it"));
            }
        }
    }
    println!("{paths} operations and {fields} fields checked");
    if wrong.is_empty() {
        return Ok(());
    }
    bail!("{}", wrong.join("\n"));
}

/// The paths written in the source: `"/watch/{id}/trickplay"`.
fn literals(source: &str) -> Vec<String> {
    let code = source.split("#[cfg(test)]").next().unwrap_or_default();
    let lines = code.lines().filter(|line| !line.trim_start().starts_with("//"));
    let quoted = lines.flat_map(|line| line.split('"').skip(1).step_by(2));
    quoted
        .filter(|text| text.len() > 1 && text.starts_with('/') && !text.starts_with("/api"))
        .map(str::to_owned)
        .collect()
}

/// Whether the specification has this path, whatever its parameters are called.
fn known_path(spec: &Value, path: &str) -> bool {
    let same = |known: &str| {
        let (a, b): (Vec<_>, Vec<_>) = (known.split('/').collect(), path.split('/').collect());
        a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a == b || a.starts_with('{') && b.starts_with('{'))
    };
    let paths = spec["paths"].as_object();
    paths.is_some_and(|paths| paths.keys().any(|known| known.strip_prefix("/api/v2").is_some_and(same)))
}

fn optional(ty: &Type) -> bool {
    matches!(ty, Type::Path(path) if path.path.segments.last().is_some_and(|s| s.ident == "Option"))
}

fn derives(attributes: &[Attribute], word: &str) -> bool {
    use quote::ToTokens;
    attributes.iter().filter(|a| a.path().is_ident("derive")).any(|a| a.to_token_stream().to_string().contains(word))
}

fn has(attributes: &[Attribute], word: &str) -> bool {
    use quote::ToTokens;
    attributes.iter().filter(|a| a.path().is_ident("serde")).any(|a| a.to_token_stream().to_string().contains(word))
}
