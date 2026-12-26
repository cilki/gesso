//! Organization: the people behind an estate, and what they pay for.

use super::{Entity, common_fields, detail};
use serde::{Deserialize, Serialize};

/// A group of people who look after something together.
///
/// Opening a team shows its members.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Team {
    /// Names this team in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what the team is responsible for.
    #[serde(default)]
    pub description: String,
    /// Where to reach the team: an address, a chat channel.
    #[serde(default)]
    pub contact: String,
    /// The people in it.
    #[serde(default)]
    pub members: Vec<Person>,
}

impl Entity for Team {
    common_fields!();

    fn kind(&self) -> String {
        "Team".to_string()
    }

    fn icon(&self) -> String {
        "organization/team.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Contact", &self.contact);
        rows
    }

    fn children(&self) -> Vec<&dyn Entity> {
        self.members
            .iter()
            .map(|member| member as &dyn Entity)
            .collect()
    }
}

/// Someone who runs, owns or uses part of the estate.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Person {
    /// Names this person in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what they look after.
    #[serde(default)]
    pub description: String,
    /// What they do, in a word or two (`Administrator`).
    #[serde(default)]
    pub role: String,
    /// Where to reach them: an address, a chat handle.
    #[serde(default)]
    pub contact: String,
}

impl Entity for Person {
    common_fields!();

    fn kind(&self) -> String {
        "Person".to_string()
    }

    fn icon(&self) -> String {
        "organization/person.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Role", &self.role);
        detail(&mut rows, "Contact", &self.contact);
        rows
    }
}

/// Something paid for again and again: a SaaS plan, a software license, a
/// support contract.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subscription {
    /// Names this subscription in link paths. Unique among its siblings.
    pub id: String,
    /// The name shown under the node. Defaults to the id.
    #[serde(default)]
    pub name: String,
    /// A sentence or two about what it is for and who relies on it.
    #[serde(default)]
    pub description: String,
    /// Who is paid, like `GitHub`.
    #[serde(default)]
    pub vendor: String,
    /// What is bought, like `Team, 12 seats`.
    #[serde(default)]
    pub plan: String,
    /// What it costs, as written (`$48/month`).
    #[serde(default)]
    pub cost: String,
    /// When it next renews or runs out, as written (`2027-03-01`).
    #[serde(default)]
    pub renews: String,
}

impl Entity for Subscription {
    common_fields!();

    fn kind(&self) -> String {
        "Subscription".to_string()
    }

    fn icon(&self) -> String {
        "organization/subscription.svg".to_string()
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        let mut rows = Vec::new();
        detail(&mut rows, "Vendor", &self.vendor);
        detail(&mut rows, "Plan", &self.plan);
        detail(&mut rows, "Cost", &self.cost);
        detail(&mut rows, "Renews", &self.renews);
        rows
    }
}
