//! Guests: the virtual machines and containers a host runs.

use super::host::Os;
use super::service::Service;
use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// Something a host runs that is a machine of its own, as far as anything
/// talking to it can tell.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Guest {
    /// A virtual machine.
    Vm(Vm),
    /// A container.
    Container(Container),
}

impl Guest {
    /// The guest as an entity, whichever kind it is.
    pub fn entity(&self) -> &dyn Entity {
        match self {
            Guest::Vm(guest) => guest,
            Guest::Container(guest) => guest,
        }
    }
}

/// A virtual machine.
///
/// Opening one shows the services it runs and the guests it runs in turn (the
/// containers in a VM that runs Docker).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vm {
    /// Names this VM in link paths. Unique among what its host runs.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this VM is for.
    #[serde(default)]
    pub description: String,
    /// The operating system it boots.
    #[serde(default)]
    pub os: Os,
    /// Where the VM is reached: a hostname or an IP address.
    #[serde(default)]
    pub address: String,
    /// How many virtual CPUs it is given.
    #[serde(default)]
    pub vcpus: u16,
    /// How much memory it is given, as written (`8 GiB`).
    #[serde(default)]
    pub memory: String,
    /// The services this VM runs.
    #[serde(default)]
    pub services: Vec<Service>,
    /// The VMs and containers this VM runs.
    #[serde(default)]
    pub guests: Vec<Guest>,
}

impl Entity for Vm {
    common_fields!();

    fn kind(&self) -> String {
        "VM".to_string()
    }

    fn icon(&self) -> String {
        "guest/vm.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Address", &self.address);
        detail(&mut rows, "System", self.os.label());
        if self.vcpus != 0 {
            rows.push(("vCPUs", self.vcpus.to_string()));
        }
        detail(&mut rows, "Memory", &self.memory);
        rows
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.services
            .iter()
            .map(Service::entity)
            .chain(self.guests.iter().map(Guest::entity))
            .collect()
    }
}

/// A container.
///
/// Opening one shows the services it serves.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Container {
    /// Names this container in link paths. Unique among what its host runs.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this container is for.
    #[serde(default)]
    pub description: String,
    /// The image it runs, like `nextcloud:29`.
    #[serde(default)]
    pub image: String,
    /// The services it serves, with the ports they are published on.
    #[serde(default)]
    pub services: Vec<Service>,
}

impl Entity for Container {
    common_fields!();

    fn kind(&self) -> String {
        "Container".to_string()
    }

    fn icon(&self) -> String {
        "guest/container.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Image", &self.image);
        rows
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.services.iter().map(Service::entity).collect()
    }
}
