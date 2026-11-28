//! The fallback for anything without a type of its own.

use super::{Entity, common_fields};
use serde::{Deserialize, Serialize};

/// Anything there is no dedicated type for yet.
///
/// Opening a generic entity shows its children.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Generic {
    /// Names this entity in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this is.
    #[serde(default)]
    pub description: String,
    /// What kind of thing this is, in a word or two (`Load balancer`).
    #[serde(default)]
    pub kind: String,
    /// Path of the icon to draw it with, like `protocol/http.svg`. Defaults to
    /// a plain box.
    #[serde(default)]
    pub icon: String,
    /// The entities inside this one.
    #[serde(default)]
    pub children: Vec<Generic>,
}

/// The icon a [`Generic`] entity gets when it doesn't name one.
pub const DEFAULT_ICON: &str = "generic/generic.svg";

impl Entity for Generic {
    common_fields!();

    fn kind(&self) -> String {
        if self.kind.is_empty() {
            "Generic".to_string()
        } else {
            self.kind.clone()
        }
    }

    fn icon(&self) -> String {
        if self.icon.is_empty() {
            DEFAULT_ICON.to_string()
        } else {
            self.icon.clone()
        }
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.children
            .iter()
            .map(|child| child as &dyn Entity)
            .collect()
    }
}
