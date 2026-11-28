//! Security: certificates and the secrets an estate keeps.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// A TLS certificate.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Certificate {
    /// Names this certificate in link paths. Unique among the top-level
    /// elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what it secures and how it is renewed.
    #[serde(default)]
    pub description: String,
    /// Who issued it, like `Let's Encrypt` or the name of a private CA.
    #[serde(default)]
    pub issuer: String,
    /// The names it is valid for, like `example.com` and `*.example.com`.
    #[serde(default)]
    pub subjects: Vec<String>,
    /// When it runs out, as written (`2027-01-15`).
    #[serde(default)]
    pub expires: String,
}

impl Entity for Certificate {
    common_fields!();

    fn kind(&self) -> String {
        "Certificate".to_string()
    }

    fn icon(&self) -> String {
        "security/certificate.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Issuer", &self.issuer);
        detail(&mut rows, "Subjects", &self.subjects.join(", "));
        detail(&mut rows, "Expires", &self.expires);
        rows
    }
}

/// A store of secrets: passwords, API keys, signing keys.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vault {
    /// Names this vault in link paths. Unique among the top-level elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about whose secrets are kept here.
    #[serde(default)]
    pub description: String,
    /// The software or service, like `HashiCorp Vault`, `AWS Secrets Manager`
    /// or `sops`.
    #[serde(default)]
    pub engine: String,
    /// The names of the secrets worth knowing about. Never the secrets
    /// themselves.
    #[serde(default)]
    pub secrets: Vec<String>,
}

impl Entity for Vault {
    common_fields!();

    fn kind(&self) -> String {
        "Vault".to_string()
    }

    fn icon(&self) -> String {
        "security/vault.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Engine", &self.engine);
        detail(&mut rows, "Secrets", &self.secrets.join(", "));
        rows
    }
}
