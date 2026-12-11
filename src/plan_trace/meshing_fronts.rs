//! Construct regular cells at slab supports before triangulating the span.
use super::{Point, NODE_TOL};
use mini_fem::geo::{Contains, Distance, Euclidean, Intersects, Line, Polygon};
use rstar::{primitives::Line as IndexedLine, PointDistance, RTree, RTreeObject, AABB};
use spade::{handles::FixedVertexHandle, ConstrainedDelaunayTriangulation, Point2, Triangulation};
use std::collections::VecDeque;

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

const SUPPORT_CLEARANCE_RATIO: f64 = 0.07;
const TRANSITION_CLEARANCE_RATIO: f64 = 0.40;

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

    fn insert(&mut self, cell: Cell) {
        self.1 = self.1.max(cell.area() * 0.5 * (1. + 1e-8));
        self.0.insert(cell);
    }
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

fn join_parallel_edge(
    corners: [Point; 4],
    edges: &RTree<IndexedLine<Point>>,
    step: f64,
) -> [Point; 4] {
    let [a, b, c, d] = corners;
    let [u, v] = delta(a, b);
    let width = u.hypot(v);
    let advance = delta(a, d);
    let depth = advance[0].hypot(advance[1]);
    let limit = (1.25 * depth).min(1.5 * step);
    let bounds = AABB::from_points(&[a, b, offset(a, advance, 1.25), offset(b, advance, 1.25)]);
    let along = |p: Point, q: Point| {
        let d = delta(p, q);
        (u * d[0] + v * d[1]) / width
    };
    let advance_to = |p: Point| {
        let d = delta(a, p);
        (advance[0] * d[0] + advance[1] * d[1]) / depth
    };
    edges
        .locate_in_envelope_intersecting(&bounds)
        .filter_map(|line| {
            let (from, to) = if along(line.from, line.to) > 0. {
                (line.from, line.to)
            } else {
                (line.to, line.from)
            };
            let gap = advance_to(from);
            ((0.60 * depth..=limit).contains(&gap)
                && along(a, from).abs() <= NODE_TOL
                && along(b, to).abs() <= NODE_TOL
                && (advance_to(to) - gap).abs() <= NODE_TOL)
                .then_some((gap, [a, b, to, from]))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or([a, b, c, d], |(_, joined)| joined)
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
    let mut cells = Cells::default();
    let mut place = |cdt: &mut Cdt,
                     mut corners: [Point; 4],
                     step: f64,
                     extending: bool|
     -> Result<Option<[Point; 4]>, String> {
        if extending {
            corners = join_parallel_edge(corners, &edges, step);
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
        let margin = if extending {
            TRANSITION_CLEARANCE_RATIO * step
        } else {
            SUPPORT_CLEARANCE_RATIO * cell.lengths[0].min(cell.lengths[1])
        };
        let min_sine = if extending { 0.22 } else { 0.10 };
        let bounds = cell.bounds(margin);
        if points
            .locate_in_envelope_intersecting(&bounds)
            .any(|&p| cell.covers(p, margin) && !corners.iter().any(|&q| near(p, q)))
            || edges.locate_in_envelope_intersecting(&bounds).any(|e| {
                sides(corners)
                    .into_iter()
                    .any(|side| interferes(side, [e.from, e.to], margin, min_sine))
            })
        {
            return Ok(None);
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
                if let Some(cell) = place(cdt, corners, h, false)? {
                    Front::extend(&mut queue, cell, h, &[1, 2]);
                }
            }
        }
    }
    for boundary in std::iter::once(false).chain(seed_exterior.then_some(true)) {
        for &[a, b] in &initial {
            let e = [a, b];
            let mid = offset(a, delta(a, b), 0.5);
            let on_support = support_lines
                .locate_within_distance(mid, NODE_TOL.powi(2))
                .any(|line| on_source(e, &line));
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
                if let Some(cell) = place(cdt, [a, b, c, d], h, false)? {
                    Front::extend(
                        &mut queue,
                        cell,
                        h,
                        if boundary { &[2] } else { &[2, 1, 3] },
                    );
                }
            }
        }
    }
    // All support cells are in place before growing a single front. Processing
    // successive rows in one queue lets neighbouring supports meet in the span.
    while let Some(front) = queue.pop_front() {
        if let Some(cell) = place(cdt, front.corners(), front.step, true)? {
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
