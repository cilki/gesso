//! Compile-time-embedded assets.
//!
//! Both asset consumers read from embedded copies of asset directories so
//! release builds are self-contained and don't depend on the filesystem layout
//! next to the binary:
//!
//! - bevy's [`AssetServer`](bevy::asset::AssetServer) (the `Svg2d` world
//!   entities), via an [`EmbeddedDirReader`] the application registers as its
//!   default asset source.
//! - the icon rasterizer ([`crate::ui::icon`]), via the directories registered
//!   on its [`IconCache`](crate::ui::icon::IconCache).
//!
//! An application overlays its own directories on top of [`dir`], which holds
//! the icons generic enough to ship with this crate.
//!
//! The font an icon's `<text>` is drawn in is embedded too: see
//! [`SVG_PARSER`].

use bevy::asset::io::{AssetReader, AssetReaderError, PathStream, Reader, VecReader};
use include_dir::{Dir, File, include_dir};
use resvg::usvg;
use std::path::Path;
use std::sync::{Arc, LazyLock};

/// Compile-time snapshot of this crate's `assets` directory.
static ASSETS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/assets");

/// The embedded asset directory, for callers that merge multiple sources.
pub fn dir() -> &'static Dir<'static> {
    &ASSETS
}

/// Define a crate's embedded asset bundle.
///
/// Expands to the `ASSETS` snapshot of that crate's own `assets/` directory
/// plus the `dir()` accessor an application overlays onto its asset source.
/// Every crate that ships assets needs exactly this and nothing else.
#[macro_export]
macro_rules! embedded_assets {
    () => {
        /// Compile-time snapshot of this crate's `assets` directory.
        static ASSETS: ::include_dir::Dir<'static> =
            ::include_dir::include_dir!("$CARGO_MANIFEST_DIR/assets");

        /// The embedded asset directory, for the application to merge into
        /// the default asset source.
        pub fn dir() -> &'static ::include_dir::Dir<'static> {
            &ASSETS
        }
    };
}

/// How gesso parses an SVG, which decides what its `<text>` is drawn in.
///
/// The generic families (`sans-serif`, `monospace`, ...), which are what an
/// icon should ask for, all resolve to the font bevy compiles in for its own
/// text ([`use_embedded_font`]). So does a `<text>` naming no family, or one
/// that isn't installed. Such an icon is lettered the same wherever gesso
/// runs, including where there are no fonts at all (a container, a build
/// machine).
///
/// The fonts installed on the machine are loaded behind it, for a family
/// asked for by name and for the glyphs the embedded font lacks: a scraped
/// favicon may be nothing but an emoji in a `<text>`. They are scanned once,
/// the first time an SVG with text is parsed.
static SVG_PARSER: LazyLock<SvgParser> = LazyLock::new(|| SvgParser::new(true));

/// The options and fonts an SVG is parsed with. usvg takes them apart: the
/// fonts are a resolver handed to each parse alongside the options.
struct SvgParser {
    options: usvg::Options,
    fonts: usvg::FontdbResolver,
}

impl SvgParser {
    /// A parser whose fonts are bevy's default font, with the machine's
    /// installed fonts behind it if `system_fonts`.
    ///
    /// The fonts are only gathered when a `<text>` first needs one: most icons
    /// have none, and scanning the machine's fonts takes far longer than
    /// drawing one.
    fn new(system_fonts: bool) -> Self {
        let family = use_embedded_font(&mut usvg::fontdb::Database::new());
        Self {
            options: usvg::Options {
                font_family: family,
                ..usvg::Options::default()
            },
            fonts: usvg::FontdbResolver::new(move || {
                let mut fonts = usvg::fontdb::Database::new();
                if system_fonts {
                    // Before the embedded font: where fontconfig is set up,
                    // this points the generic families at installed fonts.
                    fonts.load_system_fonts();
                }
                use_embedded_font(&mut fonts);
                fonts
            }),
        }
    }

    fn parse(&self, svg: &[u8]) -> Result<usvg::Tree, usvg::Error> {
        let resolvers = usvg::Resolvers {
            font: &self.fonts,
            ..usvg::Resolvers::default()
        };
        usvg::Tree::from_data(svg, &self.options, &resolvers)
    }
}

/// Parse `svg` the way gesso does ([`SVG_PARSER`]).
pub(crate) fn parse_svg(svg: &[u8]) -> Result<usvg::Tree, usvg::Error> {
    SVG_PARSER.parse(svg)
}

/// Add bevy's default font to `fonts` and make it what every generic family
/// means. Returns its family name, which is what is used when no family is
/// named or the one named is absent.
fn use_embedded_font(fonts: &mut usvg::fontdb::Database) -> String {
    let embedded = fonts.load_font_source(usvg::fontdb::Source::Binary(Arc::new(
        bevy::text::DEFAULT_FONT_DATA,
    )));
    let family = embedded
        .first()
        .and_then(|id| fonts.face(*id))
        .and_then(|face| face.families.first())
        .map(|(family, _)| family.clone())
        .expect("bevy's default font has a family name");
    fonts.set_serif_family(&family);
    fonts.set_sans_serif_family(&family);
    fonts.set_monospace_family(&family);
    fonts.set_cursive_family(&family);
    fonts.set_fantasy_family(&family);
    family
}

/// `svg` with every `<text>` replaced by the outlines of its letters, set in
/// the font of [`SVG_PARSER`]. An SVG without text is returned as it is.
///
/// This is how a lettered icon reaches `bevy_svg`, which draws a node. Its
/// loader looks for fonts on the machine and can't be handed one, so on a
/// machine without a font for the family the `<text>` is silently left out.
pub(crate) fn text_as_paths(svg: &[u8]) -> Vec<u8> {
    if !svg.windows(5).any(|window| window == b"<text") {
        return svg.to_vec();
    }
    match parse_svg(svg) {
        Ok(tree) => tree.to_string(&usvg::WriteOptions::default()).into_bytes(),
        // Whoever loads it reports what is wrong with it.
        Err(_) => svg.to_vec(),
    }
}

/// A bevy [`AssetReader`] backed by one or more compile-time-embedded [`Dir`]s.
/// Sources are searched in order, so earlier dirs shadow later ones.
///
/// An `.svg` is served with its text already drawn as paths
/// ([`text_as_paths`]), so `bevy_svg` shows it on a node.
pub struct EmbeddedDirReader {
    dirs: Vec<&'static Dir<'static>>,
}

impl EmbeddedDirReader {
    pub fn new(dirs: Vec<&'static Dir<'static>>) -> Self {
        Self { dirs }
    }

    fn lookup(&self, path: &Path) -> Option<&'static File<'static>> {
        self.dirs.iter().find_map(|dir| dir.get_file(path))
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.iter().any(|dir| dir.get_dir(path).is_some())
    }
}

impl AssetReader for EmbeddedDirReader {
    async fn read<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        match self.lookup(path) {
            Some(file) if path.extension().is_some_and(|extension| extension == "svg") => {
                Ok(VecReader::new(text_as_paths(file.contents())))
            }
            Some(file) => Ok(VecReader::new(file.contents().to_vec())),
            None => Err(AssetReaderError::NotFound(path.to_path_buf())),
        }
    }

    async fn read_meta<'a>(&'a self, path: &'a Path) -> Result<impl Reader + 'a, AssetReaderError> {
        // No embedded `.meta` sidecars; let bevy fall back to default settings.
        Err::<VecReader, _>(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn read_directory<'a>(
        &'a self,
        path: &'a Path,
    ) -> Result<Box<PathStream>, AssetReaderError> {
        Err(AssetReaderError::NotFound(path.to_path_buf()))
    }

    async fn is_directory<'a>(&'a self, path: &'a Path) -> Result<bool, AssetReaderError> {
        Ok(self.is_dir(path))
    }
}

#[cfg(test)]
mod test_assets {
    use super::*;
    use bevy_svg::prelude::Svg;

    fn files(dir: &'static Dir<'static>, found: &mut Vec<&'static File<'static>>) {
        found.extend(dir.files());
        for inner in dir.dirs() {
            files(inner, found);
        }
    }

    /// `svg` with its `<text>` elements cut out.
    fn without_text(svg: &str) -> String {
        let mut kept = String::new();
        let mut rest = svg;
        while let Some(start) = rest.find("<text") {
            let end = start + rest[start..].find("</text>").expect("a closed <text>");
            kept.push_str(&rest[..start]);
            rest = &rest[end + "</text>".len()..];
        }
        kept + rest
    }

    /// How many shapes `bevy_svg`, which draws a node, makes of `svg`. For an
    /// SVG with no `<text>` that is the same on every machine.
    fn shapes_on_a_node(svg: &[u8]) -> usize {
        Svg::from_bytes(svg, Path::new("icon.svg"), None::<&Path>)
            .expect("bevy_svg reads it")
            .paths
            .len()
    }

    /// The glyphs each `<text>` of `svg` is set in when the embedded font is
    /// the only one there is. A character the font lacks has glyph 0.
    fn glyphs(svg: &str) -> Vec<(String, u32)> {
        fn collect(group: &usvg::Group, found: &mut Vec<(String, u32)>) {
            for node in group.children() {
                match node {
                    usvg::Node::Group(group) => collect(group, found),
                    usvg::Node::Text(text) => found.extend(
                        text.layouted()
                            .iter()
                            .flat_map(|span| &span.positioned_glyphs)
                            .map(|glyph| (glyph.text.clone(), glyph.id.0)),
                    ),
                    _ => {}
                }
            }
        }

        let tree = SvgParser::new(false)
            .parse(svg.as_bytes())
            .expect("usvg reads it");
        let mut found = Vec::new();
        collect(tree.root(), &mut found);
        found
    }

    /// The letters have to arrive as paths, in the embedded font, whatever
    /// family the icon asks for: `bevy_svg` only has the machine's fonts, and
    /// a machine may have none.
    #[test]
    fn text_is_served_as_paths_whatever_the_family() {
        for font in [
            "",
            r#"font-family="sans-serif""#,
            r#"font-family="monospace""#,
            r#"font-family="serif" font-weight="bold" font-style="italic""#,
            r#"font-family="No Such Font""#,
        ] {
            let svg = format!(
                r##"<svg width="48" height="48" viewBox="0 0 48 48" xmlns="http://www.w3.org/2000/svg">
                    <rect x="6" y="10" width="36" height="28" fill="#052e16"/>
                    <text x="12" y="26" font-size="10" fill="#22c55e" {font}>$_</text>
                </svg>"##
            );
            assert_eq!(
                glyphs(&svg).iter().filter(|(_, glyph)| *glyph != 0).count(),
                2,
                "{font}: both characters are set in the embedded font"
            );
            let served = text_as_paths(svg.as_bytes());
            assert!(
                !String::from_utf8_lossy(&served).contains("<text"),
                "{font}: the text is still text"
            );
            assert_eq!(
                shapes_on_a_node(&served),
                2,
                "{font}: the rectangle and the lettering"
            );
        }
    }

    #[test]
    fn an_svg_without_text_is_served_untouched() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="1" height="1"/></svg>"#;
        assert_eq!(text_as_paths(svg), svg);
    }

    /// Every lettered icon gesso ships, read the way a node reads it. The
    /// embedded font is a subset, so an icon can't use just any character.
    #[test]
    fn a_lettered_icon_keeps_its_letters_on_a_node() {
        let mut icons = Vec::new();
        files(dir(), &mut icons);
        let reader = EmbeddedDirReader::new(vec![dir()]);
        let mut lettered = 0;

        for icon in icons {
            let Some(svg) = icon.contents_utf8().filter(|svg| svg.contains("<text")) else {
                continue;
            };
            lettered += 1;

            let missing: Vec<_> = glyphs(svg)
                .into_iter()
                .filter(|(_, glyph)| *glyph == 0)
                .map(|(character, _)| character)
                .collect();
            assert!(
                missing.is_empty(),
                "{:?} uses {missing:?}, which the embedded font can't draw",
                icon.path()
            );

            let served = bevy::tasks::block_on(async {
                let mut bytes = Vec::new();
                let mut file = reader
                    .read(icon.path())
                    .await
                    .expect("the icon is embedded");
                file.read_to_end(&mut bytes).await.expect("it can be read");
                bytes
            });
            assert!(
                shapes_on_a_node(&served) > shapes_on_a_node(without_text(svg).as_bytes()),
                "{:?} has no letters on a node",
                icon.path()
            );
        }
        assert!(
            lettered > 0,
            "no icon has a <text>: this test checks nothing"
        );
    }
}
