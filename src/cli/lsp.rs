//! `gesso lsp`: the language server for estate files.
//!
//! The types in `gesso::model` are indexed by `build.rs` and embedded here, so
//! the server completes and validates exactly what the viewer will accept as
//! far as the types go. What only [`Graph::build`](gesso::graph::Graph::build)
//! knows (clashing ids, links that point nowhere or cross depths) is not
//! reported in the editor; `gesso check` says it.

use anyhow::{Context, Result, bail};
use roniker::RustAnalyzer;

/// The index of `gesso::model` that `build.rs` made.
fn analyzer() -> Result<RustAnalyzer> {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/model.json")))
        .context("the embedded model index doesn't deserialize")
}

/// Serve the language server on stdin and stdout until the client exits.
pub fn run() -> Result<()> {
    let analyzer = analyzer()?;
    if analyzer.root_type_info().is_none() {
        bail!("the model index has no Estate type, so there is nothing to serve");
    }

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("couldn't start the runtime")?
        .block_on(roniker::serve(analyzer, false));
    Ok(())
}

#[cfg(test)]
mod test_lsp {
    use super::*;

    /// The root type has to be in the index, or the server comes up serving
    /// nothing.
    #[test]
    fn the_root_type_is_indexed() {
        let analyzer = analyzer().unwrap();
        let root = analyzer.root_type_info().expect("Estate is indexed");
        assert_eq!(root.name, "crate::model::Estate");
    }

    /// A field whose type the index lacks draws an `unknown-type` error on
    /// whatever an estate file writes for it, which is what happens when a
    /// type an estate can name is defined outside `src/model`.
    #[test]
    fn every_field_type_is_indexed() {
        let unknown = analyzer().unwrap().validate_field_types();
        assert!(
            unknown.is_empty(),
            "types missing from the model index: {unknown:#?}"
        );
    }

    /// Every kind of element can be looked up by the name a file writes.
    #[test]
    fn every_element_is_indexed() {
        let analyzer = analyzer().unwrap();
        for name in [
            "Element",
            "Host",
            "Service",
            "Http",
            "Wol",
            "Account",
            "Repository",
            "Component",
            "Database",
            "Bucket",
            "Queue",
            "Api",
            "Generic",
            "Link",
            "Os",
            "DeviceClass",
        ] {
            assert!(analyzer.has_type(name), "{name} is missing from the index");
        }
    }

    /// A variant that wraps a struct is indexed with that struct's fields,
    /// which is how a file writes it. Indexed as written in Rust, with one
    /// unnamed field, the server flags `Ssh()` and accepts `Ssh(Ssh())`.
    #[test]
    fn a_variant_is_indexed_the_way_a_file_writes_it() {
        use roniker::TypeKind;

        let analyzer = analyzer().unwrap();
        for (enumeration, variant, field) in [
            ("Element", "Host", "services"),
            ("Element", "Link", "from"),
            ("Service", "Http", "tls"),
            ("Service", "Ssh", "port"),
            ("Element", "Cluster", "namespaces"),
            ("Element", "Cloud", "resources"),
            ("Resource", "Cluster", "namespaces"),
            ("Guest", "Vm", "guests"),
            ("Guest", "Container", "image"),
        ] {
            let info = analyzer.get_type_info(enumeration).unwrap();
            let TypeKind::Enum(variants) = &info.kind else {
                panic!("{enumeration} is not an enum");
            };
            let variant = variants.iter().find(|v| v.name == variant).unwrap();
            let names: Vec<&str> = variant.fields.iter().map(|f| f.name.as_str()).collect();
            assert!(names.contains(&field), "{names:?}");
            assert!(!names.contains(&"0"), "{names:?}");
        }
    }

    /// The skill documents the model by hand. Everything a file can write has
    /// to be in it, or an agent following it won't know the model grew.
    #[test]
    fn the_skill_covers_the_whole_model() {
        use roniker::TypeKind;

        let skill = include_str!("../../SKILL.md");
        let mentions = |name: &str| skill.contains(&format!("`{name}`"));

        let analyzer = analyzer().unwrap();
        let mut missing = Vec::new();
        for info in analyzer.get_all_types() {
            let type_name = info.name.rsplit("::").next().unwrap();
            let names: Vec<&str> = match &info.kind {
                TypeKind::Struct(fields) => fields.iter().map(|f| f.name.as_str()).collect(),
                TypeKind::Enum(variants) => variants.iter().map(|v| v.name.as_str()).collect(),
            };
            for name in names {
                // A tuple struct's fields are numbered, not named.
                if name.parse::<usize>().is_err() && !mentions(name) {
                    missing.push(format!("{type_name}::{name}"));
                }
            }
        }
        missing.sort();
        assert!(missing.is_empty(), "SKILL.md doesn't mention: {missing:#?}");
    }
}
