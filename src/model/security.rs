//! Security: certificates, keys, secrets, and where people sign in.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// A TLS certificate.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Certificate {
    /// Names this certificate in link paths. Unique among its siblings.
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
    /// Names this vault in link paths. Unique among its siblings.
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

/// A key that proves who holds it: an SSH key, a signing key, an API key.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    /// Names this key in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what it opens and who holds it.
    #[serde(default)]
    pub description: String,
    /// What kind of key it is. Defaults to `Ssh`.
    #[serde(default)]
    pub key_kind: KeyKind,
    /// What identifies the key without giving it away: its fingerprint or key
    /// id. Never the key itself.
    #[serde(default)]
    pub fingerprint: String,
    /// When it runs out, as written (`2027-01-15`).
    #[serde(default)]
    pub expires: String,
}

impl Entity for Key {
    common_fields!();

    fn kind(&self) -> String {
        self.key_kind.label().to_string()
    }

    fn icon(&self) -> String {
        "security/key.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Fingerprint", &self.fingerprint);
        detail(&mut rows, "Expires", &self.expires);
        rows
    }
}

/// What kind of key a [`Key`] is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyKind {
    /// Signs in over SSH.
    #[default]
    Ssh,
    /// An OpenPGP key, for mail, commits and packages.
    Gpg,
    /// Signs releases, images or tokens.
    Signing,
    /// Encrypts data at rest, like a KMS key.
    Encryption,
    /// Signs a program in to an API.
    Api,
}

impl KeyKind {
    fn label(self) -> &'static str {
        match self {
            KeyKind::Ssh => "SSH key",
            KeyKind::Gpg => "GPG key",
            KeyKind::Signing => "Signing key",
            KeyKind::Encryption => "Encryption key",
            KeyKind::Api => "API key",
        }
    }
}

/// Where people and programs sign in: single sign-on, a user directory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityProvider {
    /// Names this identity provider in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about who signs in with it, and to what.
    #[serde(default)]
    pub description: String,
    /// The software or service, like `Keycloak`, `Okta` or `AWS IAM`.
    #[serde(default)]
    pub engine: String,
    /// Where people sign in.
    #[serde(default)]
    pub url: String,
}

impl Entity for IdentityProvider {
    common_fields!();

    fn kind(&self) -> String {
        "Identity provider".to_string()
    }

    fn icon(&self) -> String {
        "security/identity-provider.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Engine", &self.engine);
        detail(&mut rows, "URL", &self.url);
        rows
    }
}
