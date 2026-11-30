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

use bevy::asset::io::{AssetReader, AssetReaderError, PathStream, Reader, VecReader};
use include_dir::{Dir, File, include_dir};
use std::path::Path;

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

/// A bevy [`AssetReader`] backed by one or more compile-time-embedded [`Dir`]s.
/// Sources are searched in order, so earlier dirs shadow later ones.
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

    fn files(dir: &'static Dir<'static>, found: &mut Vec<&'static File<'static>>) {
        found.extend(dir.files());
        for inner in dir.dirs() {
            files(inner, found);
        }
    }

    /// A node is drawn by `bevy_svg`, whose parser is given no fonts, so a
    /// `<text>` is dropped from it without an error: the SSH icon showed an
    /// empty terminal. The panel's icon, drawn by resvg with the system fonts,
    /// still has the text, which hides the difference. Letters on an icon have
    /// to be drawn as paths.
    #[test]
    fn no_icon_has_a_text_element() {
        let mut icons = Vec::new();
        files(dir(), &mut icons);
        assert!(!icons.is_empty());

        let with_text: Vec<_> = icons
            .iter()
            .filter(|file| file.contents_utf8().is_some_and(|svg| svg.contains("<text")))
            .map(|file| file.path())
            .collect();
        assert!(with_text.is_empty(), "icons with a <text>: {with_text:?}");
    }
}
