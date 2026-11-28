//! Accounts: identities on services.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// An account on some service.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    /// Names this account in link paths. Unique among the top-level elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this account is used for.
    #[serde(default)]
    pub description: String,
    /// The service the account is on, by its domain (`github.com`).
    #[serde(default)]
    pub service: String,
    /// The name the account signs in with.
    #[serde(default)]
    pub username: String,
}

impl Entity for Account {
    common_fields!();

    fn kind(&self) -> String {
        "Account".to_string()
    }

    fn icon(&self) -> String {
        "account/account.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Service", &self.service);
        detail(&mut rows, "Username", &self.username);
        rows
    }
}
