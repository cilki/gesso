//! A few nodes, two links and a terrain, with nothing but gesso and Bevy.
//!
//! Drag nodes around, pan with the mouse or arrow keys, zoom with the wheel,
//! and click a node to expand its panel.
//!
//! gesso draws whatever is in the world, so everything here is data: the nodes
//! and links spawned at startup, and the [`ActiveNodePanel`] that says what a
//! node's panel shows.

use bevy::asset::AssetApp;
use bevy::asset::io::{AssetSourceBuilder, AssetSourceId};
use bevy::prelude::*;
use gesso::GessoPlugins;
use gesso::assets::EmbeddedDirReader;
use gesso::link::Link;
use gesso::node::{NodeId, NodeIdentity, spawn_node};
use gesso::node_panel::ActiveNodePanel;
use gesso::terrain::TerrainMember;
use gesso::ui::node_panel::{NodePanel, PanelCtx};
use gesso::ui::theme::Role;
use gesso::ui::widgets::text;
use std::sync::Arc;

fn main() {
    let mut app = App::new();

    // Serve gesso's embedded icons as the default asset source. Must be
    // registered before `AssetPlugin` (part of `DefaultPlugins`) is built.
    app.register_asset_source(
        AssetSourceId::Default,
        AssetSourceBuilder::new(|| Box::new(EmbeddedDirReader::new(vec![gesso::assets::dir()]))),
    );

    app.add_plugins(DefaultPlugins)
        .add_plugins(GessoPlugins)
        .insert_resource(ActiveNodePanel {
            key: "estate".to_string(),
            panel: Some(Arc::new(EstatePanel)),
            fallback_icon: Some(Arc::new(|_| "device/server.svg".to_string())),
        })
        .add_systems(Startup, spawn_estate)
        .run();
}

fn spawn_estate(mut commands: Commands, asset_server: Res<AssetServer>) {
    let datacenter = TerrainMember {
        segments: vec![("example.com".to_string(), "example.com".to_string())],
    };

    let web = NodeId(1);
    let database = NodeId(2);
    let laptop = NodeId(3);

    spawn_node(
        &asset_server,
        &mut commands,
        web,
        "os/NixOS.svg",
        Some(Vec3::new(-150.0, 0.0, 0.0)),
        (NodeIdentity("web".to_string()), datacenter.clone()),
    );
    spawn_node(
        &asset_server,
        &mut commands,
        database,
        "os/Arch Linux.svg",
        Some(Vec3::new(150.0, 0.0, 0.0)),
        (NodeIdentity("database".to_string()), datacenter),
    );
    spawn_node(
        &asset_server,
        &mut commands,
        laptop,
        "os/macOS.svg",
        Some(Vec3::new(0.0, 350.0, 0.0)),
        NodeIdentity("laptop".to_string()),
    );

    let color = Color::srgb(0.6, 0.6, 0.6);
    commands.spawn(Link {
        from: web,
        to: database,
        color,
    });
    commands.spawn(Link {
        from: laptop,
        to: web,
        color,
    });
}

/// What an expanded node panel shows under the node's name.
struct EstatePanel;

impl NodePanel for EstatePanel {
    fn build_detail(&self, ctx: &mut PanelCtx) {
        let theme = ctx.theme;
        let line = match ctx.target.node {
            Some(NodeId(id)) => format!("Node {id}"),
            None => "No id".to_string(),
        };
        let line = text(theme, line, theme.metrics.font_md, Role::TextMuted);
        ctx.children(|body| {
            body.spawn(line);
        });
    }
}
