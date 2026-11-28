//! Orchestration: clusters and what they schedule.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// A Kubernetes cluster, or anything else that schedules workloads onto
/// machines for you (Nomad, Docker Swarm).
///
/// Opening a cluster shows its namespaces.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cluster {
    /// Names this cluster in link paths. Unique among the top-level elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what runs on this cluster.
    #[serde(default)]
    pub description: String,
    /// What the cluster is, like `k3s`, `EKS` or `Nomad`.
    #[serde(default)]
    pub distribution: String,
    /// The version it runs, as written (`1.31`).
    #[serde(default)]
    pub version: String,
    /// Its namespaces, each holding the workloads of one team or application.
    #[serde(default)]
    pub namespaces: Vec<Namespace>,
}

impl Entity for Cluster {
    common_fields!();

    fn kind(&self) -> String {
        "Cluster".to_string()
    }

    fn icon(&self) -> String {
        "orchestration/cluster.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Distribution", &self.distribution);
        detail(&mut rows, "Version", &self.version);
        rows
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.namespaces
            .iter()
            .map(|namespace| namespace as &dyn Entity)
            .collect()
    }
}

/// A namespace of a cluster.
///
/// Opening a namespace shows its workloads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Namespace {
    /// Names this namespace in link paths. Unique within its cluster.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about whose workloads these are.
    #[serde(default)]
    pub description: String,
    /// The workloads scheduled in it.
    #[serde(default)]
    pub workloads: Vec<Workload>,
}

impl Entity for Namespace {
    common_fields!();

    fn kind(&self) -> String {
        "Namespace".to_string()
    }

    fn icon(&self) -> String {
        "orchestration/namespace.svg".to_string()
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.workloads
            .iter()
            .map(|workload| workload as &dyn Entity)
            .collect()
    }
}

/// Something a cluster runs: a deployment, a stateful set, a job.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workload {
    /// Names this workload in link paths. Unique within its namespace.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this workload does.
    #[serde(default)]
    pub description: String,
    /// How the cluster runs it, which picks the icon. Defaults to
    /// `Deployment`.
    #[serde(default)]
    pub workload_kind: WorkloadKind,
    /// The image it runs, like `ghcr.io/example/api:1.4`.
    #[serde(default)]
    pub image: String,
    /// How many copies run at once.
    #[serde(default)]
    pub replicas: u16,
    /// When a `CronJob` runs, as a cron expression (`0 3 * * *`).
    #[serde(default)]
    pub schedule: String,
}

/// How a cluster runs a [`Workload`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkloadKind {
    /// Interchangeable copies, kept running.
    #[default]
    Deployment,
    /// Copies with an identity and storage of their own each, kept running.
    StatefulSet,
    /// One copy on every machine of the cluster.
    DaemonSet,
    /// Runs once, to completion.
    Job,
    /// Runs to completion on a `schedule`.
    CronJob,
}

impl WorkloadKind {
    fn label(self) -> &'static str {
        match self {
            WorkloadKind::Deployment => "Deployment",
            WorkloadKind::StatefulSet => "StatefulSet",
            WorkloadKind::DaemonSet => "DaemonSet",
            WorkloadKind::Job => "Job",
            WorkloadKind::CronJob => "CronJob",
        }
    }
}

impl Entity for Workload {
    common_fields!();

    fn kind(&self) -> String {
        self.workload_kind.label().to_string()
    }

    fn icon(&self) -> String {
        match self.workload_kind {
            WorkloadKind::Job | WorkloadKind::CronJob => "orchestration/job.svg",
            _ => "orchestration/workload.svg",
        }
        .to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Image", &self.image);
        if self.replicas != 0 {
            rows.push(("Replicas", self.replicas.to_string()));
        }
        detail(&mut rows, "Schedule", &self.schedule);
        rows
    }
}
