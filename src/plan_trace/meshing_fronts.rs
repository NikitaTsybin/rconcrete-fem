//! Construct regular cells at slab supports before triangulating the span.
use super::{Point, NODE_TOL};
use mini_fem::geo::{Contains, Distance, Euclidean, Intersects, Line, Polygon};
use rstar::{primitives::Line as IndexedLine, PointDistance, RTree, RTreeObject, AABB};
use spade::{handles::FixedVertexHandle, ConstrainedDelaunayTriangulation, Point2, Triangulation};
use std::collections::{HashSet, VecDeque};

pub(crate) enum Column {
    Axis { center: Point, angle: f64, z: f64 },
    RigidBoundary { points: Vec<Point>, z: f64 },
}

impl Column {
    pub(super) fn z(&self) -> f64 {
        match *self {
            Self::Axis { z, .. } | Self::RigidBoundary { z, .. } => z,
        }
    }
}

type Cdt = ConstrainedDelaunayTriangulation<Point2<f64>>;

const SUPPORT_CLEARANCE_RATIO: f64 = 0.48;
pub(super) const TRANSITION_CLEARANCE_RATIO: f64 = 0.62;

fn offset(p: Point, v: Point, scale: f64) -> Point {
    [p[0] + v[0] * scale, p[1] + v[1] * scale]
}

fn delta(a: Point, b: Point) -> Point {
    [b[0] - a[0], b[1] - a[1]]
}

fn near(a: Point, b: Point) -> bool {
    let [x, y] = delta(a, b);
    x.hypot(y) <= NODE_TOL
}

fn sides([a, b, c, d]: [Point; 4]) -> [[Point; 2]; 4] {
    [[a, b], [b, c], [c, d], [d, a]]
}

struct Front {
    edge: [Point; 2],
    advance: Point,
    step: f64,
}

impl Front {
    // A short transverse return at the edge of a punching contour does
    // not imply a small pitch in the span. Resume from its outer edge
    // with the normal support pitch, keeping the two existing vertices.
    fn restart(corners: [Point; 4], step: f64) -> Option<Self> {
        let [a, _, c, d] = corners;
        let advance = delta(a, d);
        let depth = advance[0].hypot(advance[1]);
        let [x, y] = delta(c, d);
        let width = x.hypot(y);
        if !(0.40 * step..0.50 * step).contains(&depth) || width < 0.5 * step {
            return None;
        }
        let pitch = (0.75 * step).min(1.6 * width);
        Some(Self {
            edge: [c, d],
            advance: advance.map(|s| s * pitch / depth),
            step,
        })
    }

    fn corners(&self) -> [Point; 4] {
        let [a, b] = self.edge;
        [
            a,
            b,
            offset(b, self.advance, 1.),
            offset(a, self.advance, 1.),
        ]
    }

    fn extend(queue: &mut VecDeque<Self>, corners: [Point; 4], step: f64, sides: &[usize]) {
        for &i in sides {
            let [a, b, _, d] = std::array::from_fn(|j| corners[(i + j) % 4]);
            let [u, v] = delta(a, b);
            let advance = delta(d, a);
            let depth = advance[0].hypot(advance[1]);
            // A short facet can seed a cell against the support. Wider
            // neighbouring fronts fill the span beyond such local patches.
            if u.hypot(v).min(depth) < 0.5 * step {
                continue;
            }
            queue.push_back(Self {
                edge: [a, b],
                advance,
                step,
            });
        }
    }
}

struct Cell {
    corners: [Point; 4],
    axes: [Point; 2],
    lengths: [f64; 2],
}

impl Cell {
    fn new(corners: [Point; 4]) -> Self {
        let axes = [delta(corners[0], corners[1]), delta(corners[0], corners[3])];
        let lengths = axes.map(|[x, y]| x.hypot(y));
        Self {
            corners,
            axes: std::array::from_fn(|i| axes[i].map(|x| x / lengths[i])),
            lengths,
        }
    }

    fn covers(&self, point: Point, margin: f64) -> bool {
        let d = delta(self.corners[0], point);
        self.axes.iter().zip(self.lengths).all(|([x, y], length)| {
            let s = x * d[0] + y * d[1];
            (-margin..=length + margin).contains(&s)
        })
    }

    fn bounds(&self, margin: f64) -> AABB<Point> {
        let b = AABB::from_points(&self.corners);
        AABB::from_corners(b.lower().map(|x| x - margin), b.upper().map(|x| x + margin))
    }

    fn area(&self) -> f64 {
        self.lengths[0] * self.lengths[1]
    }
}

impl RTreeObject for Cell {
    type Envelope = AABB<Point>;

    fn envelope(&self) -> Self::Envelope {
        self.bounds(NODE_TOL)
    }
}

#[derive(Default)]
pub(super) struct Cells(RTree<Cell>, f64);

impl Cells {
    pub(super) fn covers(&self, p: Point) -> bool {
        self.triangle_area(p).is_some()
    }

    pub(super) fn covers_with_margin(&self, p: Point, margin: f64) -> bool {
        let reach = std::f64::consts::SQRT_2 * margin;
        self.0
            .locate_in_envelope_intersecting(&AABB::from_corners(
                p.map(|x| x - reach),
                p.map(|x| x + reach),
            ))
            .any(|cell| cell.covers(p, margin))
    }

    pub(super) fn triangle_area(&self, p: Point) -> Option<f64> {
        self.0
            .locate_in_envelope_intersecting(&AABB::from_point(p))
            .find(|cell| cell.covers(p, NODE_TOL))
            .map(|cell| cell.area() * 0.5 * (1. + 1e-8))
    }

    pub(super) fn max_triangle_area(&self) -> f64 {
        self.1
    }

    // A full shared side has no gap to mesh. The opposite edge of a
    // narrow neighbour must not block the continuation of the same row.
    fn adjacent_clearance(&self, cell: &Cell, margin: f64) -> f64 {
        let sides_here = sides(cell.corners);
        self.0
            .locate_in_envelope_intersecting(&cell.envelope())
            .fold(margin, |limit, other| {
                if other.lengths[0].min(other.lengths[1]) >= limit + NODE_TOL {
                    return limit;
                }
                for (i, edge) in sides(other.corners).into_iter().enumerate() {
                    let depth = other.lengths[1 - i % 2];
                    if depth < limit + NODE_TOL
                        && sides_here.iter().any(|&side| same_edge(side, edge))
                    {
                        return limit.min(0.95 * depth);
                    }
                }
                limit
            })
    }

    fn insert(&mut self, cell: Cell) {
        self.1 = self.1.max(cell.area() * 0.5 * (1. + 1e-8));
        self.0.insert(cell);
    }
}

// At a staggered seam the two halves of a good quad need not be equal.
// Keep only these exact CDT triangles out of the centroid refinement pass.
// If refinement changes a face, its new vertex triple must qualify normally.
#[derive(Default)]
pub(super) struct Seams {
    faces: HashSet<[usize; 3]>,
    pub(super) max_area: f64,
}

impl Seams {
    pub(super) fn contains(&self, mut face: [usize; 3]) -> bool {
        face.sort_unstable();
        self.faces.contains(&face)
    }
}

pub(super) fn close_seams(
    cdt: &mut Cdt,
    cells: &Cells,
    spacing_at: impl Fn(Point) -> Option<f64>,
) -> Seams {
    let mut seams = Seams::default();
    if cells.0.size() == 0 {
        return seams;
    }
    let mut candidates = Vec::new();
    for edge in cdt.undirected_edges().filter(|e| !e.is_constraint_edge()) {
        let e = edge.as_directed();
        let r = e.rev();
        let (Some(c), Some(d)) = (e.opposite_vertex(), r.opposite_vertex()) else {
            continue;
        };
        let fixed = [e.next(), e.prev(), r.next(), r.prev()].map(|s| s.is_constraint_edge());
        if !(fixed[0] && fixed[2] || fixed[1] && fixed[3]) {
            continue;
        }
        // BC, CA, AD, DB are the perimeter. AB stays free for quad pairing.
        let vertices = [e.to(), c, e.from(), d];
        let xy = vertices.map(|v| {
            let p = v.position();
            [p.x, p.y]
        });
        let mid = |i: usize, j: usize| offset(xy[i], delta(xy[i], xy[j]), 0.5);
        if cells.covers(mid(0, 2)) {
            continue;
        }
        let aligned = (0..2).any(|i| {
            if !fixed[i] || !fixed[i + 2] {
                return false;
            }
            let [x, y] = delta(xy[i], xy[i + 1]);
            let [u, v] = delta(xy[i + 2], xy[(i + 3) % 4]);
            (x * v - y * u).abs() <= NODE_TOL * x.hypot(y)
                && (cells.covers(mid(i, i + 1)) || cells.covers(mid(i + 2, (i + 3) % 4)))
        });
        if !aligned {
            continue;
        }
        let score = super::super::quad_mesh::quality(xy);
        if score < 0.50 {
            continue;
        }
        let midpoint = mid(0, 2);
        let center = |i: usize| offset(midpoint, delta(midpoint, xy[i]), 1. / 3.);
        let Some(h) = spacing_at(center(1)) else {
            continue;
        };
        if spacing_at(center(3)) != Some(h)
            || sides(xy).iter().any(|&[a, b]| {
                let [x, y] = delta(a, b);
                !(0.55 * h..=1.15 * h).contains(&x.hypot(y))
            })
        {
            continue;
        }
        let [x, y] = delta(xy[0], xy[2]);
        let areas = [1, 3].map(|i| {
            let [u, v] = delta(xy[0], xy[i]);
            0.5 * (x * v - y * u).abs()
        });
        if areas[0] + areas[1] > 1.10 * h * h || areas[0].max(areas[1]) > 0.60 * h * h {
            continue;
        }
        candidates.push((score, vertices.map(|v| v.fix()), areas[0].max(areas[1])));
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, nodes, area) in candidates {
        let [a, b, c, d] = nodes.map(|v| v.index());
        let mut faces = [[a, b, c], [a, c, d]];
        for face in &mut faces {
            face.sort_unstable();
        }
        if faces.iter().any(|f| seams.faces.contains(f)) {
            continue;
        }
        // All four sides already exist, so no new vertex or geometric
        // intersection is introduced. Protect the pair from other matches.
        for i in 0..4 {
            let (p, q) = (nodes[i], nodes[(i + 1) % 4]);
            if !cdt.exists_constraint(p, q) {
                cdt.add_constraint(p, q);
            }
        }
        seams.faces.extend(faces);
        seams.max_area = seams.max_area.max(area * (1. + 1e-8));
    }
    seams
}

fn same_edge([a, b]: [Point; 2], [c, d]: [Point; 2]) -> bool {
    (near(a, c) && near(b, d)) || (near(a, d) && near(b, c))
}

fn interferes(side: [Point; 2], existing: [Point; 2], clearance: f64, min_sine: f64) -> bool {
    if same_edge(side, existing) {
        return false;
    }
    let [a, b] = side;
    let [c, d] = existing;
    let first = Line::new((a[0], a[1]), (b[0], b[1]));
    let second = Line::new((c[0], c[1]), (d[0], d[1]));
    if let Some((i, j)) =
        (0..2).find_map(|i| (0..2).find(|&j| near(side[i], existing[j])).map(|j| (i, j)))
    {
        let [ux, uy] = delta(side[i], side[1 - i]);
        let [vx, vy] = delta(existing[j], existing[1 - j]);
        // An offset edge almost tangent to an existing constraint leaves a
        // thin wedge at the shared corner, even without a proper crossing.
        return (ux * vx + uy * vy) > 0.
            && (ux * vy - uy * vx).abs() < min_sine * ux.hypot(uy) * vx.hypot(vy);
    }
    Euclidean.distance(&first, &second) < clearance
}

fn on_source(e: [Point; 2], source: &IndexedLine<Point>) -> bool {
    e.iter().all(|p| source.distance_2(p) <= NODE_TOL.powi(2))
}

type Lines = RTree<IndexedLine<Point>>;

fn on_wall([a, b]: [Point; 2], walls: &Lines) -> bool {
    walls
        .locate_within_distance(offset(a, delta(a, b), 0.5), NODE_TOL.powi(2))
        .any(|line| on_source([a, b], line))
}

// Follow an actual subdivision, never a projection onto the interior of an
// edge. This also works at a rotated support and at a T junction.
fn next_on_ray(lines: &Lines, p: Point, unit: Point) -> Option<f64> {
    lines
        .locate_within_distance(p, NODE_TOL.powi(2))
        .filter_map(|line| {
            let q = if near(p, line.from) {
                line.to
            } else if near(p, line.to) {
                line.from
            } else {
                return None;
            };
            let [x, y] = delta(p, q);
            let length = x * unit[0] + y * unit[1];
            (length > NODE_TOL && (x * unit[1] - y * unit[0]).abs() <= NODE_TOL)
                .then_some(length)
        })
        .min_by(f64::total_cmp)
}

// A segmented slab edge between two transverse supports already defines
// the pitch of the whole first row. Sweep its intervals along one support
// before competing fronts lock in independent pitches at the two corners.
struct Bay {
    base: Vec<Point>,
    direction: Point,
    depths: Vec<f64>,
    step: f64,
}

fn support_bays(
    initial: &[[Point; 2]],
    lines: &Lines,
    walls: &Lines,
    spacing_at: &impl Fn(Point) -> Option<f64>,
) -> Vec<Bay> {
    let mut bays = Vec::new();
    for &[a, b] in initial {
        if !on_wall([a, b], walls) {
            continue;
        }
        for (start, end) in [(a, b), (b, a)] {
            let [x, y] = delta(start, end);
            let length = x.hypot(y);
            if length <= NODE_TOL {
                continue;
            }
            let v = [x / length, y / length];
            for u in [[-v[1], v[0]], [v[1], -v[0]]] {
                let Some(first) = next_on_ray(lines, start, u) else {
                    continue;
                };
                let Some(h) = spacing_at(offset(offset(start, u, first / 2.), v, length / 2.))
                else {
                    continue;
                };
                let regular = |s: f64| (0.60 * h..=1.15 * h).contains(&s);
                if !regular(length) || !regular(first) {
                    continue;
                }
                let mut base = vec![start];
                let mut p = start;
                // Only local, uninterrupted runs. Stop at the first return,
                // even if it is a different kind of geometric constraint.
                for _ in 0..32 {
                    let Some(width) = next_on_ray(lines, p, u).filter(|&s| regular(s)) else {
                        break;
                    };
                    p = offset(p, u, width);
                    base.push(p);
                    if next_on_ray(lines, p, v).is_some() {
                        break;
                    }
                }
                let Some(far) = next_on_ray(lines, p, v) else {
                    continue;
                };
                if base.len() < 3 || !on_wall([p, offset(p, v, far)], walls) {
                    continue;
                }
                let mut depths = vec![0.];
                let mut q = start;
                let mut opposite = p;
                let mut reach = 0.;
                for _ in 0..32 {
                    let Some(d) = next_on_ray(lines, q, v).filter(|&s| regular(s)) else {
                        break;
                    };
                    let next = offset(q, v, d);
                    if !on_wall([q, next], walls) {
                        break;
                    }
                    let depth = depths.last().copied().unwrap() + d;
                    while reach + NODE_TOL < depth {
                        let Some(s) = next_on_ray(lines, opposite, v).filter(|&s| regular(s)) else {
                            break;
                        };
                        let target = offset(opposite, v, s);
                        if !on_wall([opposite, target], walls) {
                            break;
                        }
                        reach += s;
                        opposite = target;
                    }
                    if reach + NODE_TOL < depth {
                        break;
                    }
                    depths.push(depth);
                    q = next;
                    if next_on_ray(lines, q, u).is_some() {
                        break;
                    }
                }
                if depths.len() >= 3 {
                    bays.push(Bay {
                        base,
                        direction: v,
                        depths,
                        step: h,
                    });
                }
            }
        }
    }
    // Prefer a full-sized pitch over a short subdivision at a return.
    bays.sort_by(|a, b| {
        let pitch = |bay: &Bay| {
            bay.depths.last().copied().unwrap() / (bay.depths.len() - 1) as f64 / bay.step
        };
        (pitch(a) - 1.).abs().total_cmp(&(pitch(b) - 1.).abs())
    });
    bays
}

fn join_parallel_edge(
    corners: [Point; 4],
    edges: &RTree<IndexedLine<Point>>,
    step: f64,
    at_support: bool,
) -> [Point; 4] {
    let [a, b, _, d] = corners;
    let [u, v] = delta(a, b);
    let width = u.hypot(v);
    let advance = delta(a, d);
    let depth = advance[0].hypot(advance[1]);
    let limit = (1.5 * depth).min(1.20 * step);
    let bounds = AABB::from_points(&[a, b, offset(a, advance, 1.5), offset(b, advance, 1.5)]);
    let along = |p: Point, q: Point| {
        let d = delta(p, q);
        (u * d[0] + v * d[1]) / width
    };
    let advance_to = |p: Point| {
        let d = delta(a, p);
        (advance[0] * d[0] + advance[1] * d[1]) / depth
    };
    let joined = edges
        .locate_in_envelope_intersecting(&bounds)
        .filter_map(|line| {
            let (from, to) = if along(line.from, line.to) > 0. {
                (line.from, line.to)
            } else {
                (line.to, line.from)
            };
            let gap = advance_to(from);
            (((0.60 * depth).max(0.5 * step)..=limit).contains(&gap)
                && along(a, from).abs() <= NODE_TOL
                && along(b, to).abs() <= NODE_TOL
                && (advance_to(to) - gap).abs() <= NODE_TOL)
                .then_some((gap, [a, b, to, from]))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, cell)) = joined {
        return cell;
    }
    // Continue along a segmented free edge or a neighbouring row using
    // its actual pitch. Never move just one corner of a rectangular cell.
    let unit = advance.map(|x| x / depth);
    for p in [a, b] {
        if let Some(s) = next_on_ray(edges, p, unit) {
            // Short returns at a wall end can bound one compact cell.
            // Front::extend prevents copying such a pitch into the span.
            let minimum = if at_support {
                (0.40 * step).max(0.5 * width)
            } else {
                0.60 * step
            };
            if (minimum..=(1.15 * step).min(2. * width)).contains(&s) {
                return [a, b, offset(b, unit, s), offset(a, unit, s)];
            }
        }
    }
    corners
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Support,
    Bay,
    Exterior,
    Advance,
}

pub(super) fn build<'a>(
    cdt: &mut Cdt,
    region: &Polygon<f64>,
    origin: Point,
    walls: impl Iterator<Item = [Point; 2]>,
    columns: impl Iterator<Item = &'a Column>,
    seed_exterior: bool,
    max_nodes: usize,
    spacing_at: impl Fn(Point) -> Option<f64>,
    mut insert_node: impl FnMut(&mut Cdt, Point) -> Result<FixedVertexHandle, String>,
) -> Result<Cells, String> {
    let local = |p| delta(origin, p);
    let mut axes = Vec::new();
    let mut sources = walls
        .map(|e| {
            let [a, b] = e.map(local);
            (IndexedLine::new(a, b), false)
        })
        .collect::<Vec<_>>();
    for column in columns {
        match column {
            &Column::Axis { center, angle, .. } => {
                if region.intersects(&mini_fem::geo::Point::new(center[0], center[1])) {
                    axes.push((local(center), angle));
                }
            }
            Column::RigidBoundary { points, .. } => {
                let closed = points.len() > 2;
                sources.extend(
                    points
                        .iter()
                        .zip(points.iter().cycle().skip(1))
                        .take(if closed { points.len() } else { 1 })
                        .map(|(&a, &b)| (IndexedLine::new(local(a), local(b)), closed)),
                );
            }
        }
    }
    let support_lines = RTree::bulk_load(sources.iter().map(|(line, _)| line.clone()).collect());
    let exterior = RTree::bulk_load(
        region
            .exterior()
            .lines()
            .filter(|_| seed_exterior)
            .map(|line| {
                IndexedLine::new(
                    local([line.start.x, line.start.y]),
                    local([line.end.x, line.end.y]),
                )
            })
            .collect(),
    );
    let footprint_lines = RTree::bulk_load(
        sources
            .iter()
            .filter(|(_, closed)| *closed)
            .map(|(line, _)| line.clone())
            .collect(),
    );
    let initial = cdt
        .undirected_edges()
        .filter(|e| e.is_constraint_edge())
        .map(|e| {
            e.vertices().map(|v| {
                let p = v.position();
                [p.x, p.y]
            })
        })
        .collect::<Vec<_>>();
    let mut points = RTree::bulk_load(
        cdt.vertices()
            .map(|v| [v.position().x, v.position().y])
            .collect(),
    );
    let mut edges = RTree::bulk_load(
        initial
            .iter()
            .map(|&[a, b]| IndexedLine::new(a, b))
            .collect(),
    );
    let bays = support_bays(&initial, &edges, &support_lines, &spacing_at);
    let mut cells = Cells::default();
    let mut place = |cdt: &mut Cdt,
                     mut corners: [Point; 4],
                     step: f64,
                     row: Row|
     -> Result<Option<[Point; 4]>, String> {
        // A perpendicular perimeter segment describes its own subdivision,
        // not the depth to propagate down the entire first strip. Keep the
        // nominal depth here and let the corner itself become a transition.
        if matches!(row, Row::Support | Row::Advance) {
            corners = join_parallel_edge(corners, &edges, step, row == Row::Support);
        }
        corners = corners.map(|p| {
            points
                .nearest_neighbor(&p)
                .filter(|&&q| near(p, q))
                .copied()
                .unwrap_or(p)
        });
        let center = offset(corners[0], delta(corners[0], corners[2]), 0.5);
        let world = offset(origin, center, 1.);
        if !region.contains(&mini_fem::geo::Point::new(world[0], world[1]))
            || spacing_at(center) != Some(step)
            || cells.covers(center)
        {
            return Ok(None);
        }
        let cell = Cell::new(corners);
        // Leave room for the transition elements when an advancing row cannot
        // share an edge with the next region. The support cells stay local.
        let shortest = cell.lengths[0].min(cell.lengths[1]);
        let margin = if row == Row::Support {
            SUPPORT_CLEARANCE_RATIO * shortest
        } else {
            (TRANSITION_CLEARANCE_RATIO * step).min(0.85 * shortest)
        };
        let min_sine = if row == Row::Support { 0.25 } else { 0.34 };
        let bounds = cell.bounds(margin);
        let blocked = |gap| {
            points
                .locate_in_envelope_intersecting(&bounds)
                .any(|&p| cell.covers(p, gap) && !corners.iter().any(|&q| near(p, q)))
                || edges.locate_in_envelope_intersecting(&bounds).any(|e| {
                    sides(corners)
                        .into_iter()
                        .any(|side| interferes(side, [e.from, e.to], gap, min_sine))
                })
        };
        if blocked(margin) {
            if !matches!(row, Row::Advance | Row::Exterior) {
                return Ok(None);
            }
            let adjusted = cells.adjacent_clearance(&cell, margin).max(0.37 * step);
            if adjusted >= margin || blocked(adjusted) {
                return Ok(None);
            }
        }
        if cdt.num_vertices() + corners.len() > max_nodes {
            return Ok(None);
        }
        if sides(corners).into_iter().any(|[a, b]| {
            cdt.intersects_constraint(Point2::new(a[0], a[1]), Point2::new(b[0], b[1]))
        }) {
            return Ok(None);
        }
        let mut handles = Vec::with_capacity(4);
        for p in corners {
            let handle = insert_node(cdt, offset(origin, p, 1.))?;
            let actual = cdt.vertex(handle).position();
            let actual = [actual.x, actual.y];
            if points
                .nearest_neighbor(&actual)
                .is_none_or(|&q| !near(actual, q))
            {
                points.insert(actual);
            }
            handles.push(handle);
        }
        if handles
            .iter()
            .zip(handles.iter().cycle().skip(1))
            .any(|(&a, &b)| a == b || !cdt.can_add_constraint(a, b))
        {
            return Ok(None);
        }
        for (i, (&a, &b)) in handles
            .iter()
            .zip(handles.iter().cycle().skip(1))
            .enumerate()
        {
            if !cdt.exists_constraint(a, b) {
                cdt.add_constraint(a, b);
                edges.insert(IndexedLine::new(corners[i], corners[(i + 1) % 4]));
            }
        }
        cells.insert(cell);
        Ok(Some(corners))
    };

    let mut queue = VecDeque::new();
    for (center, angle) in axes {
        let Some(h) = spacing_at(center) else {
            continue;
        };
        let (sin, cos) = angle.sin_cos();
        for su in [-1., 1.] {
            for sv in [-1., 1.] {
                let a = offset(center, [cos, sin], su * h * 0.75);
                let b = offset(center, [-sin, cos], sv * h * 0.75);
                let corners = [center, a, offset(a, delta(center, b), 1.), b];
                if let Some(cell) = place(cdt, corners, h, Row::Support)? {
                    Front::extend(&mut queue, cell, h, &[1, 2]);
                }
            }
        }
    }
    for bay in bays {
        for pair in bay.base.windows(2) {
            let mut last = None;
            for span in bay.depths.windows(2) {
                let [a, b] = [pair[0], pair[1]];
                let corners = [
                    offset(a, bay.direction, span[0]),
                    offset(b, bay.direction, span[0]),
                    offset(b, bay.direction, span[1]),
                    offset(a, bay.direction, span[1]),
                ];
                let Some(cell) = place(cdt, corners, bay.step, Row::Bay)? else {
                    break;
                };
                last = Some(cell);
            }
            if let Some(cell) = last {
                Front::extend(&mut queue, cell, bay.step, &[2]);
            }
        }
    }
    let mut restarts = Vec::new();
    let mut exterior_queue = VecDeque::new();
    for boundary in std::iter::once(false).chain(seed_exterior.then_some(true)) {
        for &[a, b] in &initial {
            let e = [a, b];
            let mid = offset(a, delta(a, b), 0.5);
            let on_support = on_wall(e, &support_lines);
            if boundary == on_support
                || (boundary
                    && !exterior
                        .locate_within_distance(mid, NODE_TOL.powi(2))
                        .any(|line| on_source(e, &line)))
            {
                continue;
            }
            let [x, y] = delta(a, b);
            let length = x.hypot(y);
            if length <= NODE_TOL {
                continue;
            }
            let normal = [-y / length, x / length];
            let inner = footprint_lines
                .locate_within_distance(mid, NODE_TOL.powi(2))
                .find(|line| on_source(e, line))
                .map(|line| {
                    // Both exterior and hole rings have the rigid material on their left.
                    let [x, y] = delta(line.from, line.to);
                    [-y, x]
                });
            for side in [-1., 1.] {
                if inner.is_some_and(|d| side * (normal[0] * d[0] + normal[1] * d[1]) > NODE_TOL) {
                    continue;
                }
                let Some(h) = spacing_at(offset(mid, normal, side * length * 0.25)) else {
                    continue;
                };
                let minimum = if boundary { 0.65 } else { 0.30 };
                if length < minimum * h || length > 1.5 * h {
                    continue;
                }
                let depth = side * (0.75 * h).min(1.6 * length);
                let [c, d] = [b, a].map(|p| offset(p, normal, depth));
                let row = if boundary {
                    Row::Exterior
                } else {
                    Row::Support
                };
                if let Some(cell) = place(cdt, [a, b, c, d], h, row)? {
                    if !boundary {
                        if let Some(front) = Front::restart(cell, h) {
                            restarts.push(front);
                            continue;
                        }
                    }
                    Front::extend(
                        if boundary {
                            &mut exterior_queue
                        } else {
                            &mut queue
                        },
                        cell,
                        h,
                        if boundary { &[2] } else { &[2, 1, 3] },
                    );
                }
            }
        }
    }
    // Let all support seeds claim their geometry first. Bring the narrow
    // strips level with the rows starting on the flanks before growing
    // tangentially across the gap between the two end contours.
    let mut resumed = VecDeque::new();
    for front in restarts {
        if let Some(cell) = place(cdt, front.corners(), front.step, Row::Advance)? {
            Front::extend(&mut resumed, cell, front.step, &[2]);
        }
    }
    resumed.append(&mut queue);
    // Give both the normal and tangential extensions at a wall end time
    // to meet at the next corner before the second perimeter strip starts.
    let mut queue = VecDeque::new();
    for front in resumed {
        if let Some(cell) = place(cdt, front.corners(), front.step, Row::Advance)? {
            Front::extend(&mut queue, cell, front.step, &[2, 1, 3]);
        }
    }
    queue.append(&mut exterior_queue);
    // All support cells are in place before growing a single front. Processing
    // successive rows in one queue lets neighbouring supports meet in the span.
    while let Some(front) = queue.pop_front() {
        if let Some(cell) = place(cdt, front.corners(), front.step, Row::Advance)? {
            Front::extend(&mut queue, cell, front.step, &[2, 1, 3]);
        }
    }
    Ok(cells)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mini_fem::geo::LineString;

    #[test]
    fn punching_returns_do_not_end_the_wall_rows() {
        let wall = [[0., 0.], [0., 1000.]];
        let mut cdt = Cdt::new();
        let insert = |cdt: &mut Cdt, [x, y]: Point| {
            cdt.insert(Point2::new(x, y)).map_err(|e| format!("{e:?}"))
        };
        let mut edge = |a, b| {
            let u = insert(&mut cdt, a).unwrap();
            let v = insert(&mut cdt, b).unwrap();
            cdt.add_constraint(u, v);
        };
        let mut guides = vec![wall];
        for y in [0., 267.5, 500., 732.5, 1000.].windows(2) {
            edge([0., y[0]], [0., y[1]]);
        }
        for (inner, outer) in [(267.5, -67.5), (732.5, 1067.5)] {
            edge([-167.5, outer], [167.5, outer]);
            for x in [-167.5, 167.5] {
                edge([0., inner], [x, inner]);
                edge([x, inner], [x, outer]);
                guides.push([[x, inner], [x, outer]]);
            }
        }
        let region = Polygon::new(
            LineString::from(vec![
                (-1800., -1200.),
                (1800., -1200.),
                (1800., 2200.),
                (-1800., 2200.),
            ]),
            vec![],
        );
        let cells = build(
            &mut cdt,
            &region,
            [0., 0.],
            guides.into_iter(),
            std::iter::empty(),
            false,
            10_000,
            |_| Some(400.),
            insert,
        )
        .unwrap();
        for side in [-1., 1.] {
            for y in [380., 620.] {
                for x in [310., 610.] {
                    let p = [side * x, y];
                    assert!(cells.covers(p), "row stopped at {p:?}");
                }
            }
        }
    }

    #[test]
    fn unequal_wall_divisions_keep_the_seam_but_respect_a_fixed_diagonal() {
        // Third floor, walls 286 and 284. One half of the first transition
        // cell exceeds the equilateral-triangle area at h = 400 mm.
        let dx = 3500. / 9.;
        let left = 1000. / 3.;
        let right = 1100. / 3.;
        let mut cdt = Cdt::new();
        let points = [
            [0., 0.],
            [dx, 0.],
            [dx, right],
            [0., left],
            [2. * dx, 0.],
            [2. * dx, right],
        ];
        let nodes = points.map(|[x, y]| cdt.insert(Point2::new(x, y)).unwrap());
        for [i, j] in [[0, 1], [0, 3], [1, 2], [1, 4], [4, 5], [5, 2]] {
            cdt.add_constraint(nodes[i], nodes[j]);
        }
        let mut cells = Cells::default();
        cells.insert(Cell::new([points[1], points[4], points[5], points[2]]));
        let mut fixed = cdt.clone();
        fixed.add_constraint(nodes[1], nodes[3]);
        let seams = close_seams(&mut cdt, &cells, |_| Some(400.));
        assert_eq!(seams.faces.len(), 2);
        assert!(seams.max_area > 3_f64.sqrt() * 0.25 * 400_f64.powi(2));
        assert!(cdt.exists_constraint(nodes[2], nodes[3]));
        assert!(!cdt.exists_constraint(nodes[1], nodes[3]));
        assert_eq!(cdt.num_vertices(), 6);
        assert!(close_seams(&mut fixed, &cells, |_| Some(400.)).faces.is_empty());
        assert!(fixed.exists_constraint(nodes[1], nodes[3]));
    }

    #[test]
    fn support_fronts_ignore_a_free_exterior_edge() {
        let boundary = [
            [0., 0.],
            [1200., 0.],
            [1800., 0.],
            [3600., 0.],
            [3600., 2400.],
            [0., 2400.],
        ];
        let region = Polygon::new(LineString::from(boundary.to_vec()), vec![]);
        let insert = |cdt: &mut Cdt, [x, y]: Point| {
            cdt.insert(Point2::new(x, y)).map_err(|e| format!("{e:?}"))
        };
        let mut cdt = Cdt::new();
        let nodes = boundary.map(|p| insert(&mut cdt, p).unwrap());
        for (a, b) in nodes.into_iter().zip(nodes.into_iter().cycle().skip(1)) {
            cdt.add_constraint(a, b);
        }
        for (wall, exterior) in [(false, false), (false, true), (true, false)] {
            let mut cdt = cdt.clone();
            let cells = build(
                &mut cdt,
                &region,
                [0., 0.],
                wall.then_some([boundary[1], boundary[2]]).into_iter(),
                std::iter::empty(),
                exterior,
                1000,
                |_| Some(600.),
                insert,
            )
            .unwrap();
            assert_eq!(
                cells.covers([1500., 225.]),
                wall || exterior,
                "wall={wall}, exterior={exterior}"
            );
            if !wall && !exterior {
                assert_eq!(cdt.num_vertices(), nodes.len());
            }
        }
    }

    #[test]
    fn support_fronts_continue_beyond_both_wall_ends() {
        let wall = [[2400., 2600.], [6000., 2600.]];
        let region = Polygon::new(
            LineString::from(vec![(0., 0.), (8400., 0.), (8400., 5200.), (0., 5200.)]),
            vec![],
        );
        let insert = |cdt: &mut Cdt, [x, y]: Point| {
            cdt.insert(Point2::new(x, y)).map_err(|e| format!("{e:?}"))
        };
        let mut cdt = Cdt::new();
        let boundary = [[0., 0.], [8400., 0.], [8400., 5200.], [0., 5200.]];
        let nodes = boundary.map(|p| insert(&mut cdt, p).unwrap());
        for (a, b) in nodes.into_iter().zip(nodes.into_iter().cycle().skip(1)) {
            cdt.add_constraint(a, b);
        }
        let [a, b] = wall;
        let mut previous = insert(&mut cdt, a).unwrap();
        for i in 1..=6 {
            let next = insert(&mut cdt, offset(a, delta(a, b), i as f64 / 6.)).unwrap();
            cdt.add_constraint(previous, next);
            previous = next;
        }
        let cells = build(
            &mut cdt,
            &region,
            [0., 0.],
            std::iter::once(wall),
            std::iter::empty(),
            false,
            10_000,
            |_| Some(600.),
            insert,
        )
        .unwrap();
        for x in [1500., 6900.] {
            for y in [2375., 2825.] {
                assert!(cells.covers([x, y]), "missing tangential row at [{x}, {y}]");
            }
        }
        for y in [1475., 3725.] {
            assert!(cells.covers([3900., y]), "missing normal row at y={y}");
        }
    }

    #[test]
    fn staggered_fronts_do_not_lock_in_a_narrow_strip() {
        let walls = [
            [[0., 0.], [3200., 0.]],
            [[200., 2565.], [3400., 2565.]],
        ];
        let insert = |cdt: &mut Cdt, [x, y]: Point| {
            cdt.insert(Point2::new(x, y)).map_err(|e| format!("{e:?}"))
        };
        let mut cdt = Cdt::new();
        for [a, b] in walls {
            let mut prev = insert(&mut cdt, a).unwrap();
            for i in 1..=8 {
                let next = insert(&mut cdt, offset(a, delta(a, b), i as f64 / 8.)).unwrap();
                cdt.add_constraint(prev, next);
                prev = next;
            }
        }
        let region = Polygon::new(
            LineString::from(vec![
                (-1600., -1200.),
                (5000., -1200.),
                (5000., 3800.),
                (-1600., 3800.),
            ]),
            vec![],
        );
        let cells = build(
            &mut cdt,
            &region,
            [0., 0.],
            walls.into_iter(),
            std::iter::empty(),
            false,
            10_000,
            |_| Some(400.),
            insert,
        )
        .unwrap();
        // Four 300 mm rows on both sides would leave just 165 mm.
        assert!(cells.covers([1700., 890.]) && cells.covers([1700., 1675.]));
        assert!(!(cells.covers([1700., 1190.]) && cells.covers([1700., 1375.])));
    }

    #[test]
    fn misaligned_rows_leave_room_to_mesh_the_transition() {
        let walls = [
            [[1800., 1200.], [8400., 1200.]],
            [[2100., 4900.], [8700., 4900.]],
        ];
        let mut cdt = Cdt::new();
        let insert = |cdt: &mut Cdt, [x, y]: Point| {
            cdt.insert(Point2::new(x, y)).map_err(|e| format!("{e:?}"))
        };
        for [a, b] in walls {
            let mut previous = insert(&mut cdt, a).unwrap();
            for i in 1..=11 {
                let next = insert(&mut cdt, offset(a, delta(a, b), i as f64 / 11.)).unwrap();
                cdt.add_constraint(previous, next);
                previous = next;
            }
        }
        let region = Polygon::new(
            LineString::from(vec![
                (0., 0.),
                (10200., 0.),
                (10200., 7000.),
                (0., 7000.),
                (0., 0.),
            ]),
            vec![],
        );
        let cells = build(
            &mut cdt,
            &region,
            [0., 0.],
            walls.into_iter(),
            std::iter::empty(),
            false,
            10_000,
            |_| Some(600.),
            insert,
        )
        .unwrap();
        assert!(cells.covers([4900., 2950.]));
        assert!(cells.covers([4900., 3600.]));
        // Advancing into the remaining 100 mm strip would leave undersized faces.
        assert!(!cells.covers([4900., 3125.]));
        assert!(!cells.covers([4900., 3425.]));
    }
}
