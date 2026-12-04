//! Routes the links of an estate.
//!
//! A link is drawn as a line that only runs across or up and down, turns at
//! right angles, and goes around whatever is in its way rather than through
//! it. [`route_all`] works the routes out, as a pure function of where things
//! are: the same picture gets the same routes.
//!
//! Each end of a link is a box (a node's icon and the card under it, or the
//! whole of an open composite's terrain) with a few _ports_ on its sides that
//! a route may leave or arrive by. Everything else on screen is an obstacle,
//! kept at a distance. A route is the cheapest way from a port of one end to a
//! port of the other along a grid whose lines run alongside the obstacles,
//! where each turn costs as much as [`BEND`] units of length, so a route turns
//! no more than it has to. Links are routed each on its own, so nothing keeps
//! one from crossing another.
//!
//! Routes that come out on the same line are then moved apart, a lane each
//! ([`LANE`]), so that two links never hide each other.

use bevy::prelude::*;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// How far from an obstacle the grid lines run, on each side.
const LINE: f32 = 32.0;

/// How close a route may come to something that is not one of its ends. Less
/// than [`LINE`], which leaves room for lanes.
const CLEARANCE: f32 = 16.0;

/// What a turn costs, in units of length.
pub const BEND: f32 = 60.0;

/// How far apart links sharing a line are drawn.
pub const LANE: f32 = 10.0;

/// An axis-aligned box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub fn new(min: Vec2, max: Vec2) -> Self {
        Self { min, max }
    }

    /// Whether the two share some of their inside. Touching edges don't.
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.min.cmplt(other.max).all() && other.min.cmplt(self.max).all()
    }

    fn grow(self, by: f32) -> Self {
        Self {
            min: self.min - by,
            max: self.max + by,
        }
    }

    /// Whether the axis-aligned stretch from `a` to `b` passes through the
    /// inside.
    #[cfg(test)]
    fn cuts(&self, a: Vec2, b: Vec2) -> bool {
        let (lo, hi) = (a.min(b), a.max(b));
        if lo.y == hi.y {
            lo.y > self.min.y && lo.y < self.max.y && lo.x < self.max.x && hi.x > self.min.x
        } else {
            lo.x > self.min.x && lo.x < self.max.x && lo.y < self.max.y && hi.y > self.min.y
        }
    }
}

/// A side of an end, which a route leaves or arrives by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    /// Which way a route leaving by this side heads.
    fn heading(self) -> Heading {
        match self {
            Side::Right => 0,
            Side::Left => 1,
            Side::Top => 2,
            Side::Bottom => 3,
        }
    }
}

/// A way in or out of an end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Port {
    pub side: Side,
    /// Just outside the end's box, where the route proper starts or stops.
    pub at: Vec2,
    /// Where the drawn line stops: the edge of what is drawn, in line with
    /// `at` and at most as far out.
    pub tip: Vec2,
}

/// One end of a link.
#[derive(Debug, Clone, PartialEq)]
pub struct End {
    /// What a route may not pass through.
    pub bounds: Rect,
    /// The ways in and out of it.
    pub ports: Vec<Port>,
}

/// A link to be routed.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub from: End,
    pub to: End,
    /// Which of the obstacles this link has to go around: everything that is
    /// neither of its ends nor around one of them.
    pub avoid: Vec<usize>,
}

/// One of four headings: +x, -x, +y, -y.
type Heading = usize;

const STEPS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

fn reverse(heading: Heading) -> Heading {
    heading ^ 1
}

/// A cost on the heap, cheapest first, ties broken by state so the search
/// always goes the same way.
#[derive(PartialEq)]
struct Visit(f32, usize);

impl Eq for Visit {}

impl Ord for Visit {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .0
            .total_cmp(&self.0)
            .then_with(|| other.1.cmp(&self.1))
    }
}

impl PartialOrd for Visit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Sorted, with values closer than a hundredth of a unit taken as one.
fn lines(mut values: Vec<f32>) -> Vec<f32> {
    values.sort_by(f32::total_cmp);
    values.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    values
}

fn index_of(lines: &[f32], value: f32) -> usize {
    lines
        .iter()
        .position(|line| (line - value).abs() < 0.01)
        .expect("every port is on a grid line")
}

/// The route for one link, as the points where it starts, turns and stops.
/// `None` when there is no way through.
fn route(obstacles: &[Rect], request: &Request) -> Option<Vec<Vec2>> {
    let mut blocks: Vec<Rect> = request
        .avoid
        .iter()
        .map(|&index| obstacles[index].grow(CLEARANCE))
        .collect();
    // Its own ends it may come right up to, but not cross.
    blocks.push(request.from.bounds);
    blocks.push(request.to.bounds);

    let mut xs = Vec::new();
    let mut ys = Vec::new();
    let around = request
        .avoid
        .iter()
        .map(|&index| &obstacles[index])
        .chain([&request.from.bounds, &request.to.bounds]);
    for rect in around {
        xs.extend([rect.min.x - LINE, rect.max.x + LINE]);
        ys.extend([rect.min.y - LINE, rect.max.y + LINE]);
    }
    for port in request.from.ports.iter().chain(&request.to.ports) {
        xs.push(port.at.x);
        ys.push(port.at.y);
    }
    let (xs, ys) = (lines(xs), lines(ys));
    let (nx, ny) = (xs.len(), ys.len());
    let point = |ix: usize, iy: usize| Vec2::new(xs[ix], ys[iy]);
    let state = |ix: usize, iy: usize, heading: Heading| (iy * nx + ix) * 4 + heading;

    // Which steps of the grid pass through a block, worked out a block at a
    // time over just the lines it covers: `across[i]` for the step from a
    // point to the one after it in x, `up[i]` in y.
    let mut across = vec![false; nx * ny];
    let mut up = vec![false; nx * ny];
    // The lines strictly inside `lo..hi`, and the steps between lines that
    // reach into it.
    let inside = |lines: &[f32], lo: f32, hi: f32| {
        lines.partition_point(|&v| v <= lo)..lines.partition_point(|&v| v < hi)
    };
    let reaching = |lines: &[f32], lo: f32, hi: f32| {
        let first = lines.partition_point(|&v| v <= lo).saturating_sub(1);
        let last = lines.partition_point(|&v| v < hi).min(lines.len() - 1);
        first..last
    };
    for block in &blocks {
        for iy in inside(&ys, block.min.y, block.max.y) {
            for ix in reaching(&xs, block.min.x, block.max.x) {
                across[iy * nx + ix] = true;
            }
        }
        for ix in inside(&xs, block.min.x, block.max.x) {
            for iy in reaching(&ys, block.min.y, block.max.y) {
                up[iy * nx + ix] = true;
            }
        }
    }
    let open = |ix: usize, iy: usize, heading: Heading| match heading {
        0 => !across[iy * nx + ix],
        1 => !across[iy * nx + ix - 1],
        2 => !up[iy * nx + ix],
        _ => !up[(iy - 1) * nx + ix],
    };
    let step = |ix: usize, iy: usize, heading: Heading| {
        let (dx, dy) = STEPS[heading];
        let (jx, jy) = (ix as i32 + dx, iy as i32 + dy);
        (jx >= 0 && jy >= 0 && (jx as usize) < nx && (jy as usize) < ny)
            .then_some((jx as usize, jy as usize))
    };

    let mut cost = vec![f32::INFINITY; nx * ny * 4];
    let mut came_from = vec![usize::MAX; nx * ny * 4];
    let mut closed = vec![false; nx * ny * 4];
    let mut heap = BinaryHeap::new();
    // A route starts at a port, heading out of its side, and nothing comes
    // before it.
    let starts: Vec<usize> = request
        .from
        .ports
        .iter()
        .map(|port| {
            let (ix, iy) = (index_of(&xs, port.at.x), index_of(&ys, port.at.y));
            state(ix, iy, port.side.heading())
        })
        .collect();
    for &start in &starts {
        cost[start] = 0.0;
        heap.push(Visit(0.0, start));
    }
    // And arrives straight into the side it ends on.
    let arrivals: Vec<usize> = request
        .to
        .ports
        .iter()
        .map(|port| {
            let (ix, iy) = (index_of(&xs, port.at.x), index_of(&ys, port.at.y));
            state(ix, iy, reverse(port.side.heading()))
        })
        .collect();

    // How far a point is from the nearest way in, at the least, which
    // steers the search toward the far end without ever making it miss a
    // shorter route.
    let targets: Vec<Vec2> = request.to.ports.iter().map(|port| port.at).collect();
    let ahead = |at: Vec2| {
        targets
            .iter()
            .map(|target| (*target - at).abs().element_sum())
            .fold(f32::INFINITY, f32::min)
    };

    let mut arrived = None;
    while let Some(Visit(_, current)) = heap.pop() {
        let so_far = cost[current];
        if closed[current] {
            continue;
        }
        closed[current] = true;
        if arrivals.contains(&current) {
            arrived = Some(current);
            break;
        }
        let heading = current % 4;
        let (ix, iy) = ((current / 4) % nx, (current / 4) / nx);
        let leaving = starts.contains(&current);
        for next_heading in 0..4 {
            // Straight out of the side it starts on, and never back on itself.
            if next_heading == reverse(heading) || leaving && next_heading != heading {
                continue;
            }
            let Some((jx, jy)) = step(ix, iy, next_heading) else {
                continue;
            };
            if !open(ix, iy, next_heading) {
                continue;
            }
            let (a, b) = (point(ix, iy), point(jx, jy));
            let turn = if next_heading == heading { 0.0 } else { BEND };
            let next = state(jx, jy, next_heading);
            let total = so_far + a.distance(b) + turn;
            if total < cost[next] {
                cost[next] = total;
                came_from[next] = current;
                heap.push(Visit(total + ahead(b), next));
            }
        }
    }

    let arrived = arrived?;
    let mut points = Vec::new();
    let mut current = arrived;
    loop {
        let cell = current / 4;
        points.push(point(cell % nx, cell / nx));
        match came_from[current] {
            usize::MAX => break,
            previous => current = previous,
        }
    }
    points.reverse();

    let start = request
        .from
        .ports
        .iter()
        .zip(&starts)
        .find(|(_, start)| **start == current)?
        .0;
    let end = request
        .to
        .ports
        .iter()
        .zip(&arrivals)
        .find(|(_, arrival)| **arrival == arrived)?
        .0;
    points.insert(0, start.tip);
    points.push(end.tip);
    Some(corners(points))
}

/// Just the points where a route turns, and its two ends.
fn corners(points: Vec<Vec2>) -> Vec<Vec2> {
    let mut kept: Vec<Vec2> = Vec::with_capacity(points.len());
    for point in points {
        if kept.last().is_some_and(|last| last.distance(point) < 0.01) {
            continue;
        }
        if let [.., a, b] = kept[..] {
            let in_line = (a.x - b.x).abs() < 0.01 && (b.x - point.x).abs() < 0.01
                || (a.y - b.y).abs() < 0.01 && (b.y - point.y).abs() < 0.01;
            if in_line {
                kept.pop();
            }
        }
        kept.push(point);
    }
    kept
}

/// Route every link, then move apart the ones that share a line. A link with
/// no way through is `None`.
pub fn route_all(obstacles: &[Rect], requests: &[Request]) -> Vec<Option<Vec<Vec2>>> {
    let mut routes: Vec<Option<Vec<Vec2>>> = requests
        .iter()
        .map(|request| route(obstacles, request))
        .collect();
    spread(&mut routes);
    routes
}

/// A straight stretch of a route.
struct Run {
    route: usize,
    /// The first of its two points.
    index: usize,
    across: bool,
    /// Where it is on the other axis.
    at: f32,
    lo: f32,
    hi: f32,
}

/// Give each of the links that run along the same stretch of a line a lane
/// of its own, side by side, so none is hidden under another.
fn spread(routes: &mut [Option<Vec<Vec2>>]) {
    let mut runs = Vec::new();
    for (route, points) in routes.iter().enumerate() {
        let Some(points) = points else { continue };
        for (index, pair) in points.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let across = (a.y - b.y).abs() < 0.01;
            let (at, lo, hi) = if across {
                (a.y, a.x.min(b.x), a.x.max(b.x))
            } else {
                (a.x, a.y.min(b.y), a.y.max(b.y))
            };
            runs.push(Run {
                route,
                index,
                across,
                at,
                lo,
                hi,
            });
        }
    }
    runs.sort_by(|a, b| {
        (a.across, a.at, a.lo, a.route)
            .partial_cmp(&(b.across, b.at, b.lo, b.route))
            .unwrap_or(Ordering::Equal)
    });

    let mut shifts = Vec::new();
    let mut first = 0;
    while first < runs.len() {
        // Runs on the same line whose stretches overlap, one after another.
        let mut last = first + 1;
        let mut reach = runs[first].hi;
        while last < runs.len()
            && runs[last].across == runs[first].across
            && (runs[last].at - runs[first].at).abs() < 0.5
            && runs[last].lo < reach - 0.01
        {
            reach = reach.max(runs[last].hi);
            last += 1;
        }
        let cluster = &runs[first..last];
        if cluster.len() > 1 {
            // As few lanes as will keep overlapping runs apart.
            let mut lane_ends: Vec<f32> = Vec::new();
            let mut lanes = Vec::with_capacity(cluster.len());
            for run in cluster {
                match lane_ends.iter().position(|end| *end <= run.lo + 0.01) {
                    Some(lane) => {
                        lane_ends[lane] = run.hi;
                        lanes.push(lane);
                    }
                    None => {
                        lanes.push(lane_ends.len());
                        lane_ends.push(run.hi);
                    }
                }
            }
            let count = lane_ends.len() as f32;
            // Never so wide as to reach what the lines run alongside.
            let width = LANE.min(2.0 * (LINE - CLEARANCE) / (count - 1.0).max(1.0));
            for (run, lane) in cluster.iter().zip(lanes) {
                let offset = (lane as f32 - (count - 1.0) / 2.0) * width;
                shifts.push((run.route, run.index, run.across, offset));
            }
        }
        first = last;
    }

    for (route, index, across, offset) in shifts {
        let Some(points) = &mut routes[route] else {
            continue;
        };
        for point in &mut points[index..index + 2] {
            if across {
                point.y += offset;
            } else {
                point.x += offset;
            }
        }
    }
}

#[cfg(test)]
mod test_estate_route {
    use super::*;

    /// A node-sized end at `center`, with a port on every side.
    fn node(center: Vec2) -> End {
        let half = Vec2::splat(50.0);
        let bounds = Rect::new(center - half, center + half);
        let ports = [
            (Side::Left, Vec2::new(-58.0, 0.0)),
            (Side::Right, Vec2::new(58.0, 0.0)),
            (Side::Top, Vec2::new(0.0, 58.0)),
        ]
        .into_iter()
        .map(|(side, offset)| Port {
            side,
            at: center + offset,
            tip: center + offset,
        })
        .collect();
        End { bounds, ports }
    }

    fn straight(points: &[Vec2]) -> bool {
        points
            .windows(2)
            .all(|pair| pair[0].x == pair[1].x || pair[0].y == pair[1].y)
    }

    #[test]
    fn neighbours_side_by_side_are_joined_by_a_straight_line() {
        let request = Request {
            from: node(Vec2::ZERO),
            to: node(Vec2::new(300.0, 0.0)),
            avoid: vec![],
        };
        assert_eq!(
            route(&[], &request),
            Some(vec![Vec2::new(58.0, 0.0), Vec2::new(242.0, 0.0)])
        );
    }

    #[test]
    fn a_route_goes_around_what_is_in_its_way() {
        let wall = Rect::new(Vec2::new(100.0, -200.0), Vec2::new(200.0, 200.0));
        let request = Request {
            from: node(Vec2::ZERO),
            to: node(Vec2::new(300.0, 0.0)),
            avoid: vec![0],
        };
        let points = route(&[wall], &request).unwrap();
        assert!(straight(&points), "{points:?}");
        let grown = wall.grow(CLEARANCE);
        for pair in points.windows(2) {
            assert!(!grown.cuts(pair[0], pair[1]), "{points:?}");
        }
        // Over the top of it, into one end's top and out of the other's.
        assert_eq!(points.len(), 4, "{points:?}");
        assert_eq!(points[0], Vec2::new(0.0, 58.0));
        assert_eq!(points[3], Vec2::new(300.0, 58.0));
    }

    #[test]
    fn a_route_never_arrives_from_underneath() {
        // `to` is straight above `from`, so the short way in is from below,
        // where a node has its card, and it has no port there.
        let request = Request {
            from: node(Vec2::ZERO),
            to: node(Vec2::new(0.0, 400.0)),
            avoid: vec![],
        };
        let points = route(&[], &request).unwrap();
        assert!(straight(&points), "{points:?}");
        let last = points[points.len() - 1];
        let before = points[points.len() - 2];
        assert!(!(before.x == last.x && before.y < last.y), "{points:?}");
    }

    #[test]
    fn a_route_does_not_turn_more_than_it_has_to() {
        let request = Request {
            from: node(Vec2::ZERO),
            to: node(Vec2::new(600.0, 300.0)),
            avoid: vec![],
        };
        let points = route(&[], &request).unwrap();
        assert!(straight(&points), "{points:?}");
        // Out of the top of one and across into the side of the other: one
        // turn, where going out of the side first would take two.
        assert_eq!(
            points,
            [
                Vec2::new(0.0, 58.0),
                Vec2::new(0.0, 300.0),
                Vec2::new(542.0, 300.0)
            ]
        );
    }

    #[test]
    fn there_is_no_route_out_of_a_box_that_is_shut() {
        let around = Rect::new(Vec2::splat(-300.0), Vec2::splat(300.0));
        let inside = Rect::new(Vec2::splat(-250.0), Vec2::splat(250.0));
        // A wall all the way round, as four obstacles.
        let walls = [
            Rect::new(around.min, Vec2::new(around.max.x, inside.min.y)),
            Rect::new(Vec2::new(around.min.x, inside.max.y), around.max),
            Rect::new(around.min, Vec2::new(inside.min.x, around.max.y)),
            Rect::new(Vec2::new(inside.max.x, around.min.y), around.max),
        ];
        let request = Request {
            from: node(Vec2::ZERO),
            to: node(Vec2::new(1000.0, 0.0)),
            avoid: vec![0, 1, 2, 3],
        };
        assert_eq!(route(&walls, &request), None);
    }

    #[test]
    fn links_on_the_same_line_are_drawn_apart() {
        // Two links from the same node to the same one: one line, twice.
        let request = Request {
            from: node(Vec2::ZERO),
            to: node(Vec2::new(300.0, 0.0)),
            avoid: vec![],
        };
        let routes = route_all(&[], &[request.clone(), request]);
        let (a, b) = (routes[0].clone().unwrap(), routes[1].clone().unwrap());
        assert!(straight(&a) && straight(&b));
        assert_eq!(a[0].y, -b[0].y);
        assert_eq!((a[0].y - b[0].y).abs(), LANE);
    }

    #[test]
    fn the_same_picture_gets_the_same_routes() {
        let obstacles = [
            Rect::new(Vec2::new(100.0, -80.0), Vec2::new(200.0, 80.0)),
            Rect::new(Vec2::new(250.0, 150.0), Vec2::new(350.0, 250.0)),
        ];
        let requests = [
            Request {
                from: node(Vec2::ZERO),
                to: node(Vec2::new(400.0, 0.0)),
                avoid: vec![0, 1],
            },
            Request {
                from: node(Vec2::new(0.0, 300.0)),
                to: node(Vec2::new(400.0, 0.0)),
                avoid: vec![0, 1],
            },
        ];
        let first = route_all(&obstacles, &requests);
        assert!(first.iter().all(Option::is_some));
        assert_eq!(first, route_all(&obstacles, &requests));
    }
}
