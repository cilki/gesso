//! Clouds: accounts with a provider, and the resources in them.

use super::generic::Generic;
use super::guest::Vm;
use super::network::{Domain, Firewall, Network, Proxy};
use super::observability::Monitor;
use super::orchestration::Cluster;
use super::security::{Certificate, IdentityProvider, Key, Vault};
use super::software::{Bucket, Cache, Database, Function, Pipeline, Queue, Registry};
use super::storage::{Backup, Volume};
use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// An account with a cloud provider: an AWS account, a Google Cloud project, an
/// Azure subscription.
///
/// Opening a cloud shows the resources in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cloud {
    /// Names this cloud in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is kept in this account and why.
    #[serde(default)]
    pub description: String,
    /// Whose cloud it is, like `AWS`, `Google Cloud` or `Hetzner`.
    #[serde(default)]
    pub provider: String,
    /// What the provider calls the account: its number, project id or
    /// subscription.
    #[serde(default)]
    pub account: String,
    /// Where its resources are, like `eu-central-1`.
    #[serde(default)]
    pub region: String,
    /// The resources in it.
    #[serde(default)]
    pub resources: Vec<Resource>,
}

impl Entity for Cloud {
    common_fields!();

    fn kind(&self) -> String {
        "Cloud".to_string()
    }

    fn icon(&self) -> String {
        "cloud/cloud.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Provider", &self.provider);
        detail(&mut rows, "Account", &self.account);
        detail(&mut rows, "Region", &self.region);
        rows
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.resources.iter().map(Resource::entity).collect()
    }
}

/// Something in a [`Cloud`].
///
/// Each is written as it would be at the top level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Resource {
    /// A virtual machine, like an EC2 instance.
    Vm(Vm),
    /// A function run on demand by a platform, like a Lambda.
    Function(Function),
    /// A cluster that schedules workloads, like EKS or GKE.
    Cluster(Cluster),
    /// A database.
    Database(Database),
    /// A cache, like Redis or Memcached.
    Cache(Cache),
    /// An object storage bucket.
    Bucket(Bucket),
    /// A message queue or topic.
    Queue(Queue),
    /// A disk, a file system or a share.
    Volume(Volume),
    /// A backup job.
    Backup(Backup),
    /// A registry of container images or packages.
    Registry(Registry),
    /// A CI/CD pipeline.
    Pipeline(Pipeline),
    /// A network: a VPC, a subnet.
    Network(Network),
    /// A firewall, or a security group.
    Firewall(Firewall),
    /// A load balancer, a reverse proxy or a CDN.
    Proxy(Proxy),
    /// A domain name or hosted zone, and its DNS records.
    Domain(Domain),
    /// A TLS certificate.
    Certificate(Certificate),
    /// A store of secrets.
    Vault(Vault),
    /// A cryptographic key or an API key.
    Key(Key),
    /// Where people and programs sign in.
    IdentityProvider(IdentityProvider),
    /// Something that watches: metrics, logs, alerts.
    Monitor(Monitor),
    /// Anything there is no dedicated type for yet.
    Generic(Generic),
}

impl Resource {
    /// The resource as an entity, whichever kind it is.
    pub fn entity(&self) -> &dyn Entity {
        match self {
            Resource::Vm(resource) => resource,
            Resource::Function(resource) => resource,
            Resource::Cluster(resource) => resource,
            Resource::Database(resource) => resource,
            Resource::Cache(resource) => resource,
            Resource::Bucket(resource) => resource,
            Resource::Queue(resource) => resource,
            Resource::Volume(resource) => resource,
            Resource::Backup(resource) => resource,
            Resource::Registry(resource) => resource,
            Resource::Pipeline(resource) => resource,
            Resource::Network(resource) => resource,
            Resource::Firewall(resource) => resource,
            Resource::Proxy(resource) => resource,
            Resource::Domain(resource) => resource,
            Resource::Certificate(resource) => resource,
            Resource::Vault(resource) => resource,
            Resource::Key(resource) => resource,
            Resource::IdentityProvider(resource) => resource,
            Resource::Monitor(resource) => resource,
            Resource::Generic(resource) => resource,
        }
    }
}
