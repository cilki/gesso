//! A 2D graph view of virtual systems, built on Bevy.
//!
//! The view is made of _nodes_ (anything carrying a
//! [`NodeHitbox`](node::NodeHitbox)), _links_ between them ([`link::Link`]) and
//! _terrains_ that group them ([`terrain::TerrainMember`]). This crate only
//! draws: it lays nodes out, lets the user pan, zoom, select and drag, and
//! hosts a panel under each node.
//!
//! An application adds [`GessoPlugins`] alongside Bevy's `DefaultPlugins` and
//! then extends the view through data rather than hooks: it spawns nodes and
//! links, inserts marker components ([`node::Offline`],
//! [`node::NeedsCredentials`], [`node::PanelPinned`]) for the view to render,
//! and fills node panels by keeping [`node_panel::ActiveNodePanel`] current.
//! Every system here is public so an application's own systems can be ordered
//! against it.
//!
//! An application that would rather describe its systems than spawn them adds
//! [`estate::EstatePlugin`] as well and hands it a [`graph::Graph`]: nodes that
//! nest, drawn one depth at a time, with the user opening what they want to
//! look inside. A graph is built directly, or from the typed [`model`] that
//! `.ron` estate files are written in, which is what the `gesso` program does.

use bevy::app::{PluginGroup, PluginGroupBuilder};

pub mod activity;
pub mod assets;
pub mod drag;
pub mod estate;
pub mod estate_layout;
pub mod estate_route;
pub mod find;
pub mod graph;
pub mod input;
pub mod layout;
pub mod link;
pub mod menu;
pub mod minimap;
pub mod model;
pub mod motion;
pub mod node;
pub mod node_effects;
pub mod node_panel;
pub mod terrain;
pub mod terrain_layout;
pub mod ui;
pub mod world;

/// Everything needed for the world view. Add after `DefaultPlugins`; disable
/// or replace individual plugins the same way as with any plugin group.
pub struct GessoPlugins;

impl PluginGroup for GessoPlugins {
    fn build(self) -> PluginGroupBuilder {
        PluginGroupBuilder::start::<Self>()
            .add(world::WorldPlugin)
            .add(ui::UiPlugin)
            .add(node_panel::NodePanelPlugin)
            .add(minimap::MinimapPlugin)
            .add(drag::SelectionPlugin)
            .add(node_effects::NodeEffectsPlugin)
            .add(layout::LayoutPlugin)
            .add(terrain::TerrainPlugin)
            .add(link::LinkPlugin)
            .add(node::NodePlugin)
    }
}
