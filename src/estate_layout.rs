//! Arranges the nodes of an estate.
//!
//! The force layout in [`crate::layout`] is built for a graph that changes a
//! node at a time under a user who is watching. An estate arrives all at once,
//! is redrawn whenever its file is saved, and may be drawn once and never
//! looked at again (`gesso render`), so it needs an arrangement that is
//! readable at once and stays put. [`EstatePlugin`](crate::estate::EstatePlugin)
//! switches the force layout and the terrain layout off and uses this instead.
//!
//! Nothing here is simulated. [`arrange`] works out where everything goes, as
//! a pure function of the graph and of what is open in it: the same estate is
//! the same picture every time. Each node is then given its place as a
//! [`Slot`], and [`glide_to_slots`] moves it there and leaves it alone.
//!
//! The estate is arranged one level at a time, from the inside out. Whatever is
//! inside the same thing is a group of _siblings_, and each sibling is a
//! rectangle: a cell for a closed node, and for an open composite as much as
//! the terrain around its own arrangement takes up. [`pack`] puts the
//! rectangles of a group on a lattice,
//!
//! - never overlapping,
//! - with linked siblings next to each other, in line where they can be, and
//! - otherwise in the order of the file, in rows, in as small and as
//!   screen-shaped an area as they fit.
//!
//! A link between nodes inside two different things counts as a link between
//! those two things, so what is related ends up close whether or not it is
//! open.
//!
//! A node the user drags is theirs: its slot follows it, so it stays where it
//! is put down, and how far it was moved from where the layout put it is kept
//! in [`Moved`]. Whenever the estate is arranged again (something is opened or
//! closed, or the file changes), every node is put where the layout puts it
//! now, moved by as much as the user moved it and everything it is inside.
//! A composite that was moved and is then opened has its terrain where the
//! node was, and what was moved inside a terrain moves with it.

use crate::drag::Dragging;
use crate::estate::{EstateNode, Presence};
use crate::graph::Graph;
use crate::terrain::{BASE_PADDING, LEVEL_PADDING, enclosing_rim, rim_bounds};
use bevy::math::FloatOrd;
use bevy::prelude::*;
use std::collections::HashMap;

/// The room a closed node is given: its icon in the middle, the card under it,
/// and enough left over for the cards of two neighbors not to touch.
pub const CELL: f32 = 280.0;

/// How many steps of the lattice a cell is across. A finer lattice packs open
/// composites, which come in every size, more tightly; a coarser one keeps
/// more nodes in line with each other.
const CELL_STEPS: i32 = 2;

/// One step of the lattice, in world units.
const STEP: f32 = CELL / CELL_STEPS as f32;

/// The room left clear around a terrain, on each side.
const TERRAIN_MARGIN: f32 = 20.0;

/// The room left above a terrain for its name, which links are kept out of.
pub const TERRAIN_NAME_ROOM: f32 = 36.0;

/// How much wider than tall a group of siblings is allowed to grow, which is
/// roughly the shape of the window it is seen through.
const ASPECT: f32 = 1.6;

/// How many times [`pack`] goes over an arrangement looking for a move that
/// shortens its links. It nearly always runs out of moves first.
const TIDY_ROUNDS: usize = 12;

/// Fraction of the way to its slot a node covers per second, which makes it
/// slow down as it arrives.
const GLIDE_RATE: f32 = 8.0;

/// The slowest a node glides, in world units per second, so that arriving
/// takes a moment rather than forever.
const GLIDE_MIN_SPEED: f32 = 120.0;

/// Where the layout has put a node. [`glide_to_slots`] takes the node there.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Slot(pub Vec2);

/// How far the user has moved each node from where the layout put it, by
/// path. A move is relative to the node's place in the layout, which is
/// itself moved by whatever the node is inside, so what was moved inside a
/// composite goes wherever the composite does.
///
/// It outlives the node being on screen, so a node keeps its move while it is
/// inside something closed, and across a reload as long as its path is in the
/// file.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct Moved(pub HashMap<String, Vec2>);

impl Moved {
    /// How far the node at `index` is from where the layout puts it: as far
    /// as the user moved everything it is inside, which takes the node along,
    /// and then the node itself.
    pub fn offset(&self, graph: &Graph, index: usize) -> Vec2 {
        graph
            .ancestors(index)
            .into_iter()
            .chain([index])
            .filter_map(|node| self.0.get(&graph.nodes[node].path))
            .sum()
    }

    /// Forget the moves of whatever isn't in `graph` any more.
    pub fn retain_in(&mut self, graph: &Graph) {
        self.0.retain(|path, _| graph.index_of(path).is_some());
    }
}

/// A rectangle of lattice steps. `y` grows downward, so the rows of a group
/// read from the top like the lines of the file they come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// How two stretches of one axis lie: the steps between them, and whether one
/// is wholly alongside the other, so that a straight line can join them.
fn along(a: i32, a_len: i32, b: i32, b_len: i32) -> (i32, bool) {
    let gap = (b - (a + a_len)).max(a - (b + b_len)).max(0);
    let in_line = (a <= b && b + b_len <= a + a_len) || (b <= a && a + a_len <= b + b_len);
    (gap, in_line)
}

/// What a link between two rectangles costs: one when they are side by side
/// and in line, more for every step between them, and one more again when the
/// link would have to turn a corner.
fn apart(a: &Span, b: &Span) -> i32 {
    let (gap_x, in_column) = along(a.x, a.w, b.x, b.w);
    let (gap_y, in_row) = along(a.y, a.h, b.y, b.h);
    1 + gap_x + gap_y + i32::from(!in_column && !in_row)
}

/// Rectangles on the lattice, and which of them has each step of it.
///
/// Which has each step is kept in a dense grid over `area`, which grows to
/// take in whatever is put down. Packing asks about every step around
/// everything once per rectangle, so this is where it spends its time.
struct Lattice {
    spans: Vec<Option<Span>>,
    area: Span,
    taken: Vec<Option<usize>>,
}

impl Lattice {
    fn new(count: usize) -> Self {
        Self {
            spans: vec![None; count],
            area: Span {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            taken: Vec::new(),
        }
    }

    /// Which rectangle has the step at `(x, y)`, if any does.
    fn owner(&self, x: i32, y: i32) -> Option<usize> {
        let (dx, dy) = (x - self.area.x, y - self.area.y);
        if dx < 0 || dy < 0 || dx >= self.area.w || dy >= self.area.h {
            return None;
        }
        self.taken[(dy * self.area.w + dx) as usize]
    }

    /// Every place a `w` by `h` rectangle with its top left corner between
    /// `from` and `to` (both inclusive) could be put for `unit`, row by row.
    ///
    /// A step that something else has rules out every place in the row that
    /// would cover it, so the search jumps past it instead of trying each of
    /// them in turn: most places around a packed lattice are taken. Whether a
    /// column is clear for the `h` rows of a place is counted once per row as
    /// the place moves down, not looked up step by step for every place, and
    /// the columns of a row already found clear aren't looked at again.
    fn free_places(
        &self,
        unit: usize,
        w: i32,
        h: i32,
        from: (i32, i32),
        to: (i32, i32),
    ) -> impl Iterator<Item = Span> + '_ {
        // For each column a place in the row could cover, how many of the
        // place's rows something else has a step of it in.
        let mut blocked = vec![0i32; (to.0 + w - from.0).max(0) as usize];
        let tally = move |blocked: &mut [i32], row: i32, by: i32| {
            for (column, count) in (from.0..).zip(blocked.iter_mut()) {
                if self.owner(column, row).is_some_and(|owner| owner != unit) {
                    *count += by;
                }
            }
        };
        for row in from.1..from.1 + h - 1 {
            tally(&mut blocked, row, 1);
        }
        let (mut y, mut x, mut clear) = (from.1, from.0, from.0);
        // Whether the bottom row of places in row `y` has been counted yet.
        let mut counted = false;
        std::iter::from_fn(move || {
            while y <= to.1 {
                if !counted {
                    tally(&mut blocked, y + h - 1, 1);
                    counted = true;
                    (x, clear) = (from.0, from.0);
                }
                while x <= to.0 {
                    // The rightmost column of the place that something else
                    // has a step in.
                    let column = (clear.max(x)..x + w)
                        .rev()
                        .find(|&column| blocked[(column - from.0) as usize] > 0);
                    // Every column from `x` up to here is clear in this row.
                    clear = x + w;
                    match column {
                        Some(column) => x = column + 1,
                        None => {
                            x += 1;
                            return Some(Span { x: x - 1, y, w, h });
                        }
                    }
                }
                tally(&mut blocked, y, -1);
                y += 1;
                counted = false;
            }
            None
        })
    }

    /// Give every step of `span` to `owner`.
    fn fill(&mut self, span: &Span, owner: Option<usize>) {
        for y in span.y..span.y + span.h {
            let row = (y - self.area.y) * self.area.w - self.area.x;
            for x in span.x..span.x + span.w {
                self.taken[(row + x) as usize] = owner;
            }
        }
    }

    /// Grow the grid to take in `span`, with room to spare so that growing
    /// outward a step at a time doesn't copy it every time.
    fn reach(&mut self, span: &Span) {
        let area = self.area;
        if span.x >= area.x
            && span.y >= area.y
            && span.x + span.w <= area.x + area.w
            && span.y + span.h <= area.y + area.h
        {
            return;
        }
        // Everything it had and the span, and as much again on every side.
        let spare = area.w.max(area.h).max(span.w).max(span.h).max(8);
        let left = area.x.min(span.x) - spare;
        let top = area.y.min(span.y) - spare;
        let grown = Span {
            x: left,
            y: top,
            w: (area.x + area.w).max(span.x + span.w) + spare - left,
            h: (area.y + area.h).max(span.y + span.h) + spare - top,
        };
        let mut taken = vec![None; (grown.w * grown.h) as usize];
        for y in 0..area.h {
            let from = (y * area.w) as usize;
            let to = ((area.y + y - grown.y) * grown.w + area.x - grown.x) as usize;
            taken[to..to + area.w as usize]
                .copy_from_slice(&self.taken[from..from + area.w as usize]);
        }
        self.area = grown;
        self.taken = taken;
    }

    fn lift(&mut self, unit: usize) {
        if let Some(span) = self.spans[unit].take() {
            self.fill(&span, None);
        }
    }

    fn put(&mut self, unit: usize, span: Span) {
        self.lift(unit);
        self.reach(&span);
        self.fill(&span, Some(unit));
        self.spans[unit] = Some(span);
    }

    /// The corners of the smallest rectangle around everything: `(left, top,
    /// right, bottom)`, the last two exclusive.
    fn extent(&self) -> (i32, i32, i32, i32) {
        self.spans.iter().flatten().fold(
            (i32::MAX, i32::MAX, i32::MIN, i32::MIN),
            |(left, top, right, bottom), span| {
                (
                    left.min(span.x),
                    top.min(span.y),
                    right.max(span.x + span.w),
                    bottom.max(span.y + span.h),
                )
            },
        )
    }
}

/// Put rectangles of `sizes` (in lattice steps) on the lattice without
/// overlapping, keeping the ones `links` join close together. Returns the top
/// left corner of each.
///
/// The most linked goes down first, and then whichever has the most links to
/// what is already down, into the free place that costs its links the least
/// (see [`apart`]). Between places that cost the same, it takes the one that
/// keeps the whole the smallest, then the one that grows it down and to the
/// right rather than up and to the left, then the topmost and leftmost. So
/// rectangles with no links at all fill rows in the order they were given.
///
/// What goes down early is placed knowing nothing of what follows, so the
/// result is gone over afterwards: a rectangle is moved to a free place, or
/// swapped with one of its own size, whenever that makes the links shorter.
pub(crate) fn pack(sizes: &[(i32, i32)], links: &[(usize, usize)]) -> Vec<(i32, i32)> {
    let count = sizes.len();

    // Who each is linked to, and by how many links.
    let mut linked: Vec<Vec<(usize, i32)>> = vec![Vec::new(); count];
    for &(a, b) in links {
        if a == b || a >= count || b >= count {
            continue;
        }
        for (from, to) in [(a, b), (b, a)] {
            match linked[from].iter_mut().find(|(other, _)| *other == to) {
                Some((_, weight)) => *weight += 1,
                None => linked[from].push((to, 1)),
            }
        }
    }
    let total = |unit: usize| linked[unit].iter().map(|(_, weight)| weight).sum::<i32>();
    // What the links of `unit` cost with it at `span`, counting only links to
    // what is down, and leaving out any to `except`.
    let cost = |lattice: &Lattice, unit: usize, span: &Span, except: Option<usize>| -> i32 {
        linked[unit]
            .iter()
            .filter(|(other, _)| Some(*other) != except)
            .filter_map(|&(other, weight)| {
                Some(weight * apart(span, lattice.spans[other].as_ref()?))
            })
            .sum()
    };

    let mut lattice = Lattice::new(count);
    for _ in 0..count {
        // Next is the one with the most links to what is down, then the most
        // links, then the biggest, then the first.
        let Some(unit) = (0..count)
            .filter(|&unit| lattice.spans[unit].is_none())
            .max_by_key(|&unit| {
                let down: i32 = linked[unit]
                    .iter()
                    .filter(|(other, _)| lattice.spans[*other].is_some())
                    .map(|(_, weight)| weight)
                    .sum();
                (
                    down,
                    total(unit),
                    sizes[unit].0 * sizes[unit].1,
                    std::cmp::Reverse(unit),
                )
            })
        else {
            break;
        };
        let (w, h) = (sizes[unit].0.max(1), sizes[unit].1.max(1));

        if lattice.spans.iter().all(Option::is_none) {
            lattice.put(unit, Span { x: 0, y: 0, w, h });
            continue;
        }
        let (left, top, right, bottom) = lattice.extent();

        // The best of the free places, the lower the better: what its links
        // cost there, how big the whole becomes, how far up and to the left
        // it grows it, and then the row and the column.
        let span = lattice
            .free_places(unit, w, h, (left - w, top - h), (right, bottom))
            .min_by_key(|span| {
                let width = (right.max(span.x + w) - left.min(span.x)) as f32;
                let height = (bottom.max(span.y + h) - top.min(span.y)) as f32;
                (
                    cost(&lattice, unit, span, None),
                    FloatOrd(width.max(height * ASPECT)),
                    (left - span.x).max(0) + (top - span.y).max(0),
                    span.y,
                    span.x,
                )
            })
            .expect("beyond the far corner of everything there is always room");
        lattice.put(unit, span);
    }

    // Everything is down. Go over it for moves that shorten the links.
    for _ in 0..TIDY_ROUNDS {
        let mut improved = false;
        let (left, top, right, bottom) = lattice.extent();

        for (unit, links) in linked.iter().enumerate() {
            let Some(span) = lattice.spans[unit] else {
                continue;
            };

            // Somewhere else, without growing the whole. The best place is
            // somewhere among what it is linked to, so that is as far as this
            // looks.
            let (mut near_left, mut near_top, mut near_right, mut near_bottom) =
                (right, bottom, left, top);
            for (other, _) in links {
                if let Some(other) = &lattice.spans[*other] {
                    near_left = near_left.min(other.x - span.w);
                    near_top = near_top.min(other.y - span.h);
                    near_right = near_right.max(other.x + other.w);
                    near_bottom = near_bottom.max(other.y + other.h);
                }
            }
            // Each place there is either free, or where something the same
            // size is, which could change places with this. A link between the
            // two is as long either way round.
            let here = cost(&lattice, unit, &span, None);
            let from = (near_left.max(left), near_top.max(top));
            let to = (
                near_right.min(right - span.w),
                near_bottom.min(bottom - span.h),
            );
            let moves = lattice
                .free_places(unit, span.w, span.h, from, to)
                .map(|there| (here - cost(&lattice, unit, &there, None), there, None));
            let swaps = lattice
                .spans
                .iter()
                .enumerate()
                .filter_map(|(other, there)| {
                    let there = (*there)?;
                    if other == unit
                        || (there.w, there.h) != (span.w, span.h)
                        || !(from.0..=to.0).contains(&there.x)
                        || !(from.1..=to.1).contains(&there.y)
                    {
                        return None;
                    }
                    let before = cost(&lattice, unit, &span, Some(other))
                        + cost(&lattice, other, &there, Some(unit));
                    let after = cost(&lattice, unit, &there, Some(other))
                        + cost(&lattice, other, &span, Some(unit));
                    Some((before - after, there, Some(other)))
                });
            // The one that saves the most, then the topmost and leftmost.
            let best = moves
                .chain(swaps)
                .filter(|(saved, _, _)| *saved > 0)
                .min_by_key(|(saved, there, _)| (std::cmp::Reverse(*saved), there.y, there.x));
            if let Some((_, there, other)) = best {
                lattice.lift(unit);
                if let Some(other) = other {
                    lattice.put(other, span);
                }
                lattice.put(unit, there);
                improved = true;
            }
        }
        if !improved {
            break;
        }
    }

    lattice
        .spans
        .into_iter()
        .map(|span| span.map_or((0, 0), |span| (span.x, span.y)))
        .collect()
}

/// Some siblings, arranged: where each node on screen among them and inside
/// them is, and the corners of what is drawn of them.
struct Block {
    /// Graph index and position, for every node.
    nodes: Vec<(usize, Vec2)>,
    /// The corners of what is drawn, in the frame the nodes are in.
    min: Vec2,
    max: Vec2,
    /// How much room it is given, which is more than it is drawn in.
    room: Vec2,
}

impl Block {
    fn shifted(mut self, by: Vec2) -> Self {
        for (_, position) in &mut self.nodes {
            *position += by;
        }
        self.min += by;
        self.max += by;
        self
    }
}

/// How many levels of terrain are drawn with this much open, which sets how
/// far each terrain is padded: the depth of the deepest node on screen.
pub fn terrain_levels(graph: &Graph, presence: &[Presence]) -> usize {
    graph
        .nodes
        .iter()
        .zip(presence)
        .filter(|(_, presence)| **presence == Presence::Node)
        .map(|(node, _)| node.depth)
        .max()
        .unwrap_or(0)
        .max(1)
}

/// What arranging needs to know about the whole graph.
struct Arranging<'a> {
    graph: &'a Graph,
    presence: &'a [Presence],
    levels: usize,
    /// Every link, as a link between the two siblings its ends are or are
    /// inside, by what those siblings are inside.
    links: HashMap<Option<usize>, Vec<(usize, usize)>>,
}

impl Arranging<'_> {
    /// Arrange `members`, which are siblings, around the origin.
    fn group(&self, parent: Option<usize>, members: &[usize]) -> Block {
        let blocks: Vec<Block> = members.iter().map(|&member| self.unit(member)).collect();

        let steps = |room: f32| ((room / STEP - 1e-3).ceil() as i32).max(1);
        let sizes: Vec<(i32, i32)> = blocks
            .iter()
            .map(|block| (steps(block.room.x), steps(block.room.y)))
            .collect();
        let place: HashMap<usize, usize> = members
            .iter()
            .enumerate()
            .map(|(place, &member)| (member, place))
            .collect();
        let links: Vec<(usize, usize)> = self
            .links
            .get(&parent)
            .into_iter()
            .flatten()
            .filter_map(|(from, to)| Some((*place.get(from)?, *place.get(to)?)))
            .collect();
        let corners = pack(&sizes, &links);

        let mut group = Block {
            nodes: Vec::new(),
            min: Vec2::MAX,
            max: Vec2::MIN,
            room: Vec2::ZERO,
        };
        for ((block, (w, h)), (x, y)) in blocks.into_iter().zip(sizes).zip(corners) {
            // What is drawn of it goes in the middle of the room it was given.
            let middle = Vec2::new(
                (x as f32 + w as f32 / 2.0) * STEP,
                -(y as f32 + h as f32 / 2.0) * STEP,
            );
            let drawn = block.min.midpoint(block.max);
            let block = block.shifted(middle - drawn);
            group.min = group.min.min(block.min);
            group.max = group.max.max(block.max);
            group.nodes.extend(block.nodes);
        }
        if group.nodes.is_empty() {
            group.min = Vec2::ZERO;
            group.max = Vec2::ZERO;
        }
        let middle = group.min.midpoint(group.max);
        group.shifted(-middle)
    }

    /// One sibling: a node, or an open composite with what is inside it
    /// arranged and its terrain measured.
    fn unit(&self, index: usize) -> Block {
        let node = &self.graph.nodes[index];
        if self.presence[index] != Presence::Terrain || node.children.is_empty() {
            return Block {
                nodes: vec![(index, Vec2::ZERO)],
                min: Vec2::ZERO,
                max: Vec2::ZERO,
                room: Vec2::splat(CELL),
            };
        }

        let mut block = self.group(Some(index), &node.children);

        // The terrain that will be drawn around these nodes, which is rounder
        // than they are and reaches further than the outermost of them.
        let padding =
            BASE_PADDING + self.levels.saturating_sub(node.depth + 1) as f32 * LEVEL_PADDING;
        let points: Vec<Vec2> = block.nodes.iter().map(|(_, position)| *position).collect();
        let (centroid, radii) = enclosing_rim(&points, padding);
        let rim = rim_bounds(centroid, &radii);
        block.min = block.min.min(rim.min);
        block.max = block.max.max(rim.max);
        block.max.y += TERRAIN_NAME_ROOM;
        block.room = block.max - block.min + Vec2::splat(2.0 * TERRAIN_MARGIN);
        block
    }
}

/// Where every node on screen goes, by its index in the graph, with the whole
/// arrangement centered on the origin. `None` for what isn't drawn as a node:
/// what is hidden, and open composites, which are wherever their children are.
pub fn arrange(graph: &Graph, presence: &[Presence]) -> Vec<Option<Vec2>> {
    let mut links: HashMap<Option<usize>, Vec<(usize, usize)>> = HashMap::new();
    for link in &graph.links {
        // Down toward both ends from the outermost thing each is inside, to
        // the first two that differ: those are inside the same thing.
        let down = |end: usize| graph.ancestors(end).into_iter().chain([end]);
        let siblings = down(link.from).zip(down(link.to)).find(|(a, b)| a != b);
        if let Some((from, to)) = siblings {
            links
                .entry(graph.nodes[from].parent)
                .or_default()
                .push((from, to));
        }
    }

    let arranging = Arranging {
        graph,
        presence,
        levels: terrain_levels(graph, presence),
        links,
    };
    let roots: Vec<usize> = (0..graph.nodes.len())
        .filter(|&index| graph.nodes[index].parent.is_none())
        .filter(|&index| presence[index] != Presence::Hidden)
        .collect();

    let mut positions = vec![None; graph.nodes.len()];
    for (index, position) in arranging.group(None, &roots).nodes {
        positions[index] = Some(position);
    }
    positions
}

/// Take every estate node a step toward its [`Slot`], and no further once it
/// is there.
///
/// A node being dragged takes its slot with it instead, and its entry in
/// [`Moved`] grows by as far as the slot went. A node that is only pressed,
/// which may yet be a click, carries on to its slot: clicking one that is
/// still on its way there would otherwise leave it wherever it had got to,
/// for good.
pub fn glide_to_slots(
    time: Res<Time>,
    mut moved: ResMut<Moved>,
    mut nodes: Query<(&EstateNode, &mut Slot, &mut Transform, Option<&Dragging>)>,
) {
    // A long frame (a stall, a breakpoint) is treated as a normal one, so
    // nothing takes a leap.
    let dt = time.delta_secs().min(1.0 / 30.0);
    let closing = 1.0 - (-GLIDE_RATE * dt).exp();

    for (node, mut slot, mut transform, dragging) in &mut nodes {
        let position = transform.translation.truncate();
        if dragging.is_some_and(|dragging| dragging.moved) {
            if slot.0 != position {
                *moved.0.entry(node.path.clone()).or_default() += position - slot.0;
                slot.0 = position;
            }
            continue;
        }
        if position == slot.0 {
            continue;
        }
        let distance = position.distance(slot.0);
        let step = (distance * closing).max(GLIDE_MIN_SPEED * dt);
        // Exactly there, not nearly: a node that has arrived is never written
        // to again.
        let next = if step >= distance {
            slot.0
        } else {
            position + (slot.0 - position) / distance * step
        };
        transform.translation.x = next.x;
        transform.translation.y = next.y;
    }
}

#[cfg(test)]
mod test_estate_layout {
    use super::*;
    use crate::estate::{Opened, presence};
    use crate::model::Estate;

    /// The size of a closed node, in lattice steps.
    const NODE: (i32, i32) = (CELL_STEPS, CELL_STEPS);

    fn overlap(a: &Span, b: &Span) -> bool {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    }

    fn spans(sizes: &[(i32, i32)], links: &[(usize, usize)]) -> Vec<Span> {
        pack(sizes, links)
            .into_iter()
            .zip(sizes)
            .map(|((x, y), &(w, h))| Span { x, y, w, h })
            .collect()
    }

    fn graph(text: &str) -> Graph {
        let (graph, problems) = Graph::build(&Estate::from_ron(text).unwrap());
        assert!(problems.is_empty(), "{problems:?}");
        graph
    }

    fn example(name: &str) -> Graph {
        graph(&std::fs::read_to_string(format!("examples/estates/{name}.ron")).unwrap())
    }

    fn all_open(graph: &Graph) -> Vec<Presence> {
        let mut opened = Opened::default();
        opened.open_all(graph);
        presence(graph, &opened)
    }

    fn at(graph: &Graph, arranged: &[Option<Vec2>], path: &str) -> Vec2 {
        arranged[graph.index_of(path).unwrap()].unwrap_or_else(|| panic!("{path} isn't a node"))
    }

    #[test]
    fn rectangles_with_no_links_fill_rows_in_the_order_given() {
        assert_eq!(
            pack(&[NODE; 6], &[]),
            [(0, 0), (2, 0), (4, 0), (0, 2), (2, 2), (4, 2)]
        );
    }

    #[test]
    fn linked_rectangles_are_side_by_side_and_in_line() {
        // The first and the last of six, which on their own would be at
        // opposite corners.
        let spans = spans(&[NODE; 6], &[(0, 5)]);
        assert_eq!(apart(&spans[0], &spans[5]), 1, "{spans:?}");
    }

    #[test]
    fn what_is_linked_to_one_rectangle_goes_around_it() {
        let spans = spans(&[NODE; 9], &[(4, 0), (4, 2), (4, 6), (4, 8)]);
        for leaf in [0, 2, 6, 8] {
            assert_eq!(apart(&spans[4], &spans[leaf]), 1, "{leaf} in {spans:?}");
        }
    }

    #[test]
    fn a_link_costs_more_the_further_and_the_less_in_line() {
        let node = |x, y| Span { x, y, w: 2, h: 2 };
        let beside = apart(&node(0, 0), &node(2, 0));
        let askew = apart(&node(0, 0), &node(2, 1));
        let diagonal = apart(&node(0, 0), &node(2, 2));
        let further = apart(&node(0, 0), &node(4, 0));
        assert!(beside < askew && askew <= diagonal && beside < further);

        // Anywhere along the side of something bigger is in line with it.
        let big = Span {
            x: 2,
            y: -2,
            w: 6,
            h: 6,
        };
        assert_eq!(apart(&node(0, 0), &big), beside);
        assert_eq!(apart(&node(0, -3), &big), askew);
    }

    #[test]
    fn nothing_overlaps_whatever_the_sizes_and_links() {
        let sizes = [
            NODE,
            (5, 4),
            NODE,
            (3, 7),
            NODE,
            NODE,
            (9, 2),
            NODE,
            (1, 1),
            (4, 4),
            NODE,
            NODE,
        ];
        let links = [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 9),
            (9, 6),
            (6, 1),
            (10, 1),
            (11, 1),
            (5, 1),
            (7, 1),
            (8, 1),
            (1, 9),
            (1, 9),
        ];
        let spans = spans(&sizes, &links);
        for (a, span) in spans.iter().enumerate() {
            for (offset, other) in spans[a + 1..].iter().enumerate() {
                assert!(
                    !overlap(span, other),
                    "{a} and {} overlap in {spans:?}",
                    a + 1 + offset
                );
            }
        }
    }

    #[test]
    fn going_over_it_again_shortens_the_links() {
        // Four, every two of them linked except the first and the last. They
        // fit in a square with those two at opposite corners: a link along
        // each side, and one across. Putting them down one at a time doesn't
        // find that, and leaves a link longer than it need be.
        let links = [(1, 3), (1, 0), (2, 0), (2, 3), (2, 1)];
        let spans = spans(&[NODE; 4], &links);
        let total: i32 = links
            .iter()
            .map(|&(a, b)| apart(&spans[a], &spans[b]))
            .sum();
        assert_eq!(total, 4 + 2, "{spans:?}");
    }

    #[test]
    fn closed_nodes_are_a_cell_apart_around_the_origin() {
        let graph = graph(r#"Estate([Host(id: "a"), Host(id: "b"), Host(id: "c")])"#);
        let arranged = arrange(&graph, &presence(&graph, &Opened::default()));
        assert_eq!(
            arranged,
            [
                Some(Vec2::new(-CELL, 0.0)),
                Some(Vec2::ZERO),
                Some(Vec2::new(CELL, 0.0)),
            ]
        );
    }

    #[test]
    fn a_link_between_what_is_inside_two_things_draws_the_two_together() {
        // Six hosts, which unlinked would have `a` and `f` at opposite
        // corners. The link is between their services, which aren't even on
        // screen.
        let graph = graph(
            r#"Estate([
                Host(id: "a", services: [Http()]),
                Host(id: "b"),
                Host(id: "c"),
                Host(id: "d"),
                Host(id: "e"),
                Host(id: "f", services: [Ssh()]),
                Link(from: "a/http", to: "f/ssh"),
            ])"#,
        );
        let arranged = arrange(&graph, &presence(&graph, &Opened::default()));
        let between = at(&graph, &arranged, "a").distance(at(&graph, &arranged, "f"));
        assert_eq!(between, CELL);
    }

    #[test]
    fn an_open_composite_is_given_the_room_its_terrain_takes() {
        for name in ["homelab", "saas", "gesso"] {
            let graph = example(name);
            let presence = all_open(&graph);
            let arranged = arrange(&graph, &presence);
            let levels = terrain_levels(&graph, &presence);

            // Every terrain that will be drawn, as the corners of the box
            // around it.
            let mut terrains: Vec<(usize, Vec2, Vec2)> = Vec::new();
            for (index, node) in graph.nodes.iter().enumerate() {
                if presence[index] != Presence::Terrain {
                    continue;
                }
                let members: Vec<Vec2> = (0..graph.nodes.len())
                    .filter(|&inside| graph.ancestors(inside).contains(&index))
                    .filter_map(|inside| arranged[inside])
                    .collect();
                let padding =
                    BASE_PADDING + levels.saturating_sub(node.depth + 1) as f32 * LEVEL_PADDING;
                let (centroid, radii) = enclosing_rim(&members, padding);
                let rim = rim_bounds(centroid, &radii);
                terrains.push((index, rim.min, rim.max));
            }
            assert!(!terrains.is_empty(), "{name} has nothing to open");

            let within = |inner: usize, outer: usize| {
                inner == outer || graph.ancestors(inner).contains(&outer)
            };
            for &(terrain, min, max) in &terrains {
                let path = &graph.nodes[terrain].path;
                // No node that isn't inside it stands on it.
                for (index, position) in arranged.iter().enumerate() {
                    let Some(position) = position else { continue };
                    let on_it = position.cmpge(min).all() && position.cmple(max).all();
                    assert!(
                        !on_it || within(index, terrain),
                        "{name}: {} is on the terrain of {path}",
                        graph.nodes[index].path
                    );
                }
                // And no terrain overlaps one it isn't inside.
                for &(other, other_min, other_max) in &terrains {
                    if within(terrain, other) || within(other, terrain) {
                        continue;
                    }
                    let apart = min.cmpge(other_max).any() || other_min.cmpge(max).any();
                    assert!(
                        apart,
                        "{name}: the terrains of {path} and {} overlap",
                        graph.nodes[other].path
                    );
                }
            }

            // Nor is any node on top of another.
            let nodes: Vec<Vec2> = arranged.iter().flatten().copied().collect();
            for (a, position) in nodes.iter().enumerate() {
                for other in &nodes[a + 1..] {
                    let apart = (*position - *other).abs().max_element();
                    assert!(apart >= 2.0 * BASE_PADDING, "{name}: {apart}");
                }
            }
        }
    }

    #[test]
    fn the_same_estate_is_arranged_the_same_way_twice() {
        for name in ["homelab", "saas", "gesso"] {
            let graph = example(name);
            for presence in [presence(&graph, &Opened::default()), all_open(&graph)] {
                assert_eq!(arrange(&graph, &presence), arrange(&graph, &presence));
            }
        }
    }

    #[test]
    fn terrains_are_padded_for_the_deepest_node_on_screen() {
        let graph = graph(
            r#"Estate([Repository(id: "shop", components: [
                Component(id: "api", components: [Component(id: "auth")]),
            ])])"#,
        );
        let mut opened = Opened::default();
        assert_eq!(terrain_levels(&graph, &presence(&graph, &opened)), 1);
        opened.open(&graph, "shop");
        assert_eq!(terrain_levels(&graph, &presence(&graph, &opened)), 1);
        opened.open(&graph, "shop/api");
        assert_eq!(terrain_levels(&graph, &presence(&graph, &opened)), 2);
    }
}
