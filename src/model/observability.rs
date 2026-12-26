//! Observability: what watches the rest of the estate.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// Something that watches the estate: a metrics server, a log store, an uptime
/// check.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Monitor {
    /// Names this monitor in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what it watches and who hears about it.
    #[serde(default)]
    pub description: String,
    /// What it watches with. Defaults to `Metrics`.
    #[serde(default)]
    pub monitor_kind: MonitorKind,
    /// The software or service, like `Prometheus`, `Loki` or `Datadog`.
    #[serde(default)]
    pub engine: String,
    /// Where its dashboard is.
    #[serde(default)]
    pub url: String,
}

impl Entity for Monitor {
    common_fields!();

    fn kind(&self) -> String {
        self.monitor_kind.label().to_string()
    }

    fn icon(&self) -> String {
        "observability/monitor.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Engine", &self.engine);
        detail(&mut rows, "URL", &self.url);
        rows
    }
}

/// What a [`Monitor`] watches with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MonitorKind {
    /// Numbers over time.
    #[default]
    Metrics,
    /// What programs write as they run.
    Logs,
    /// The path of single requests through several services.
    Traces,
    /// Crashes and exceptions, grouped.
    Errors,
    /// Whether something still answers.
    Uptime,
    /// Decides who is told, and tells them.
    Alerts,
}

impl MonitorKind {
    fn label(self) -> &'static str {
        match self {
            MonitorKind::Metrics => "Metrics",
            MonitorKind::Logs => "Logs",
            MonitorKind::Traces => "Traces",
            MonitorKind::Errors => "Error tracking",
            MonitorKind::Uptime => "Uptime check",
            MonitorKind::Alerts => "Alerting",
        }
    }
}
