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
}
