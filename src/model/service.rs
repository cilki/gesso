//! Services: the protocols a host speaks.
//!
//! Each protocol is a struct of its own so it can carry what is particular to
//! it. They share three fields (`id`, `name`, `description`) and most have a
//! `port`, which can be left out when the service listens where the protocol
//! usually does.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// A service a host runs, named by the protocol it speaks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Service {
    /// A web server or an HTTP API.
    Http(Http),
    /// Remote shell access.
    Ssh(Ssh),
    /// Windows remote desktop.
    Rdp(Rdp),
    /// VNC remote desktop.
    Vnc(Vnc),
    /// Windows file sharing.
    Smb(Smb),
    /// NFS file sharing.
    Nfs(Nfs),
    /// A Docker daemon's API.
    Docker(Docker),
    /// A libvirt daemon managing virtual machines.
    Libvirt(Libvirt),
    /// SNMP monitoring.
    Snmp(Snmp),
    /// A baseboard management controller.
    Ipmi(Ipmi),
    /// A video stream, usually a camera's.
    Rtsp(Rtsp),
    /// An ONVIF camera's control interface.
    Onvif(Onvif),
    /// A UPS monitored over Network UPS Tools.
    Ups(Ups),
    /// Wake-on-LAN.
    Wol(Wol),
}

impl Service {
    /// The service as an entity, whichever protocol it is.
    pub fn entity(&self) -> &dyn Entity {
        match self {
            Service::Http(service) => service,
            Service::Ssh(service) => service,
            Service::Rdp(service) => service,
            Service::Vnc(service) => service,
            Service::Smb(service) => service,
            Service::Nfs(service) => service,
            Service::Docker(service) => service,
            Service::Libvirt(service) => service,
            Service::Snmp(service) => service,
            Service::Ipmi(service) => service,
            Service::Rtsp(service) => service,
            Service::Onvif(service) => service,
            Service::Ups(service) => service,
            Service::Wol(service) => service,
        }
    }
}

/// Implements [`Entity`] for a protocol struct: its kind, the id it gets when
/// none is written (which is also its icon's name), the port it usually
/// listens on, and any rows it adds to the panel beyond the port.
macro_rules! protocol {
    ($type:ident, $kind:literal, $id:literal, $usual_port:expr, $extras:expr) => {
        impl $type {
            /// The port this service listens on: the one written, or the
            /// protocol's usual one.
            pub fn effective_port(&self) -> u16 {
                let usual_port: fn(&$type) -> u16 = $usual_port;
                if self.port != 0 {
                    self.port
                } else {
                    usual_port(self)
                }
            }
        }

        impl Entity for $type {
            common_fields!();

            fn kind(&self) -> String {
                $kind.to_string()
            }

            fn default_id(&self) -> &'static str {
                $id
            }

            fn icon(&self) -> String {
                concat!("protocol/", $id, ".svg").to_string()
            }

            fn details(&self) -> Vec<(&'static str, String)> {
                let extras: fn(&$type, &mut Vec<(&'static str, String)>) = $extras;
                let mut rows = vec![("Port", self.effective_port().to_string())];
                extras(self, &mut rows);
                rows
            }
        }
    };
}

/// A web server or an HTTP API.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Http {
    /// Names this service in link paths. Defaults to `http`; needed when a
    /// host has more than one.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is served here.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 80, or 443 with `tls`.
    #[serde(default)]
    pub port: u16,
    /// Whether it is served over TLS (HTTPS).
    #[serde(default)]
    pub tls: bool,
}

protocol!(
    Http,
    "HTTP",
    "http",
    |service| if service.tls { 443 } else { 80 },
    |service, rows| rows.push(("TLS", if service.tls { "yes" } else { "no" }.to_string()))
);

/// Remote shell access.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ssh {
    /// Names this service in link paths. Defaults to `ssh`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this access is for.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 22.
    #[serde(default)]
    pub port: u16,
}

protocol!(Ssh, "SSH", "ssh", |_| 22, |_, _| {});

/// Windows remote desktop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rdp {
    /// Names this service in link paths. Defaults to `rdp`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this desktop is for.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 3389.
    #[serde(default)]
    pub port: u16,
}

protocol!(Rdp, "RDP", "rdp", |_| 3389, |_, _| {});

/// VNC remote desktop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vnc {
    /// Names this service in link paths. Defaults to `vnc`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this desktop is for.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 5900.
    #[serde(default)]
    pub port: u16,
}

protocol!(Vnc, "VNC", "vnc", |_| 5900, |_, _| {});

/// Windows file sharing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Smb {
    /// Names this service in link paths. Defaults to `smb`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is shared here.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 445.
    #[serde(default)]
    pub port: u16,
    /// The names of the shares it offers.
    #[serde(default)]
    pub shares: Vec<String>,
}

protocol!(Smb, "SMB", "smb", |_| 445, |service, rows| detail(
    rows,
    "Shares",
    &service.shares.join(", ")
));

/// NFS file sharing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Nfs {
    /// Names this service in link paths. Defaults to `nfs`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is shared here.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 2049.
    #[serde(default)]
    pub port: u16,
    /// The directories it exports.
    #[serde(default)]
    pub exports: Vec<String>,
}

protocol!(Nfs, "NFS", "nfs", |_| 2049, |service, rows| detail(
    rows,
    "Exports",
    &service.exports.join(", ")
));

/// A Docker daemon's API.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Docker {
    /// Names this service in link paths. Defaults to `docker`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what runs on this daemon.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 2376.
    #[serde(default)]
    pub port: u16,
}

protocol!(Docker, "Docker", "docker", |_| 2376, |_, _| {});

/// A libvirt daemon managing virtual machines.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Libvirt {
    /// Names this service in link paths. Defaults to `libvirt`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this hypervisor runs.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 16509.
    #[serde(default)]
    pub port: u16,
}

protocol!(Libvirt, "libvirt", "libvirt", |_| 16509, |_, _| {});

/// SNMP monitoring.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snmp {
    /// Names this service in link paths. Defaults to `snmp`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is monitored here.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 161.
    #[serde(default)]
    pub port: u16,
}

protocol!(Snmp, "SNMP", "snmp", |_| 161, |_, _| {});

/// A baseboard management controller.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ipmi {
    /// Names this service in link paths. Defaults to `ipmi`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this controller manages.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 623.
    #[serde(default)]
    pub port: u16,
}

protocol!(Ipmi, "IPMI", "ipmi", |_| 623, |_, _| {});

/// A video stream, usually a camera's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rtsp {
    /// Names this service in link paths. Defaults to `rtsp`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what the stream shows.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 554.
    #[serde(default)]
    pub port: u16,
}

protocol!(Rtsp, "RTSP", "rtsp", |_| 554, |_, _| {});

/// An ONVIF camera's control interface.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Onvif {
    /// Names this service in link paths. Defaults to `onvif`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about the camera.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 80.
    #[serde(default)]
    pub port: u16,
}

protocol!(Onvif, "ONVIF", "onvif", |_| 80, |_, _| {});

/// A UPS monitored over Network UPS Tools.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ups {
    /// Names this service in link paths. Defaults to `ups`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what the UPS powers.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 3493.
    #[serde(default)]
    pub port: u16,
}

protocol!(Ups, "UPS", "ups", |_| 3493, |_, _| {});

/// Wake-on-LAN.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wol {
    /// Names this service in link paths. Defaults to `wol`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about when this host is woken.
    #[serde(default)]
    pub description: String,
    /// The UDP port the magic packet is sent to. Defaults to 9.
    #[serde(default)]
    pub port: u16,
    /// The hardware address the magic packet names.
    #[serde(default)]
    pub mac: String,
}

protocol!(Wol, "Wake-on-LAN", "wol", |_| 9, |service, rows| detail(
    rows,
    "MAC",
    &service.mac
));

#[cfg(test)]
mod test_service {
    use super::*;

    #[test]
    fn a_service_listens_where_its_protocol_usually_does() {
        assert_eq!(Ssh::default().effective_port(), 22);
        assert_eq!(Http::default().effective_port(), 80);
        assert_eq!(
            Http {
                tls: true,
                ..Default::default()
            }
            .effective_port(),
            443
        );
    }

    #[test]
    fn a_written_port_wins() {
        let http = Http {
            port: 8443,
            tls: true,
            ..Default::default()
        };
        assert_eq!(http.effective_port(), 8443);
        assert_eq!(http.details()[0], ("Port", "8443".to_string()));
    }

    #[test]
    fn a_service_is_named_after_its_protocol_unless_told_otherwise() {
        let service = Service::Smb(Smb::default());
        assert_eq!(service.entity().id(), "");
        assert_eq!(service.entity().default_id(), "smb");
        assert_eq!(service.entity().icon(), "protocol/smb.svg");
    }
}
