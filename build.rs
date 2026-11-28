fn main() {
    #[cfg(feature = "cli")]
    index_model();
}

/// Index the types in `src/model` for `gesso lsp`, which serves completions and
/// diagnostics for estate files from what is written here.
///
/// Only `src/model` is read, so every type an estate file can name has to be
/// defined there.
#[cfg(feature = "cli")]
fn index_model() {
    use roniker::TypeKind;
    use std::{env, fs, path::PathBuf};

    let model_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("src/model");
    println!("cargo:rerun-if-changed={}", model_dir.display());

    let mut files: Vec<PathBuf> = fs::read_dir(&model_dir)
        .expect("src/model exists")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect();
    files.sort();

    let mut analyzer = roniker::RustAnalyzer::with_root_type("crate::model::Estate");
    for file in files {
        let module = file.file_stem().unwrap().to_str().unwrap();
        // The module path is spelled out rather than inferred from the file
        // path, which would go wrong in a checkout below a directory named
        // `src`.
        let prefix = match module {
            "mod" => "crate::model".to_string(),
            module => format!("crate::model::{module}"),
        };
        let source = fs::read_to_string(&file).expect("model source is readable");
        analyzer
            .add_source_with_prefix(&prefix, &source)
            .unwrap_or_else(|error| panic!("{} doesn't parse: {error}", file.display()));
    }

    // Defined alongside the model, but nothing a file can write.
    analyzer.remove_type("crate::model::ParseError");

    // gesso reads every file with RON's `unwrap_variant_newtypes` on, so a
    // variant that wraps a struct (`Element::Host(Host)`) is written with that
    // struct's fields: `Host(id: "web")`. The index would say such a variant
    // holds one value, and the LSP would then accept `Host(Host(id: "web"))`,
    // which gesso doesn't, and flag `Ssh()`, which it does. So each of those
    // variants is given its struct's fields, which is how a file sees it.
    let enums: Vec<String> = analyzer
        .get_all_types()
        .into_iter()
        .filter(|info| matches!(info.kind, TypeKind::Enum(_)))
        .map(|info| info.name.clone())
        .collect();
    for name in enums {
        let mut info = analyzer.remove_type(&name).expect("it was just listed");
        if let TypeKind::Enum(variants) = &mut info.kind {
            for variant in variants {
                let [wrapped] = variant.fields.as_slice() else {
                    continue;
                };
                // A tuple variant's one field is numbered rather than named.
                if wrapped.name != "0" {
                    continue;
                }
                if let Some(TypeKind::Struct(fields)) = analyzer
                    .get_type_info(&wrapped.type_name)
                    .map(|wrapped| &wrapped.kind)
                {
                    variant.fields = fields.clone();
                }
            }
        }
        analyzer.add_type(info);
    }

    let json = serde_json::to_string(&analyzer).expect("the analyzer serializes");
    let dest = PathBuf::from(env::var("OUT_DIR").unwrap()).join("model.json");
    fs::write(dest, json).expect("OUT_DIR is writable");
}
