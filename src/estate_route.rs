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

use bevy::math::FloatOrd;
use bevy::prelude::*;
use bevy::tasks::{ComputeTaskPool, TaskPool};
use std::cmp::Reverse;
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

/// How many turns a route at `at`, heading `heading`, takes at the least to
/// arrive at `target` heading `arriving`: none when the target is straight
/// ahead and it already heads that way, one when the two headings are at
/// right angles, and otherwise two.
///
/// That undercounts (a target behind takes more), but never by being too
/// high, and going straight never lowers it, nor does a turn by more than one:
/// so a search guided by it still finds the cheapest route.
fn turns(at: Vec2, heading: Heading, target: Vec2, arriving: Heading) -> f32 {
    if heading == arriving {
        let to = target - at;
        let straight_ahead = match heading {
            0 => to.y.abs() < 0.01 && to.x >= 0.0,
            1 => to.y.abs() < 0.01 && to.x <= 0.0,
            2 => to.x.abs() < 0.01 && to.y >= 0.0,
            _ => to.x.abs() < 0.01 && to.y <= 0.0,
        };
        if straight_ahead { 0.0 } else { 2.0 }
    } else if heading == reverse(arriving) {
        2.0
    } else {
        1.0
    }
}

/// The grid lines that run alongside every obstacle, in x and in y, each
/// with the obstacle it runs along.
///
/// They are sorted once for all the links. A link's grid keeps the lines of
/// the obstacles it goes around, which come out of here already in order,
/// rather than sorting what is on screen again for every link.
struct ObstacleLines {
    xs: Vec<(f32, usize)>,
    ys: Vec<(f32, usize)>,
}

impl ObstacleLines {
    fn new(obstacles: &[Rect]) -> Self {
        let mut xs = Vec::with_capacity(obstacles.len() * 2);
        let mut ys = Vec::with_capacity(obstacles.len() * 2);
        for (index, rect) in obstacles.iter().enumerate() {
            xs.extend([(rect.min.x - LINE, index), (rect.max.x + LINE, index)]);
            ys.extend([(rect.min.y - LINE, index), (rect.max.y + LINE, index)]);
        }
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        ys.sort_by(|a, b| a.0.total_cmp(&b.0));
        ObstacleLines { xs, ys }
    }
}

/// The obstacles as a route keeps clear of them, [`CLEARANCE`] out, filed by
/// where they are across and up and down.
///
/// A search only comes to the rows and columns of its grid near its way
/// through, so rather than work out where every obstacle the link goes
/// around crosses the whole grid, which is every link against everything on
/// screen, the steps along a row are worked out when the search first comes
/// to it, from just the obstacles filed where it runs.
struct ObstacleBlocks {
    rects: Vec<Rect>,
    /// Filed by their extent in x, and in y.
    strips: [Strips; 2],
}

/// Obstacles filed in strips of equal width along one axis, each in every
/// strip it reaches into.
struct Strips {
    origin: f32,
    width: f32,
    filed: Vec<Vec<usize>>,
}

impl Strips {
    /// From where each obstacle starts and stops along the axis.
    fn new(extents: &[(f32, f32)]) -> Self {
        let (lo, hi) = extents.iter().fold(
            (f32::INFINITY, f32::NEG_INFINITY),
            |(lo, hi), &(min, max)| (lo.min(min), hi.max(max)),
        );
        // As many strips as obstacles: narrow enough that most of what a
        // line's strip holds reaches the line, while one that spans the
        // whole estate is still filed only that many times.
        let count = extents.len().max(1);
        let mut strips = Strips {
            origin: if lo <= hi { lo } else { 0.0 },
            width: ((hi - lo) / count as f32).max(1.0),
            filed: vec![Vec::new(); count],
        };
        for (index, &(min, max)) in extents.iter().enumerate() {
            for strip in strips.strip(min)..=strips.strip(max) {
                strips.filed[strip].push(index);
            }
        }
        strips
    }

    /// The strip `at` is in, or the nearest one to it.
    fn strip(&self, at: f32) -> usize {
        (((at - self.origin) / self.width).max(0.0) as usize).min(self.filed.len() - 1)
    }

    /// Every obstacle that reaches `at`, and maybe some that don't.
    fn at(&self, at: f32) -> &[usize] {
        &self.filed[self.strip(at)]
    }
}

impl ObstacleBlocks {
    fn new(obstacles: &[Rect]) -> Self {
        let rects: Vec<Rect> = obstacles
            .iter()
            .map(|rect| rect.inflate(CLEARANCE))
            .collect();
        let strips = [0, 1].map(|axis| {
            let extents: Vec<(f32, f32)> = rects
                .iter()
                .map(|rect| (rect.min[axis], rect.max[axis]))
                .collect();
            Strips::new(&extents)
        });
        ObstacleBlocks { rects, strips }
    }
}

/// `along`, already sorted, and `own` together, sorted, with values closer
/// than a hundredth of a unit taken as one.
fn lines(along: impl Iterator<Item = f32>, mut own: Vec<f32>) -> Vec<f32> {
    own.sort_by(f32::total_cmp);
    let mut own = own.into_iter().peekable();
    let mut values = Vec::new();
    for value in along {
        while let Some(before) = own.next_if(|own| own.total_cmp(&value).is_lt()) {
            values.push(before);
        }
        values.push(value);
    }
    values.extend(own);
    values.dedup_by(|a, b| (*a - *b).abs() < 0.01);
    values
}

fn index_of(lines: &[f32], value: f32) -> usize {
    lines
        .iter()
        .position(|line| (line - value).abs() < 0.01)
        .expect("every port is on a grid line")
}

/// What a search writes down, kept from one link to the next.
///
/// A grid has a cell for every pair of lines, so it grows with the square of
/// what is on screen, while a search only visits the few cells near its way
/// through. Rather than allocate and clear a grid's worth of memory for each
/// link, every entry is stamped with the search that wrote it, and an entry
/// with an older stamp reads as never written.
///
/// States are numbered in 32 bits, which is room for a grid of a billion
/// points, far beyond what fits on a screen.
#[derive(Default)]
struct Scratch {
    /// The current search, which no entry is stamped with until it writes.
    search: u32,
    /// Per obstacle: when it was found to be one the route goes around.
    avoided: Vec<u32>,
    /// Per obstacle, across and up and down: the steps that reach into it.
    reaching: Vec<[Reaching; 2]>,
    /// Per row of the grid, and per column: when the steps along it were
    /// worked out, which is the first time the search comes to it.
    worked_out: [Vec<u32>; 2],
    /// Per point: when the step after it in x, and in y, was found to pass
    /// through a block.
    blocked: Vec<[u32; 2]>,
    /// Per state, together so that a visit touches one place in memory.
    states: Vec<Visit>,
}

/// The steps along a line that reach into an obstacle: from `start` to
/// before `end`, found in search `found`.
#[derive(Default, Clone, Copy)]
struct Reaching {
    found: u32,
    start: u32,
    end: u32,
}

#[derive(Default, Clone, Copy)]
struct Visit {
    /// When it was reached, and then how cheaply and from where.
    reached: u32,
    came_from: u32,
    cost: f32,
    /// When the cheapest way to it was settled.
    closed: u32,
}

/// What comes before a state a route starts at.
const NOWHERE: u32 = u32::MAX;

impl Scratch {
    /// Start a search among `obstacles`, going around the ones in `avoid`.
    fn begin(&mut self, obstacles: usize, avoid: &[usize]) {
        self.search = self.search.wrapping_add(1);
        if self.search == 0 {
            // Every stamp has been used: start again from nothing.
            *self = Scratch {
                search: 1,
                ..Scratch::default()
            };
        }
        if self.avoided.len() < obstacles {
            self.avoided.resize(obstacles, 0);
            self.reaching.resize(obstacles, [Reaching::default(); 2]);
        }
        for &index in avoid {
            self.avoided[index] = self.search;
        }
    }

    /// Of `lines`, those alongside what the route goes around.
    fn kept<'a>(&'a self, lines: &'a [(f32, usize)]) -> impl Iterator<Item = f32> + 'a {
        lines
            .iter()
            .filter(|&&(_, obstacle)| self.avoided[obstacle] == self.search)
            .map(|&(value, _)| value)
    }

    /// Make room for the search's grid of `nx` by `ny` points.
    fn grid(&mut self, nx: usize, ny: usize) {
        let cells = nx * ny;
        assert!(cells * 4 < NOWHERE as usize, "a grid too large to search");
        for (worked_out, lines) in self.worked_out.iter_mut().zip([ny, nx]) {
            if worked_out.len() < lines {
                worked_out.resize(lines, 0);
            }
        }
        if self.blocked.len() < cells {
            self.blocked.resize(cells, [0; 2]);
        }
        if self.states.len() < cells * 4 {
            self.states.resize(cells * 4, Visit::default());
        }
    }

    /// Whether the steps along `line` (a row for `axis` 0, a column for 1)
    /// are yet to be worked out in this search, which they will be now.
    fn work_out(&mut self, axis: usize, line: usize) -> bool {
        let first = self.worked_out[axis][line] != self.search;
        if first {
            self.worked_out[axis][line] = self.search;
        }
        first
    }

    /// The steps along `axis` that reach into an obstacle, found by `find`
    /// the first time they are asked for in a search.
    fn reaching(
        &mut self,
        obstacle: usize,
        axis: usize,
        find: impl FnOnce() -> std::ops::Range<usize>,
    ) -> std::ops::Range<usize> {
        let reaching = &mut self.reaching[obstacle][axis];
        if reaching.found != self.search {
            let steps = find();
            *reaching = Reaching {
                found: self.search,
                start: steps.start as u32,
                end: steps.end as u32,
            };
        }
        reaching.start as usize..reaching.end as usize
    }

    fn block(&mut self, cell: usize, axis: usize) {
        self.blocked[cell][axis] = self.search;
    }

    fn is_blocked(&self, cell: usize, axis: usize) -> bool {
        self.blocked[cell][axis] == self.search
    }

    fn cost(&self, state: u32) -> f32 {
        let visit = &self.states[state as usize];
        if visit.reached == self.search {
            visit.cost
        } else {
            f32::INFINITY
        }
    }

    fn reach(&mut self, state: u32, cost: f32, came_from: u32) {
        let visit = &mut self.states[state as usize];
        visit.reached = self.search;
        visit.cost = cost;
        visit.came_from = came_from;
    }

    fn came_from(&self, state: u32) -> Option<u32> {
        let visit = &self.states[state as usize];
        (visit.reached == self.search && visit.came_from != NOWHERE).then_some(visit.came_from)
    }

    /// Settle `state`, unless it was already: then `false`.
    fn close(&mut self, state: u32) -> bool {
        let visit = &mut self.states[state as usize];
        let open = visit.closed != self.search;
        visit.closed = self.search;
        open
    }
}

/// A place in the search's queue: a state, and what a route through it costs
/// at the least. Ordered by that cost, then by state, so the search always
/// goes the same way. Costs are never negative, and a non-negative `f32`'s
/// bits order the same as its value, so the two fit one integer.
fn queued(cost: f32, state: u32) -> Reverse<u64> {
    debug_assert!(cost >= 0.0);
    Reverse(u64::from(cost.to_bits()) << 32 | u64::from(state))
}

/// The route for one link, as the points where it starts, turns and stops.
/// `None` when there is no way through.
#[cfg(test)]
fn route(obstacles: &[Rect], request: &Request) -> Option<Vec<Vec2>> {
    let lines = ObstacleLines::new(obstacles);
    let blocks = ObstacleBlocks::new(obstacles);
    route_with(&mut Scratch::default(), &lines, &blocks, request)
}

fn route_with(
    scratch: &mut Scratch,
    along: &ObstacleLines,
    blocks: &ObstacleBlocks,
    request: &Request,
) -> Option<Vec<Vec2>> {
    // Lines alongside everything it goes around and its own ends, and through
    // its ports.
    scratch.begin(blocks.rects.len(), &request.avoid);
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for rect in [&request.from.bounds, &request.to.bounds] {
        xs.extend([rect.min.x - LINE, rect.max.x + LINE]);
        ys.extend([rect.min.y - LINE, rect.max.y + LINE]);
    }
    for port in request.from.ports.iter().chain(&request.to.ports) {
        xs.push(port.at.x);
        ys.push(port.at.y);
    }
    let (xs, ys) = (
        lines(scratch.kept(&along.xs), xs),
        lines(scratch.kept(&along.ys), ys),
    );
    let (nx, ny) = (xs.len(), ys.len());
    let point = |ix: usize, iy: usize| Vec2::new(xs[ix], ys[iy]);
    let state = |ix: usize, iy: usize, heading: Heading| ((iy * nx + ix) * 4 + heading) as u32;

    // Which steps of the grid pass through a block: axis 0 for the step from
    // a point to the one after it in x, axis 1 in y. A block is anything the
    // link goes around, and its own ends, which it may come right up to but
    // not cross. The steps along a row, or a column, are worked out the first
    // time the search comes to it.
    scratch.grid(nx, ny);
    let ends = [request.from.bounds, request.to.bounds];
    // The lines strictly inside `lo..hi`, and the steps between lines that
    // reach into it: from the line before the first of them to the last.
    let reaching = |lines: &[f32], lo: f32, hi: f32| {
        let inside = lines.partition_point(|&v| v <= lo)..lines.partition_point(|&v| v < hi);
        inside.start.saturating_sub(1)..inside.end.min(lines.len() - 1)
    };
    let work_out = |scratch: &mut Scratch, axis: usize, line: usize| {
        // Across a row, or up and down a column, and where the line is on the
        // other axis.
        let (steps, other, at) = if axis == 0 {
            (&xs, 1, ys[line])
        } else {
            (&ys, 0, xs[line])
        };
        let crosses = |block: &Rect| block.min[other] < at && at < block.max[other];
        let steps_into = |block: &Rect| reaching(steps, block.min[axis], block.max[axis]);
        let block = |scratch: &mut Scratch, steps: std::ops::Range<usize>| {
            for along in steps {
                let (ix, iy) = if axis == 0 {
                    (along, line)
                } else {
                    (line, along)
                };
                scratch.block(iy * nx + ix, axis);
            }
        };
        for &index in blocks.strips[other].at(at) {
            let rect = &blocks.rects[index];
            if scratch.avoided[index] == scratch.search && crosses(rect) {
                let steps = scratch.reaching(index, axis, || steps_into(rect));
                block(scratch, steps);
            }
        }
        for end in ends.iter().filter(|end| crosses(end)) {
            block(scratch, steps_into(end));
        }
    };
    let open = |scratch: &mut Scratch, ix: usize, iy: usize, heading: Heading| {
        let (ix, iy, axis) = match heading {
            0 => (ix, iy, 0),
            1 => (ix - 1, iy, 0),
            2 => (ix, iy, 1),
            _ => (ix, iy - 1, 1),
        };
        let line = if axis == 0 { iy } else { ix };
        if scratch.work_out(axis, line) {
            work_out(scratch, axis, line);
        }
        !scratch.is_blocked(iy * nx + ix, axis)
    };
    let step = |ix: usize, iy: usize, heading: Heading| {
        let (dx, dy) = STEPS[heading];
        let (jx, jy) = (ix as i32 + dx, iy as i32 + dy);
        (jx >= 0 && jy >= 0 && (jx as usize) < nx && (jy as usize) < ny)
            .then_some((jx as usize, jy as usize))
    };

    let mut heap = BinaryHeap::new();
    // The search state at each port, heading out of its side or, `inward`,
    // into it.
    let states = |ports: &[Port], inward: bool| -> Vec<u32> {
        ports
            .iter()
            .map(|port| {
                let heading = port.side.heading();
                let heading = if inward { reverse(heading) } else { heading };
                state(index_of(&xs, port.at.x), index_of(&ys, port.at.y), heading)
            })
            .collect()
    };
    // A route starts at a port, heading out of its side, and nothing comes
    // before it.
    let starts = states(&request.from.ports, false);
    for &start in &starts {
        scratch.reach(start, 0.0, NOWHERE);
        heap.push(queued(0.0, start));
    }
    // And arrives straight into the side it ends on.
    let arrivals = states(&request.to.ports, true);

    // What is left to pay from a point, heading one way, to the nearest way
    // in, at the least: the distance there and the turns it takes to arrive
    // heading into it. This steers the search toward the far end without
    // ever making it miss a cheaper route, and counting the turns keeps it
    // from trying every way that is only as short as the distance.
    let targets: Vec<(Vec2, Heading)> = request
        .to
        .ports
        .iter()
        .map(|port| (port.at, reverse(port.side.heading())))
        .collect();
    let ahead = |at: Vec2, heading: Heading| {
        targets
            .iter()
            .map(|&(target, arriving)| {
                (target - at).abs().element_sum() + BEND * turns(at, heading, target, arriving)
            })
            .fold(f32::INFINITY, f32::min)
    };

    let mut arrived = None;
    while let Some(Reverse(key)) = heap.pop() {
        let current = key as u32;
        if !scratch.close(current) {
            continue;
        }
        if arrivals.contains(&current) {
            arrived = Some(current);
            break;
        }
        let so_far = scratch.cost(current);
        let heading = current as usize % 4;
        let cell = current as usize / 4;
        let (ix, iy) = (cell % nx, cell / nx);
        let leaving = starts.contains(&current);
        for next_heading in 0..4 {
            // Straight out of the side it starts on, and never back on itself.
            if next_heading == reverse(heading) || leaving && next_heading != heading {
                continue;
            }
            let Some((jx, jy)) = step(ix, iy, next_heading) else {
                continue;
            };
            if !open(scratch, ix, iy, next_heading) {
                continue;
            }
            let (a, b) = (point(ix, iy), point(jx, jy));
            let turn = if next_heading == heading { 0.0 } else { BEND };
            let next = state(jx, jy, next_heading);
            let total = so_far + a.distance(b) + turn;
            if total < scratch.cost(next) {
                scratch.reach(next, total, current);
                heap.push(queued(total + ahead(b, next_heading), next));
            }
        }
    }

    let arrived = arrived?;
    let mut points = Vec::new();
    let mut current = arrived;
    loop {
        let cell = current as usize / 4;
        points.push(point(cell % nx, cell / nx));
        match scratch.came_from(current) {
            None => break,
            Some(previous) => current = previous,
        }
    }
    points.reverse();

    let start = starts.iter().position(|&start| start == current)?;
    let end = arrivals.iter().position(|&arrival| arrival == arrived)?;
    points.insert(0, request.from.ports[start].tip);
    points.push(request.to.ports[end].tip);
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
///
/// Each link's search is its own, so they are shared out over bevy's compute
/// threads, each with a scratch of its own. Thread `t` of `n` takes every
/// `n`th link from the `t`th, which spreads the long searches more evenly than
/// handing each thread a run of links next to one another would.
pub fn route_all(obstacles: &[Rect], requests: &[Request]) -> Vec<Option<Vec<Vec2>>> {
    let along = &ObstacleLines::new(obstacles);
    let blocks = &ObstacleBlocks::new(obstacles);
    let pool = ComputeTaskPool::get_or_init(TaskPool::default);
    let threads = pool.thread_num().clamp(1, requests.len().max(1));
    let shares = pool.scope(|scope| {
        for first in 0..threads {
            scope.spawn(async move {
                let mut scratch = Scratch::default();
                requests
                    .iter()
                    .skip(first)
                    .step_by(threads)
                    .map(|request| route_with(&mut scratch, along, blocks, request))
                    .collect::<Vec<_>>()
            });
        }
    });
    // Back in the order of the requests.
    let mut shares: Vec<_> = shares.into_iter().map(Vec::into_iter).collect();
    let mut routes: Vec<Option<Vec<Vec2>>> = (0..requests.len())
        .map(|index| shares[index % threads].next().flatten())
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
    runs.sort_by_key(|run| (run.across, FloatOrd(run.at), FloatOrd(run.lo), run.route));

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
                let Some(points) = &mut routes[run.route] else {
                    continue;
                };
                for point in &mut points[run.index..run.index + 2] {
                    if run.across {
                        point.y += offset;
                    } else {
                        point.x += offset;
                    }
                }
            }
        }
        first = last;
    }
}

#[cfg(test)]
mod test_estate_route {
    use super::*;

    /// A node-sized end at `center`, with a port on every side.
    fn node(center: Vec2) -> End {
        let bounds = Rect::from_center_half_size(center, Vec2::splat(50.0));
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

    /// Whether the stretch from `a` to `b`, which runs across or up and down,
    /// passes through the inside of `rect`.
    fn cuts(rect: Rect, a: Vec2, b: Vec2) -> bool {
        a.min(b).cmplt(rect.max).all() && a.max(b).cmpgt(rect.min).all()
    }

    fn straight(points: &[Vec2]) -> bool {
        points
            .windows(2)
            .all(|pair| pair[0].x == pair[1].x || pair[0].y == pair[1].y)
    }

    #[test]
    fn a_links_own_lines_are_merged_into_the_sorted_ones_in_order() {
        let along = [-40.0, 0.0, 10.0, 10.005, 50.0];
        let own = vec![60.0, -50.0, 10.0, 49.999, 0.0, -40.0];
        assert_eq!(
            lines(along.into_iter(), own),
            [-50.0, -40.0, 0.0, 10.0, 49.999, 60.0]
        );
        assert_eq!(lines([].into_iter(), vec![2.0, 1.0]), [1.0, 2.0]);
        assert_eq!(lines([1.0, 2.0].into_iter(), vec![]), [1.0, 2.0]);
    }

    #[test]
    fn a_line_finds_every_obstacle_that_reaches_it_in_its_strip() {
        // Small and large, overlapping, nested, and one that spans the rest.
        let extents = [
            (0.0, 10.0),
            (5.0, 6.0),
            (-300.0, 900.0),
            (40.0, 41.0),
            (100.0, 400.0),
            (120.0, 130.0),
            (880.0, 900.0),
        ];
        let strips = Strips::new(&extents);
        // Before, after, on and between every edge.
        let mut ats: Vec<f32> = extents.iter().flat_map(|&(lo, hi)| [lo, hi]).collect();
        ats.extend((-400..1000).map(|at| at as f32 + 0.5));
        for at in ats {
            for (index, &(lo, hi)) in extents.iter().enumerate() {
                if lo <= at && at <= hi {
                    assert!(strips.at(at).contains(&index), "{index} at {at}");
                }
            }
        }
        assert!(Strips::new(&[]).at(3.0).is_empty());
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
        let wall = Rect::from_corners(Vec2::new(100.0, -200.0), Vec2::new(200.0, 200.0));
        let request = Request {
            from: node(Vec2::ZERO),
            to: node(Vec2::new(300.0, 0.0)),
            avoid: vec![0],
        };
        let points = route(&[wall], &request).unwrap();
        assert!(straight(&points), "{points:?}");
        let grown = wall.inflate(CLEARANCE);
        for pair in points.windows(2) {
            assert!(!cuts(grown, pair[0], pair[1]), "{points:?}");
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
    fn turns_never_overcounts_and_steps_never_lower_it_by_more_than_they_cost() {
        // Every point of a small grid, every heading, into the middle of it
        // every way: the fewest turns found by trying, against `turns`.
        const R: i32 = 4;
        let target = IVec2::ZERO;
        let at = |p: IVec2| p.as_vec2();
        let inside = |p: IVec2| p.x.abs() <= R && p.y.abs() <= R;
        for arriving in 0..4 {
            // The fewest turns to the target from each state, worked out
            // backwards from it, a turn at a time.
            let mut fewest = std::collections::HashMap::new();
            let mut queue = std::collections::VecDeque::new();
            // Arriving is a step into the target heading `arriving`.
            fewest.insert((target, arriving), 0);
            queue.push_back((target, arriving));
            while let Some((p, heading)) = queue.pop_front() {
                let so_far = fewest[&(p, heading)];
                // Which states step into this one: from the point behind it,
                // heading the same way (no turn) or any way but back (a turn).
                let (dx, dy) = STEPS[heading];
                let behind = p - IVec2::new(dx, dy);
                if !inside(behind) {
                    continue;
                }
                for before in 0..4 {
                    if before == reverse(heading) {
                        continue;
                    }
                    let turns = so_far + usize::from(before != heading);
                    let state = (behind, before);
                    if fewest.get(&state).is_none_or(|&known| turns < known) {
                        fewest.insert(state, turns);
                        if before == heading {
                            queue.push_front(state);
                        } else {
                            queue.push_back(state);
                        }
                    }
                }
            }
            for x in -R..=R {
                for y in -R..=R {
                    let p = IVec2::new(x, y);
                    for heading in 0..4 {
                        let guess = turns(at(p), heading, at(target), arriving);
                        if let Some(&fewest) = fewest.get(&(p, heading)) {
                            assert!(guess <= fewest as f32, "{p} {heading} -> {arriving}");
                        }
                        // A step costs a turn if it turns, and lowers the
                        // guess by no more than that.
                        for next in 0..4 {
                            if next == reverse(heading) {
                                continue;
                            }
                            let (dx, dy) = STEPS[next];
                            let q = p + IVec2::new(dx, dy);
                            let cost = if next == heading { 0.0 } else { 1.0 };
                            let after = turns(at(q), next, at(target), arriving);
                            assert!(guess <= cost + after, "{p} {heading} -> {q} {next}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn there_is_no_route_out_of_a_box_that_is_shut() {
        let around = Rect::from_corners(Vec2::splat(-300.0), Vec2::splat(300.0));
        let inside = Rect::from_corners(Vec2::splat(-250.0), Vec2::splat(250.0));
        // A wall all the way round, as four obstacles.
        let walls = [
            Rect::from_corners(around.min, Vec2::new(around.max.x, inside.min.y)),
            Rect::from_corners(Vec2::new(around.min.x, inside.max.y), around.max),
            Rect::from_corners(around.min, Vec2::new(inside.min.x, around.max.y)),
            Rect::from_corners(Vec2::new(inside.max.x, around.min.y), around.max),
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
    fn a_link_is_routed_as_if_it_were_the_only_one() {
        // The first link has to go around the wall, the second may go through
        // it: what the first search wrote down is not in the second's way.
        let wall = Rect::from_corners(Vec2::new(100.0, -200.0), Vec2::new(200.0, 200.0));
        // Far off, in line with the wall across and up and down, so that both
        // links are searched over the same grid lines.
        let above = Rect::from_corners(Vec2::new(100.0, 1000.0), Vec2::new(200.0, 1100.0));
        let beside = Rect::from_corners(Vec2::new(2000.0, -200.0), Vec2::new(2100.0, 200.0));
        let obstacles = [wall, above, beside];
        let around = Request {
            from: node(Vec2::ZERO),
            to: node(Vec2::new(300.0, 0.0)),
            avoid: vec![0, 1, 2],
        };
        let through = Request {
            avoid: vec![1, 2],
            ..around.clone()
        };
        let routes = route_all(&obstacles, &[around.clone(), through.clone()]);
        assert_eq!(routes[0], route(&obstacles, &around));
        assert_eq!(routes[1], route(&obstacles, &through));
        assert_eq!(
            routes[1],
            Some(vec![Vec2::new(58.0, 0.0), Vec2::new(242.0, 0.0)])
        );
    }

    #[test]
    fn the_same_picture_gets_the_same_routes() {
        let obstacles = [
            Rect::from_corners(Vec2::new(100.0, -80.0), Vec2::new(200.0, 80.0)),
            Rect::from_corners(Vec2::new(250.0, 150.0), Vec2::new(350.0, 250.0)),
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
