//! Storage: disks and shares, and the backups of what is on them.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// Storage that is mounted: a disk, a RAID array, a ZFS dataset, a network file
/// system.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    /// Names this volume in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is kept on it.
    #[serde(default)]
    pub description: String,
    /// What provides it, like `ZFS`, `Ceph` or `AWS EBS`.
    #[serde(default)]
    pub engine: String,
    /// How much it holds, as written (`2 TiB`).
    #[serde(default)]
    pub size: String,
}

impl Entity for Volume {
    common_fields!();

    fn kind(&self) -> String {
        "Volume".to_string()
    }

    fn icon(&self) -> String {
        "storage/volume.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Engine", &self.engine);
        detail(&mut rows, "Size", &self.size);
        rows
    }
}

/// A backup job: what copies data somewhere safe, and how often.
///
/// Link it from what it backs up, and to where the copies go.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    /// Names this backup in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what it copies and how to restore it.
    #[serde(default)]
    pub description: String,
    /// What makes the copies, like `restic` or `AWS Backup`.
    #[serde(default)]
    pub engine: String,
    /// When it runs, as written (`daily`, `0 3 * * *`).
    #[serde(default)]
    pub schedule: String,
    /// How long copies are kept, as written (`30 days`).
    #[serde(default)]
    pub retention: String,
}

impl Entity for Backup {
    common_fields!();

    fn kind(&self) -> String {
        "Backup".to_string()
    }

    fn icon(&self) -> String {
        "storage/backup.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Engine", &self.engine);
        detail(&mut rows, "Schedule", &self.schedule);
        detail(&mut rows, "Retention", &self.retention);
        rows
    }
}
