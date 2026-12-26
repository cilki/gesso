//! The network: address ranges, domain names, and what sits in front of
//! services or keeps traffic away from them.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// A network: a LAN, a VLAN, a VPC, a subnet, a VPN.
///
/// Hosts aren't written inside one; link each host to the networks it is on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    /// Names this network in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what is on this network and why it is separate.
    #[serde(default)]
    pub description: String,
    /// The addresses it spans, like `10.0.20.0/24`.
    #[serde(default)]
    pub cidr: String,
    /// Its VLAN tag, if it has one.
    #[serde(default)]
    pub vlan: u16,
    /// The address of its router.
    #[serde(default)]
    pub gateway: String,
}

impl Entity for Network {
    common_fields!();

    fn kind(&self) -> String {
        "Network".to_string()
    }

    fn icon(&self) -> String {
        "network/network.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "CIDR", &self.cidr);
        if self.vlan != 0 {
            rows.push(("VLAN", self.vlan.to_string()));
        }
        detail(&mut rows, "Gateway", &self.gateway);
        rows
    }
}

/// A registered domain name.
///
/// Opening a domain shows its records.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Domain {
    /// Names this domain in link paths. Unique among its siblings.
    /// Usually the domain itself (`example.com`).
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what the domain is used for.
    #[serde(default)]
    pub description: String,
    /// Where it is registered, like `Namecheap`.
    #[serde(default)]
    pub registrar: String,
    /// When the registration runs out, as written (`2027-03-01`).
    #[serde(default)]
    pub expires: String,
    /// The DNS records worth drawing.
    #[serde(default)]
    pub records: Vec<Record>,
}

impl Entity for Domain {
    common_fields!();

    fn kind(&self) -> String {
        "Domain".to_string()
    }

    fn icon(&self) -> String {
        "network/domain.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Registrar", &self.registrar);
        detail(&mut rows, "Expires", &self.expires);
        rows
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.records
            .iter()
            .map(|record| record as &dyn Entity)
            .collect()
    }
}

/// One DNS record of a domain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// Names this record in link paths. Unique within its domain: usually the
    /// name the record is for (`www`, `@`), with something added when a name
    /// has more than one (`@-mx`).
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what the record is for.
    #[serde(default)]
    pub description: String,
    /// The type of record. Defaults to `A`.
    #[serde(default)]
    pub record_type: RecordType,
    /// What the record holds: an address, a name, some text.
    #[serde(default)]
    pub value: String,
    /// How long resolvers may cache it, in seconds.
    #[serde(default)]
    pub ttl: u32,
}

/// The type of a DNS record.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecordType {
    /// An IPv4 address.
    #[default]
    A,
    /// An IPv6 address.
    Aaaa,
    /// Another name this one is an alias for.
    Cname,
    /// A mail server for the domain.
    Mx,
    /// Free text, usually a verification or a mail policy.
    Txt,
    /// A name server for the domain.
    Ns,
    /// Where a service is reached: a host and a port.
    Srv,
    /// Which certificate authorities may issue for the domain.
    Caa,
}

impl RecordType {
    fn label(self) -> &'static str {
        match self {
            RecordType::A => "A",
            RecordType::Aaaa => "AAAA",
            RecordType::Cname => "CNAME",
            RecordType::Mx => "MX",
            RecordType::Txt => "TXT",
            RecordType::Ns => "NS",
            RecordType::Srv => "SRV",
            RecordType::Caa => "CAA",
        }
    }
}

impl Entity for Record {
    common_fields!();

    fn kind(&self) -> String {
        format!("{} record", self.record_type.label())
    }

    fn icon(&self) -> String {
        "network/record.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = vec![("Type", self.record_type.label().to_string())];
        detail(&mut rows, "Value", &self.value);
        if self.ttl != 0 {
            rows.push(("TTL", self.ttl.to_string()));
        }
        rows
    }
}

/// Something that sits in front of services and passes requests on: a load
/// balancer, a reverse proxy, a CDN.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proxy {
    /// Names this proxy in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what it fronts.
    #[serde(default)]
    pub description: String,
    /// What kind of proxy it is, which picks the icon. Defaults to
    /// `LoadBalancer`.
    #[serde(default)]
    pub proxy_kind: ProxyKind,
    /// The software or service it is, like `HAProxy`, `Caddy` or
    /// `Cloudflare`.
    #[serde(default)]
    pub provider: String,
}

/// What kind of proxy a [`Proxy`] is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyKind {
    /// Spreads requests over several copies of a service.
    #[default]
    LoadBalancer,
    /// Routes requests to different services, usually by hostname or path,
    /// and often ends TLS for them.
    ReverseProxy,
    /// Caches content close to the people who ask for it.
    Cdn,
}

impl Entity for Proxy {
    common_fields!();

    fn kind(&self) -> String {
        match self.proxy_kind {
            ProxyKind::LoadBalancer => "Load balancer",
            ProxyKind::ReverseProxy => "Reverse proxy",
            ProxyKind::Cdn => "CDN",
        }
        .to_string()
    }

    fn icon(&self) -> String {
        match self.proxy_kind {
            ProxyKind::LoadBalancer => "network/load-balancer.svg",
            ProxyKind::ReverseProxy => "network/reverse-proxy.svg",
            ProxyKind::Cdn => "network/cdn.svg",
        }
        .to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Provider", &self.provider);
        rows
    }
}

/// Something that decides which traffic gets through: a firewall, a security
/// group, a web application firewall.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Firewall {
    /// Names this firewall in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what it protects.
    #[serde(default)]
    pub description: String,
    /// The software or service, like `nftables`, `OPNsense` or `AWS WAF`.
    #[serde(default)]
    pub engine: String,
    /// The rules worth knowing about, in words (`443 from anywhere`).
    #[serde(default)]
    pub rules: Vec<String>,
}

impl Entity for Firewall {
    common_fields!();

    fn kind(&self) -> String {
        "Firewall".to_string()
    }

    fn icon(&self) -> String {
        "network/firewall.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Engine", &self.engine);
        detail(&mut rows, "Rules", &self.rules.join(", "));
        rows
    }
}
