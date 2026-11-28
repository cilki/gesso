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
    /// A DNS server: a resolver, or the authority for some zones.
    Dns(Dns),
    /// A mail server accepting mail over SMTP.
    Smtp(Smtp),
    /// A mailbox server reached over IMAP.
    Imap(Imap),
    /// An MQTT broker.
    Mqtt(Mqtt),
    /// A WireGuard VPN endpoint.
    Wireguard(Wireguard),
    /// An LDAP directory.
    Ldap(Ldap),
    /// An NTP time server.
    Ntp(Ntp),
    /// A PostgreSQL server.
    Postgres(Postgres),
    /// A Redis server.
    Redis(Redis),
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
            Service::Dns(service) => service,
            Service::Smtp(service) => service,
            Service::Imap(service) => service,
            Service::Mqtt(service) => service,
            Service::Wireguard(service) => service,
            Service::Ldap(service) => service,
            Service::Ntp(service) => service,
            Service::Postgres(service) => service,
            Service::Redis(service) => service,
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
    |service, rows| tls(rows, service.tls)
);

/// Pushes the row saying whether a service speaks TLS.
fn tls(rows: &mut Vec<(&'static str, String)>, tls: bool) {
    rows.push(("TLS", if tls { "yes" } else { "no" }.to_string()));
}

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

/// A DNS server: a resolver, or the authority for some zones.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dns {
    /// Names this service in link paths. Defaults to `dns`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what this server answers for.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 53.
    #[serde(default)]
    pub port: u16,
    /// The zones it is the authority for, like `home.arpa`. Empty for a
    /// resolver that only forwards.
    #[serde(default)]
    pub zones: Vec<String>,
}

protocol!(Dns, "DNS", "dns", |_| 53, |service, rows| detail(
    rows,
    "Zones",
    &service.zones.join(", ")
));

/// A mail server accepting mail over SMTP.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Smtp {
    /// Names this service in link paths. Defaults to `smtp`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about whose mail goes through here.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 25, or 465 with `tls`.
    #[serde(default)]
    pub port: u16,
    /// Whether connections start out encrypted (SMTPS), rather than
    /// upgrading with STARTTLS or not at all.
    #[serde(default)]
    pub tls: bool,
}

protocol!(
    Smtp,
    "SMTP",
    "smtp",
    |service| if service.tls { 465 } else { 25 },
    |service, rows| tls(rows, service.tls)
);

/// A mailbox server reached over IMAP.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Imap {
    /// Names this service in link paths. Defaults to `imap`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about whose mailboxes these are.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 143, or 993 with `tls`.
    #[serde(default)]
    pub port: u16,
    /// Whether connections start out encrypted (IMAPS).
    #[serde(default)]
    pub tls: bool,
}

protocol!(
    Imap,
    "IMAP",
    "imap",
    |service| if service.tls { 993 } else { 143 },
    |service, rows| tls(rows, service.tls)
);

/// An MQTT broker.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mqtt {
    /// Names this service in link paths. Defaults to `mqtt`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what publishes and subscribes here.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 1883, or 8883 with `tls`.
    #[serde(default)]
    pub port: u16,
    /// Whether it is served over TLS.
    #[serde(default)]
    pub tls: bool,
    /// The topics worth knowing about, like `sensors/#`.
    #[serde(default)]
    pub topics: Vec<String>,
}

protocol!(
    Mqtt,
    "MQTT",
    "mqtt",
    |service| if service.tls { 8883 } else { 1883 },
    |service, rows| {
        tls(rows, service.tls);
        detail(rows, "Topics", &service.topics.join(", "));
    }
);

/// A WireGuard VPN endpoint.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wireguard {
    /// Names this service in link paths. Defaults to `wireguard`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about who connects through this tunnel.
    #[serde(default)]
    pub description: String,
    /// The UDP port it listens on. Defaults to 51820.
    #[serde(default)]
    pub port: u16,
    /// The peers it accepts, by name.
    #[serde(default)]
    pub peers: Vec<String>,
}

protocol!(
    Wireguard,
    "WireGuard",
    "wireguard",
    |_| 51820,
    |service, rows| detail(rows, "Peers", &service.peers.join(", "))
);

/// An LDAP directory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ldap {
    /// Names this service in link paths. Defaults to `ldap`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about who signs in against this directory.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 389, or 636 with `tls`.
    #[serde(default)]
    pub port: u16,
    /// Whether connections start out encrypted (LDAPS).
    #[serde(default)]
    pub tls: bool,
    /// The base of the directory tree, like `dc=home,dc=arpa`.
    #[serde(default)]
    pub base_dn: String,
}

protocol!(
    Ldap,
    "LDAP",
    "ldap",
    |service| if service.tls { 636 } else { 389 },
    |service, rows| {
        tls(rows, service.tls);
        detail(rows, "Base DN", &service.base_dn);
    }
);

/// An NTP time server.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ntp {
    /// Names this service in link paths. Defaults to `ntp`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about who keeps time by this server.
    #[serde(default)]
    pub description: String,
    /// The UDP port it listens on. Defaults to 123.
    #[serde(default)]
    pub port: u16,
}

protocol!(Ntp, "NTP", "ntp", |_| 123, |_, _| {});

/// A PostgreSQL server.
///
/// This is the server as a host runs it. A database the code uses, wherever
/// it runs, is a top-level `Database`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Postgres {
    /// Names this service in link paths. Defaults to `postgres`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is kept here.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 5432.
    #[serde(default)]
    pub port: u16,
    /// The databases it holds, by name.
    #[serde(default)]
    pub databases: Vec<String>,
}

protocol!(
    Postgres,
    "PostgreSQL",
    "postgres",
    |_| 5432,
    |service, rows| detail(rows, "Databases", &service.databases.join(", "))
);

/// A Redis server.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Redis {
    /// Names this service in link paths. Defaults to `redis`.
    #[serde(default)]
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is cached or queued here.
    #[serde(default)]
    pub description: String,
    /// The port it listens on. Defaults to 6379.
    #[serde(default)]
    pub port: u16,
}

protocol!(Redis, "Redis", "redis", |_| 6379, |_, _| {});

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
    fn tls_moves_a_service_to_its_protocols_secure_port() {
        let secure = |port: u16, tls_port: u16, service: fn(bool) -> u16| {
            assert_eq!((service(false), service(true)), (port, tls_port));
        };
        secure(25, 465, |tls| {
            Smtp {
                tls,
                ..Default::default()
            }
            .effective_port()
        });
        secure(143, 993, |tls| {
            Imap {
                tls,
                ..Default::default()
            }
            .effective_port()
        });
        secure(1883, 8883, |tls| {
            Mqtt {
                tls,
                ..Default::default()
            }
            .effective_port()
        });
        secure(389, 636, |tls| {
            Ldap {
                tls,
                ..Default::default()
            }
            .effective_port()
        });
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
