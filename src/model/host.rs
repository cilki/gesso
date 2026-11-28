//! Hosts: the machines of an estate.

use super::guest::Guest;
use super::service::Service;
use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// A machine: a server, a workstation, a phone.
///
/// Opening a host shows the services it runs and its guests: the virtual
/// machines and containers it runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    /// Names this host in link paths. Unique among the top-level elements.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this host is for.
    #[serde(default)]
    pub description: String,
    /// The operating system, which picks the icon.
    #[serde(default)]
    pub os: Os,
    /// The kind of device, which picks the icon when the operating system
    /// doesn't have one.
    #[serde(default)]
    pub class: DeviceClass,
    /// Where the host is reached: a hostname or an IP address.
    #[serde(default)]
    pub address: String,
    /// The services this host runs, one per protocol it speaks.
    #[serde(default)]
    pub services: Vec<Service>,
    /// The virtual machines and containers this host runs.
    #[serde(default)]
    pub guests: Vec<Guest>,
}

/// An operating system.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Os {
    /// Not known, or not worth saying.
    #[default]
    Unknown,
    /// A Linux distribution without an icon of its own.
    Linux,
    Android,
    ArchLinux,
    NixOS,
    Suse,
    Windows,
    MacOS,
}

impl Os {
    /// The name shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Os::Unknown => "",
            Os::Linux => "Linux",
            Os::Android => "Android",
            Os::ArchLinux => "Arch Linux",
            Os::NixOS => "NixOS",
            Os::Suse => "SUSE",
            Os::Windows => "Windows",
            Os::MacOS => "macOS",
        }
    }

    /// This system's icon, if it has one of its own.
    fn icon(self) -> Option<&'static str> {
        match self {
            Os::Unknown | Os::Linux => None,
            Os::Android => Some("os/Android.svg"),
            Os::ArchLinux => Some("os/Arch Linux.svg"),
            Os::NixOS => Some("os/NixOS.svg"),
            Os::Suse => Some("os/SUSE Linux Enterprise Server.svg"),
            Os::Windows => Some("os/Windows.svg"),
            Os::MacOS => Some("os/macOS.svg"),
        }
    }
}

/// What kind of device a host is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceClass {
    /// Something in a rack or a cloud. Also the class of anything else.
    #[default]
    Server,
    /// A workstation or a laptop.
    Desktop,
    /// A phone or a tablet.
    Mobile,
}

impl DeviceClass {
    fn label(self) -> &'static str {
        match self {
            DeviceClass::Server => "Server",
            DeviceClass::Desktop => "Desktop",
            DeviceClass::Mobile => "Mobile",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            DeviceClass::Server => "device/server.svg",
            DeviceClass::Desktop => "device/desktop.svg",
            DeviceClass::Mobile => "device/mobile.svg",
        }
    }
}

impl Entity for Host {
    common_fields!();

    fn kind(&self) -> String {
        "Host".to_string()
    }

    fn icon(&self) -> String {
        self.os.icon().unwrap_or(self.class.icon()).to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Address", &self.address);
        detail(&mut rows, "System", self.os.label());
        detail(&mut rows, "Class", self.class.label());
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

#[cfg(test)]
mod test_host {
    use super::*;

    #[test]
    fn a_host_is_drawn_as_its_system_when_that_has_an_icon() {
        let host = Host {
            os: Os::NixOS,
            class: DeviceClass::Desktop,
            ..Default::default()
        };
        assert_eq!(host.icon(), "os/NixOS.svg");
    }

    #[test]
    fn a_host_is_drawn_as_its_class_otherwise() {
        let host = Host {
            os: Os::Linux,
            class: DeviceClass::Mobile,
            ..Default::default()
        };
        assert_eq!(host.icon(), "device/mobile.svg");
        assert_eq!(Host::default().icon(), "device/server.svg");
    }
}
