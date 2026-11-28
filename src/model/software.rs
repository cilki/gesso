//! Software: repositories, what they're made of, and what they depend on.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// A source code repository.
///
/// Opening a repository shows its components.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    /// Names this repository in link paths. Unique among the top-level
    /// elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what the code in it does.
    #[serde(default)]
    pub description: String,
    /// Where the repository is hosted.
    #[serde(default)]
    pub url: String,
    /// The main parts of the codebase: its crates, packages, services or
    /// modules.
    #[serde(default)]
    pub components: Vec<Component>,
}

impl Entity for Repository {
    common_fields!();

    fn kind(&self) -> String {
        "Repository".to_string()
    }

    fn icon(&self) -> String {
        "software/repository.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "URL", &self.url);
        rows
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.components
            .iter()
            .map(|component| component as &dyn Entity)
            .collect()
    }
}

/// A part of a codebase: a crate, a package, a service, a module.
///
/// Opening a component shows the components it is made of in turn.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    /// Names this component in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this part is responsible for.
    #[serde(default)]
    pub description: String,
    /// Where its source lives, relative to the repository root.
    #[serde(default)]
    pub path: String,
    /// The parts this component is made of.
    #[serde(default)]
    pub components: Vec<Component>,
}

impl Entity for Component {
    common_fields!();

    fn kind(&self) -> String {
        "Component".to_string()
    }

    fn icon(&self) -> String {
        "software/component.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Path", &self.path);
        rows
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.components
            .iter()
            .map(|component| component as &dyn Entity)
            .collect()
    }
}

/// A database.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Database {
    /// Names this database in link paths. Unique among the top-level elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is kept in it.
    #[serde(default)]
    pub description: String,
    /// The database software, like `PostgreSQL` or `SQLite`.
    #[serde(default)]
    pub engine: String,
}

impl Entity for Database {
    common_fields!();

    fn kind(&self) -> String {
        "Database".to_string()
    }

    fn icon(&self) -> String {
        "software/database.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Engine", &self.engine);
        rows
    }
}

/// An object storage bucket.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bucket {
    /// Names this bucket in link paths. Unique among the top-level elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is stored in it.
    #[serde(default)]
    pub description: String,
    /// Who hosts the bucket, like `AWS S3` or `MinIO`.
    #[serde(default)]
    pub provider: String,
}

impl Entity for Bucket {
    common_fields!();

    fn kind(&self) -> String {
        "Bucket".to_string()
    }

    fn icon(&self) -> String {
        "software/bucket.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Provider", &self.provider);
        rows
    }
}

/// A message queue or topic.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Queue {
    /// Names this queue in link paths. Unique among the top-level elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what travels through it.
    #[serde(default)]
    pub description: String,
    /// The queueing software, like `Kafka` or `AWS SQS`.
    #[serde(default)]
    pub engine: String,
}

impl Entity for Queue {
    common_fields!();

    fn kind(&self) -> String {
        "Queue".to_string()
    }

    fn icon(&self) -> String {
        "software/queue.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Engine", &self.engine);
        rows
    }
}

/// A service reached over the network that this estate doesn't run: a payment
/// provider, a mail service, another team's API.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Api {
    /// Names this API in link paths. Unique among the top-level elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what it is called for.
    #[serde(default)]
    pub description: String,
    /// Where the API is reached.
    #[serde(default)]
    pub url: String,
}

impl Entity for Api {
    common_fields!();

    fn kind(&self) -> String {
        "API".to_string()
    }

    fn icon(&self) -> String {
        "software/api.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "URL", &self.url);
        rows
    }
}
