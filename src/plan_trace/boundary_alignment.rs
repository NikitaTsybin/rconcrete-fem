//! Alignment of straight boundaries in the project editor and the meshing input.
use super::*;
use crate::plan_trace::building_mesh;
use rstar::{RTree, RTreeObject, AABB};
use std::collections::BTreeSet;

const NUM: f64 = 1e-7;
pub(in crate::plan_trace) const MESH_TOLERANCE_MM: f64 = 5.;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Options {
    pub tolerance_mm: f64,
    pub angle_deg: f64,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            tolerance_mm: 1.,
            angle_deg: 1.,
        }
    }
}
impl Options {
    pub(super) fn valid(&self) -> bool {
        self.tolerance_mm.is_finite()
            && (0.001..=1000.).contains(&self.tolerance_mm)
            && self.angle_deg.is_finite()
            && (0. ..=5.).contains(&self.angle_deg)
    }
}
#[derive(Default)]
pub(super) struct State {
    pub options: Options,
    preview: Option<Preview>,
}
impl State {
    pub(super) fn with_options(options: Options) -> Self {
        Self {
            options,
            preview: None,
        }
    }
}
struct Preview {
    before: Vec<Contour>,
    after: Vec<Contour>,
    changes: Vec<(u64, String, usize, f64)>,
    tolerance: f64,
    skipped: usize,
    layout: Option<crate::plan_trace::building_mesh::Layout>,
    legacy: [f64; 2],
}
#[derive(Clone)]
struct Boundary {
    id: u64,
    points: Vec<Point>,
    z: [f64; 2],
    closed: bool,
    movable: bool,
    rank: u8,
}
fn segments(points: &[Point], closed: bool) -> impl Iterator<Item = [Point; 2]> + '_ {
    points
        .windows(2)
        .map(|p| [p[0], p[1]])
        .chain((closed && points.len() > 1).then(|| [points[points.len() - 1], points[0]]))
}
#[derive(Clone)]
struct Edge {
    a: Point,
    b: Point,
    z: [f64; 2],
    order: usize,
}
impl RTreeObject for Edge {
    type Envelope = AABB<[f64; 3]>;
    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners(
            [
                self.a[0].min(self.b[0]),
                self.a[1].min(self.b[1]),
                self.z[0] - NUM,
            ],
            [
                self.a[0].max(self.b[0]),
                self.a[1].max(self.b[1]),
                self.z[1] + NUM,
            ],
        )
    }
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn compatible(a: [f64; 2], b: [f64; 2]) -> bool {
    let overlap = a[1].min(b[1]) - a[0].max(b[0]);
    // Walls on consecutive storeys merely touch in Z: do not align their axes.
    if a[1] - a[0] > NUM && b[1] - b[0] > NUM {
        overlap > NUM
    } else {
        overlap >= -NUM
    }
}
fn projection(p: Point, e: &Edge) -> (Point, f64) {
    let d = sub(e.b, e.a);
    let t = dot(sub(p, e.a), d) / dot(d, d);
    ([e.a[0] + t * d[0], e.a[1] + t * d[1]], t)
}
fn query_box(a: Point, b: Point, z: [f64; 2], tol: f64) -> AABB<[f64; 3]> {
    AABB::from_corners(
        [a[0].min(b[0]) - tol, a[1].min(b[1]) - tol, z[0] - NUM],
        [a[0].max(b[0]) + tol, a[1].max(b[1]) + tol, z[1] + NUM],
    )
}
#[derive(Clone)]
struct Constraint {
    edge: Edge,
    extend: bool,
}
impl Constraint {
    fn accepts(&self, p: Point) -> bool {
        let (q, t) = projection(p, &self.edge);
        distance(p, q) <= NUM && (self.extend || (0. ..=1.).contains(&t))
    }
}

fn repair(boundaries: &mut [Boundary], options: &Options) -> Result<(), String> {
    align(boundaries, options, false)
}

fn align(boundaries: &mut [Boundary], options: &Options, fixed_only: bool) -> Result<(), String> {
    if !options.valid() {
        return Err("Некорректные допуски согласования границ".into());
    }
    let tol = options.tolerance_mm;
    let sine = options.angle_deg.to_radians().sin();
    let mut order = (0..boundaries.len()).collect::<Vec<_>>();
    let longest = |b: &Boundary| {
        segments(&b.points, b.closed)
            .map(|[a, b]| distance(a, b))
            .fold(0_f64, f64::max)
    };
    let lengths = boundaries.iter().map(longest).collect::<Vec<_>>();
    order.sort_by(|&i, &j| {
        let (a, b) = (&boundaries[i], &boundaries[j]);
        a.movable
            .cmp(&b.movable)
            .then(a.rank.cmp(&b.rank))
            .then_with(|| lengths[j].total_cmp(&lengths[i]))
            .then(a.id.cmp(&b.id))
    });
    // Only finalized earlier boundaries are references. This makes the result
    // independent of input order and prevents mutually moving reference edges.
    let mut tree = RTree::<Edge>::new();
    let mut edge_order = 0;
    for index in order {
        crate::plan_trace::fem::progress::check_cancel()?;
        let b = &mut boundaries[index];
        if b.movable {
            let mut constraints = vec![Vec::<Constraint>::new(); b.points.len()];
            let count = if b.closed {
                b.points.len()
            } else {
                b.points.len().saturating_sub(1)
            };
            let mut aligned = vec![false; count];
            for i in 0..count {
                let j = (i + 1) % b.points.len();
                let [a, c] = [b.points[i], b.points[j]];
                let d = sub(c, a);
                let length = distance(a, c);
                if length <= NUM {
                    continue;
                }
                let mut candidates = tree
                    .locate_in_envelope_intersecting(&query_box(a, c, b.z, tol))
                    .filter(|e| compatible(b.z, e.z))
                    .filter_map(|e| {
                        let v = sub(e.b, e.a);
                        if cross(d, v).abs() > (sine + 1e-12) * length * distance(e.a, e.b) {
                            return None;
                        }
                        let (pa, ta) = projection(a, e);
                        let (pc, tc) = projection(c, e);
                        let deviation = distance(a, pa).max(distance(c, pc));
                        let overlap =
                            (ta.max(tc).min(1.) - ta.min(tc).max(0.)) * distance(e.a, e.b);
                        (deviation <= tol && overlap > tol.max(NUM)).then_some((e, deviation))
                    })
                    .collect::<Vec<_>>();
                candidates.sort_by(|(a, da), (b, db)| da.total_cmp(db).then(a.order.cmp(&b.order)));
                if let Some((e, deviation)) = candidates.first() {
                    if fixed_only
                        && *deviation > NUM
                        && candidates.iter().any(|(other, _)| {
                            [a, c].iter().any(|&p| {
                                distance(projection(p, e).0, projection(p, other).0) > NUM
                            })
                        })
                    {
                        continue;
                    }
                    aligned[i] = true;
                    for k in [i, j] {
                        constraints[k].push(Constraint {
                            edge: (*e).clone(),
                            extend: true,
                        });
                    }
                }
            }
            let original_points = b.points.clone();
            for (i, p) in b.points.iter_mut().enumerate() {
                let original = *p;
                // A closed beam has two incident segments even at vertex zero.
                // Open beam ends must remain free to project onto a reference.
                let n = original_points.len();
                let prev = (i + n - 1) % n;
                let next = (i + 1) % n;
                let has_prev = i > 0 || b.closed;
                let has_next = i < count;
                if fixed_only && has_prev && has_next && aligned[prev] != aligned[i] {
                    let adjacent = if aligned[prev] { next } else { prev };
                    let next = original_points[adjacent];
                    if distance(original, next) > NUM {
                        // Move the shared vertex along the other segment's axis
                        // so alignment introduces no new angular discrepancy.
                        constraints[i].insert(
                            0,
                            Constraint {
                                edge: Edge {
                                    a: original,
                                    b: next,
                                    z: b.z,
                                    order: usize::MAX,
                                },
                                extend: true,
                            },
                        );
                    }
                }
                let mut incident = Vec::with_capacity(2);
                if has_next {
                    incident.push(sub(original_points[next], original));
                }
                if has_prev {
                    incident.push(sub(original, original_points[prev]));
                }
                let mut nearby = tree
                    .locate_in_envelope_intersecting(&query_box(original, original, b.z, tol))
                    .filter(|e| compatible(b.z, e.z))
                    .filter_map(|e| {
                        let (q, t) = projection(original, e);
                        let q = if t < 0. {
                            e.a
                        } else if t > 1. {
                            e.b
                        } else {
                            q
                        };
                        let dist = distance(original, q);
                        // A nearly parallel edge outside the angular tolerance
                        // must not be flattened through two independent T snaps.
                        let corner = distance(original, e.a).min(distance(original, e.b)) <= tol;
                        let aligned = constraints[i].iter().any(|c| c.edge.order == e.order);
                        let transversal = incident.iter().any(|&d| {
                            let v = sub(e.b, e.a);
                            cross(d, v).abs()
                                > 0.25881904510252074 * d[0].hypot(d[1]) * distance(e.a, e.b)
                        });
                        (dist <= tol && (corner || aligned || transversal)).then_some((e, dist))
                    })
                    .collect::<Vec<_>>();
                nearby.sort_by(|(a, da), (b, db)| da.total_cmp(db).then(a.order.cmp(&b.order)));
                // A real shared reference vertex must stay shared.
                if nearby
                    .iter()
                    .any(|(e, _)| distance(original, e.a).min(distance(original, e.b)) <= NUM)
                {
                    continue;
                }
                for (e, _) in nearby.into_iter().take(32) {
                    if !constraints[i].iter().any(|c| c.edge.order == e.order) {
                        constraints[i].push(Constraint {
                            edge: e.clone(),
                            extend: false,
                        });
                    }
                }
                let cs = &constraints[i];
                if cs.is_empty() {
                    continue;
                }
                let mut proposals = vec![original];
                for c in cs {
                    proposals.push(projection(original, &c.edge).0);
                    proposals.extend([c.edge.a, c.edge.b]);
                }
                for (j, a) in cs.iter().enumerate() {
                    let u = sub(a.edge.b, a.edge.a);
                    for b in &cs[j + 1..] {
                        let v = sub(b.edge.b, b.edge.a);
                        let det = cross(u, v);
                        if det.abs()
                            <= 1e-10 * distance(a.edge.a, a.edge.b) * distance(b.edge.a, b.edge.b)
                        {
                            continue;
                        }
                        let t = cross(sub(b.edge.a, a.edge.a), v) / det;
                        proposals.push([a.edge.a[0] + t * u[0], a.edge.a[1] + t * u[1]]);
                    }
                }
                let exact = cs
                    .iter()
                    .filter(|c| c.accepts(original))
                    .collect::<Vec<_>>();
                let mut best = (original, 0_usize, false, f64::INFINITY);
                for q in proposals {
                    let shift = distance(original, q);
                    if !shift.is_finite()
                        || shift > tol + NUM
                        || exact.iter().any(|c| !c.accepts(q))
                    {
                        continue;
                    }
                    let score = cs.iter().filter(|c| c.accepts(q)).count();
                    if fixed_only && score < cs.len() {
                        continue;
                    }
                    let vertex = cs
                        .iter()
                        .any(|c| distance(q, c.edge.a).min(distance(q, c.edge.b)) <= NUM);
                    if score > best.1
                        || score == best.1
                            && (vertex > best.2 || vertex == best.2 && shift < best.3)
                    {
                        best = (q, score, vertex, shift);
                    }
                }
                if best.1 > 0 && distance(original, best.0) > NUM {
                    *p = best.0;
                }
            }
        }
        if fixed_only && b.movable {
            continue;
        }
        for [a, c] in segments(&b.points, b.closed) {
            if distance(a, c) > NUM {
                tree.insert(Edge {
                    a,
                    b: c,
                    z: b.z,
                    order: edge_order,
                });
                edge_order += 1;
            }
        }
    }
    Ok(())
}

fn rank(c: &Contour) -> Option<u8> {
    match c.kind {
        Kind::Slab => Some(0),
        Kind::Support => Some(1),
        Kind::Beam if !c.is_free_beam() => Some(2),
        Kind::Restraint => Some(2),
        Kind::LoadLine | Kind::LoadArea if c.load.as_ref().is_some_and(|l| l.mesh_constraint) => {
            Some(3)
        }
        Kind::Triangulation => Some(4),
        _ => None,
    }
}
fn set_points(c: &mut Contour, points: &[Point]) -> Result<(), String> {
    let map = c
        .points
        .iter()
        .zip(points)
        .map(|(a, &b)| (a.map(f64::to_bits), b))
        .collect::<BTreeMap<_, _>>();
    for curve in &mut c.curves {
        curve.map(|p| {
            if let Some(&q) = map.get(&p.map(f64::to_bits)) {
                *p = q;
            }
        });
    }
    c.points = points.to_vec();
    c.rebuild()
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(in crate::plan_trace) struct MeshAlignment {
    points: BTreeMap<u64, Vec<Point>>,
    max_shift_mm: f64,
}

impl MeshAlignment {
    pub(in crate::plan_trace) fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub(super) fn summary(&self) -> String {
        format!(
            " · Согласовано балок: {}, смещение до {:.4} мм",
            self.points.len(),
            self.max_shift_mm
        )
    }

    pub(in crate::plan_trace) fn sources<'a>(
        &self,
        all: &'a [Contour],
    ) -> Result<std::borrow::Cow<'a, [Contour]>, String> {
        if self.is_empty()
            || !all
                .iter()
                .any(|c| self.points.get(&c.id).is_some_and(|p| *p != c.points))
        {
            return Ok(std::borrow::Cow::Borrowed(all));
        }
        let mut prepared = all.to_vec();
        for c in &mut prepared {
            if let Some(points) = self.points.get(&c.id) {
                set_points(c, points)?;
            }
        }
        Ok(std::borrow::Cow::Owned(prepared))
    }
}

pub(super) fn prepare_for_mesh(
    all: &[Contour],
    layout: &building_mesh::Layout,
    mesh_size: f64,
) -> Result<MeshAlignment, String> {
    prepare_alignment(all, layout, Some(mesh_size))
}

pub(super) fn prepare_for_preview(
    all: &[Contour],
    layout: &building_mesh::Layout,
) -> Result<MeshAlignment, String> {
    prepare_alignment(all, layout, None)
}

fn prepare_alignment(
    all: &[Contour],
    layout: &building_mesh::Layout,
    mesh_size: Option<f64>,
) -> Result<MeshAlignment, String> {
    use rstar::primitives::GeomWithData;

    layout.validate()?;
    let options = Options {
        tolerance_mm: MESH_TOLERANCE_MM,
        ..Options::default()
    };
    let mut boundaries = Vec::new();
    let mut junctions = Vec::new();
    for c in all {
        let relevant = matches!(
            c.kind,
            Kind::Slab
                | Kind::Support
                | Kind::Beam
                | Kind::Hole
                | Kind::Column
                | Kind::LoadPoint
                | Kind::LoadLine
                | Kind::Restraint
                | Kind::PointRestraint
                | Kind::RigidLink
                | Kind::Triangulation
        );
        if !relevant || layout.owner(c.id) == 0 || c.points.is_empty() {
            continue;
        }
        let z = if c.kind == Kind::Hole {
            let z = layout.source_z(c, all);
            [z, z]
        } else {
            layout.extent(c)
        };
        if !matches!(c.kind, Kind::Slab | Kind::Support) {
            let point = (c.points.len() == 1).then(|| [c.points[0]; 2]);
            for [a, b] in segments(&c.points, c.closed()).chain(point) {
                junctions.push(GeomWithData::new(
                    Edge { a, b, z, order: 0 },
                    (c.id, c.kind),
                ));
            }
        }
        if c.grid.is_some()
            || c.curves
                .iter()
                .any(|curve| !matches!(curve, Curve::Line(..)))
        {
            continue;
        }
        let movable = c.kind == Kind::Beam
            && !c.is_free_beam()
            && !c.placement.movement_locked
            && c.placement.rigid_yz_mm == [0.; 2];
        if movable || matches!(c.kind, Kind::Slab | Kind::Support) {
            boundaries.push(Boundary {
                id: c.id,
                points: c.points.clone(),
                z,
                closed: c.closed(),
                movable,
                rank: u8::from(c.kind != Kind::Slab),
            });
        }
    }
    // Moving beams may only use fixed shell boundaries as references.
    align(&mut boundaries, &options, true)?;
    let junctions = RTree::bulk_load(junctions);
    let sources = all.iter().map(|c| (c.id, c)).collect::<BTreeMap<_, _>>();
    let plates = plate_domains(all, layout, mesh_size)?;
    let mut result = MeshAlignment::default();
    let mut aligned_edges = RTree::<Edge>::new();
    boundaries.sort_by_key(|b| b.id);
    for boundary in boundaries.into_iter().filter(|b| b.movable) {
        let source = sources[&boundary.id];
        if source.points == boundary.points {
            continue;
        }
        let safe = segments(&source.points, boundary.closed)
            .zip(segments(&boundary.points, boundary.closed))
            .all(|(old, new)| {
                let (old, new) = (&old[..], &new[..]);
                old == new
                    || (distance(new[0], new[1]) > options.tolerance_mm
                        && junctions
                            .locate_in_envelope_intersecting(&query_box(
                                old[0],
                                old[1],
                                boundary.z,
                                options.tolerance_mm * 2.,
                            ))
                            .filter(|j| {
                                j.data.0 != boundary.id && compatible(boundary.z, j.geom().z)
                            })
                            .all(|j| {
                                preserves_junction(old, new, j.geom(), j.data.1)
                                    // An unconstrained load can keep its original path
                                    // when slab material supports that whole interval.
                                    || (j.data.1 == Kind::LoadLine
                                        && sources[&j.data.0].load.as_ref().is_some_and(|load| {
                                            !load.mesh_constraint && !load.moment
                                        })
                                        && load_interval(old, j.geom()).is_some_and(|interval| {
                                            plate_carries(interval, boundary.z, &plates)
                                        }))
                            })
                        && aligned_edges
                            .locate_in_envelope_intersecting(&query_box(
                                new[0],
                                new[1],
                                boundary.z,
                                options.tolerance_mm,
                            ))
                            .filter(|e| compatible(boundary.z, e.z))
                            .all(|e| preserves_junction(old, new, e, Kind::Beam)))
            });
        if !safe {
            continue;
        }
        let mut candidate = source.clone();
        if set_points(&mut candidate, &boundary.points).is_err() {
            continue;
        }
        let shift = source
            .points
            .iter()
            .zip(&candidate.points)
            .map(|(&a, &b)| distance(a, b))
            .fold(0_f64, f64::max);
        for [a, b] in segments(&candidate.points, boundary.closed) {
            aligned_edges.insert(Edge {
                a,
                b,
                z: boundary.z,
                order: 0,
            });
        }
        result.max_shift_mm = result.max_shift_mm.max(shift);
        result.points.insert(candidate.id, candidate.points);
    }
    Ok(result)
}

struct PlateDomain {
    bounds: AABB<[f64; 3]>,
    polygon: mini_fem::geo::Polygon<f64>,
}

impl RTreeObject for PlateDomain {
    type Envelope = AABB<[f64; 3]>;

    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}

fn plate_domains(
    all: &[Contour],
    layout: &building_mesh::Layout,
    mesh_size: Option<f64>,
) -> Result<RTree<PlateDomain>, String> {
    use mini_fem::geo::{BoundingRect, LineString, Polygon};
    let ring = |points: Vec<Point>| {
        LineString::from(points.into_iter().map(|[x, y]| (x, y)).collect::<Vec<_>>())
    };
    let mut holes = BTreeMap::<u64, Vec<LineString<f64>>>::new();
    for c in all.iter().filter(|c| c.active_hole()) {
        if let Some(id) = c.parent {
            holes.entry(id).or_default().push(ring(match mesh_size {
                Some(size) => c.mesh_boundary(size)?,
                None => c.points.clone(),
            }));
        }
    }
    let mut entries = Vec::new();
    for slab in all
        .iter()
        .filter(|c| c.kind == Kind::Slab && layout.owner(c.id) != 0)
    {
        let polygon = Polygon::new(
            ring(match mesh_size {
                Some(size) => slab.mesh_boundary(slab.mesh_step(size))?,
                None => slab.points.clone(),
            }),
            holes.remove(&slab.id).unwrap_or_default(),
        );
        if let Some(bounds) = polygon.bounding_rect() {
            let z = layout.extent(slab)[0];
            entries.push(PlateDomain {
                bounds: AABB::from_corners(
                    [bounds.min().x, bounds.min().y, z],
                    [bounds.max().x, bounds.max().y, z],
                ),
                polygon,
            });
        }
    }
    Ok(RTree::bulk_load(entries))
}

fn plate_carries(interval: [Point; 2], z: [f64; 2], plates: &RTree<PlateDomain>) -> bool {
    const EPS: f64 = building_mesh::WELD_TOLERANCE_MM;
    let [a, b] = interval;
    plates
        .locate_in_envelope_intersecting(&query_box(a, b, z, EPS))
        .any(|plate| {
            let covered: f64 =
                crate::plan_trace::intersections::clip_segment(&plate.polygon, interval)
                    .into_iter()
                    .map(|[u, v]| distance(u, v))
                    .sum();
            covered + EPS >= distance(a, b)
        })
}

fn load_interval(beam: &[Point], load: &Edge) -> Option<[Point; 2]> {
    const EPS: f64 = building_mesh::WELD_TOLERANCE_MM;
    if distance(beam[0], beam[1]) <= EPS || distance(load.a, load.b) <= EPS {
        return None;
    }
    let axis = Edge {
        a: beam[0],
        b: beam[1],
        ..load.clone()
    };
    if [load.a, load.b]
        .iter()
        .any(|&p| distance(projection(p, &axis).0, p) > EPS)
    {
        return None;
    }
    let [t, u] = [beam[0], beam[1]].map(|p| projection(p, load).1);
    let [lo, hi] = [t.min(u).max(0.), t.max(u).min(1.)];
    let length = distance(load.a, load.b);
    ((hi - lo) * length > EPS).then(|| {
        [lo, hi].map(|p| std::array::from_fn(|i| (load.b[i] - load.a[i]).mul_add(p, load.a[i])))
    })
}

fn preserves_junction(old: &[Point], new: &[Point], other: &Edge, kind: Kind) -> bool {
    use mini_fem::geo::{
        line_intersection::{line_intersection, LineIntersection},
        Line,
    };
    const EPS: f64 = building_mesh::WELD_TOLERANCE_MM;
    let as_line = |p: &[Point]| Line::new((p[0][0], p[0][1]), (p[1][0], p[1][1]));
    let other_points = [other.a, other.b];
    let connected = |p, line: &[Point]| {
        let d = sub(line[1], line[0]);
        let t = (dot(sub(p, line[0]), d) / dot(d, d)).clamp(0., 1.);
        distance(p, [line[0][0] + t * d[0], line[0][1] + t * d[1]]) <= EPS
    };
    if other.a == other.b {
        return !connected(other.a, old) || connected(other.a, new);
    }
    if kind == Kind::LoadLine {
        // A transverse line load has its own application path. For a load
        // carried by this beam, retain the full interval already on the beam.
        return load_interval(old, other)
            .is_none_or(|interval| interval.into_iter().all(|p| connected(p, new)));
    }
    if other_points
        .iter()
        .any(|&p| connected(p, old) && !connected(p, new))
        || old
            .iter()
            .zip(new)
            .any(|(&a, &b)| connected(a, &other_points) && !connected(b, &other_points))
    {
        return false;
    }
    let original = line_intersection(as_line(old), as_line(&other_points));
    let proposed = line_intersection(as_line(new), as_line(&other_points));
    if kind == Kind::Beam
        && matches!(proposed, Some(LineIntersection::Collinear { .. }))
        && !matches!(original, Some(LineIntersection::Collinear { .. }))
    {
        return false;
    }
    // Preserve a crossing even when the participating edges have no common endpoint.
    original.is_none() || proposed.is_some()
}

impl App {
    fn boundary_alignment_ready(&self) -> bool {
        !self.input_locked
            && self.mesh_job.is_none()
            && self.mode.is_none()
            && self.drag.is_none()
            && self.arc_placement.is_none()
            && self.clipboard_op.is_none()
            && self.scaling_op.is_none()
            && !self.measurements.active
            && !self.contours.is_empty()
    }
    pub(super) fn boundary_alignment_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Допуск границ");
            ui.add(mini_fem::numeric::drag(&mut self.boundary_alignment.options.tolerance_mm).range(0.001..=1000.).speed(0.1).suffix(" мм"));
            ui.add(mini_fem::numeric::drag(&mut self.boundary_alignment.options.angle_deg).range(0. ..=5.).speed(0.1).suffix("°"))
                .on_hover_text("Максимальный угол между почти совпадающими рёбрами");
            if ui.add_enabled(self.boundary_alignment_ready(), egui::Button::new("Согласовать границы"))
                .on_hover_text("Предварительный просмотр привязки близких прямых границ и вершин к рёбрам. Выделенные объекты, иначе видимые объекты текущего вида. Заблокированные и невыделенные объекты — ориентиры. Z сохраняется; связанные этажи изменяются вместе. Ctrl+Z — отмена.")
                .clicked() {
                match self.prepare_boundary_alignment() {
                    Ok(preview) if preview.changes.is_empty() => self.status = format!("Изменений границ нет. Пропущено кривых/параметрических объектов: {}", preview.skipped),
                    Ok(preview) => self.boundary_alignment.preview = Some(preview),
                    Err(error) => self.status = error,
                }
            }
        });
    }
    fn prepare_boundary_alignment(&mut self) -> Result<Preview, String> {
        if !self.boundary_alignment_ready() {
            return Err("Завершите текущую операцию и снимите блокировку исходных данных".into());
        }
        self.sync_building_objects();
        let options = self.boundary_alignment.options.clone();
        let mut locked = self.movement_locked_contours();
        locked.extend(
            self.contours
                .iter()
                .filter(|c| self.is_kind_locked(c.kind))
                .map(|c| c.id),
        );
        let locked_groups = self
            .contours
            .iter()
            .filter(|c| locked.contains(&c.id))
            .filter_map(|c| c.placement.floor_group)
            .collect::<BTreeSet<_>>();
        locked.extend(
            self.contours
                .iter()
                .filter(|c| {
                    c.placement
                        .floor_group
                        .is_some_and(|g| locked_groups.contains(&g))
                })
                .map(|c| c.id),
        );
        let mut group_sources = BTreeSet::new();
        let mut skipped = 0;
        let mut boundaries = Vec::new();
        // Contour IDs provide a stable representative for linked storeys.
        let mut sources = self.contours.iter().collect::<Vec<_>>();
        sources.sort_by_key(|c| c.id);
        for c in sources {
            let Some(rank) = rank(c) else {
                continue;
            };
            if !self.contour_visible(c) || c.placement.cut_source.is_some() {
                continue;
            }
            if c.grid.is_some() || c.curves.iter().any(|c| !matches!(c, Curve::Line(..))) {
                skipped += 1;
                continue;
            }
            let heights = self.source_heights(c);
            let movable = self.operation_target(c.id)
                && !locked.contains(&c.id)
                && c.placement
                    .floor_group
                    .is_none_or(|g| group_sources.insert(g));
            boundaries.push(Boundary {
                id: c.id,
                points: c.points.clone(),
                z: [heights[0], *heights.last().unwrap()],
                closed: c.closed(),
                movable,
                rank,
            });
        }
        repair(&mut boundaries, &options)?;
        let before = self.contours.clone();
        let mut after = before.clone();
        let by_id = after
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, i))
            .collect::<BTreeMap<_, _>>();
        let mut groups = BTreeMap::new();
        for b in boundaries {
            let c = &mut after[by_id[&b.id]];
            if b.points == c.points {
                continue;
            }
            set_points(c, &b.points)?;
            if let Some(group) = c.placement.floor_group {
                groups.insert(group, (c.points.clone(), c.curves.clone()));
            }
        }
        for c in &mut after {
            if let Some((points, curves)) = c.placement.floor_group.and_then(|g| groups.get(&g)) {
                c.points = points.clone();
                c.curves = curves.clone();
                c.rebuild()?;
            }
        }
        self.remap_wall_opening_children(&before, &mut after)?;
        let mut changes = Vec::new();
        for (a, b) in before.iter().zip(&after).filter(|(a, b)| a != b) {
            if locked.contains(&a.id) {
                return Err(format!(
                    "Согласование не применено: объект {} заблокирован",
                    a.id
                ));
            }
            model::validate_candidate(&after, b).map_err(|error| {
                format!(
                    "Согласование не применено. {} {}: {error}. Уменьшите допуск",
                    b.kind.label(),
                    b.id
                )
            })?;
            let shifts = a
                .points
                .iter()
                .zip(&b.points)
                .map(|(&a, &b)| distance(a, b))
                .collect::<Vec<_>>();
            let max = shifts.iter().copied().fold(0_f64, f64::max);
            if max > options.tolerance_mm + NUM {
                return Err("Согласование не применено: превышен максимальный сдвиг".into());
            }
            changes.push((
                b.id,
                b.kind.label().into(),
                shifts.iter().filter(|&&d| d > NUM).count(),
                max,
            ));
        }
        Ok(Preview {
            before,
            after,
            changes,
            tolerance: options.tolerance_mm,
            skipped,
            layout: self.building_layout(),
            legacy: self.support_height.extent(),
        })
    }
    fn apply_boundary_alignment(&mut self, preview: Preview) -> Result<(), String> {
        let locked = self.movement_locked_contours();
        if !self.boundary_alignment_ready()
            || self.contours != preview.before
            || self.building_layout() != preview.layout
            || self.support_height.extent() != preview.legacy
            || preview.changes.iter().any(|(id, ..)| {
                locked.contains(id)
                    || self
                        .contours
                        .iter()
                        .any(|c| c.id == *id && self.is_kind_locked(c.kind))
            })
        {
            return Err("Геометрия изменилась. Повторите согласование границ".into());
        }
        if preview.changes.is_empty() {
            return Ok(());
        }
        self.history.push(preview.before);
        self.contours = preview.after;
        self.clear_mesh();
        self.slab_cache = None;
        self.sync_floor_instances();
        self.invalidate_scene_buffers();
        let maximum = preview.changes.iter().map(|c| c.3).fold(0_f64, f64::max);
        self.status = format!("Согласованы границы: объектов {}, максимальный сдвиг {maximum:.4} мм. Выполните пересечение и триангуляцию. Ctrl+Z — отменить", preview.changes.len());
        Ok(())
    }
    pub(super) fn boundary_alignment_window(&mut self, ctx: &egui::Context) {
        let Some(preview) = &self.boundary_alignment.preview else {
            return;
        };
        let mut open = true;
        let mut apply = false;
        let mut cancel = false;
        egui::Window::new("Согласование границ — предварительный просмотр")
            .id(egui::Id::unique("boundary_alignment_preview"))
            .open(&mut open)
            .default_width(510.)
            .resizable(true)
            .show(ctx, |ui| {
                ui.label(format!(
                    "Изменится объектов: {}. Максимальный допустимый сдвиг: {} мм",
                    preview.changes.len(),
                    preview.tolerance
                ));
                ui.label(
                    "Отметки Z сохраняются. После применения перестройте пересечения и сетку.",
                );
                if preview.skipped > 0 {
                    ui.label(format!(
                        "Кривые и параметрические сетки пропущены: {}",
                        preview.skipped
                    ));
                }
                let height = ui.text_style_height(&egui::TextStyle::Body).max(20.);
                egui::ScrollArea::both().max_height(300.).show_rows(
                    ui,
                    height,
                    preview.changes.len() + 1,
                    |ui, rows| {
                        for row in rows {
                            let cells = if row == 0 {
                                [
                                    "№".into(),
                                    "Тип".into(),
                                    "Вершин".into(),
                                    "Макс. сдвиг, мм".into(),
                                ]
                            } else {
                                let (id, kind, vertices, shift) = &preview.changes[row - 1];
                                [
                                    id.to_string(),
                                    kind.clone(),
                                    vertices.to_string(),
                                    format!("{shift:.4}"),
                                ]
                            };
                            ui.horizontal(|ui| {
                                for (text, width) in cells.into_iter().zip([48., 150., 70., 140.]) {
                                    ui.add_sized(
                                        [width, height],
                                        egui::Label::new(&text).truncate(),
                                    )
                                    .on_hover_text(text);
                                }
                            });
                        }
                    },
                );
                ui.horizontal(|ui| {
                    apply = ui
                        .add_enabled(
                            self.boundary_alignment_ready(),
                            egui::Button::new("Применить"),
                        )
                        .clicked();
                    cancel = ui.button("Отмена").clicked();
                });
            });
        if apply {
            if let Some(preview) = self.boundary_alignment.preview.take() {
                if let Err(error) = self.apply_boundary_alignment(preview) {
                    self.status = error;
                }
            }
        } else if cancel || !open {
            self.boundary_alignment.preview = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(id: u64, points: &[Point], movable: bool) -> Boundary {
        Boundary {
            id,
            points: points.to_vec(),
            z: [0., 0.],
            closed: false,
            movable,
            rank: 0,
        }
    }
    fn contour(id: u64, kind: Kind, points: &[Point]) -> Contour {
        let mut c: Contour = serde_json::from_value(serde_json::json!({
            "id": id, "kind": kind, "points": points, "parent": null,
            "support_open": true, "load": null, "refinement": null, "curves": []
        }))
        .unwrap();
        c.rebuild().unwrap();
        c
    }
    #[test]
    fn closed_beam_alignment_preserves_both_axes_and_the_closing_joint() {
        let slab = contour(
            1,
            Kind::Slab,
            &[[-1000., 0.], [4000., 0.], [4000., 5000.], [-1000., 5000.]],
        );
        let layout = building_mesh::Layout {
            levels: vec![building_mesh::Level {
                id: 1,
                z: 0.,
                top: 3000.,
            }],
            owners: [(1, 1), (2, 1), (3, 1)].into(),
            legacy_wall_extent: None,
        };
        let mut points = [[1., 2.], [2999., 2.], [2500., 1000.], [500., 1000.]];
        let mut expected = [[0., 0.], [3000., 0.], [2500., 1000.], [500., 1000.]];
        for _ in 0..4 {
            let mut beam = contour(2, Kind::Beam, &points);
            beam.support_open = false;
            let mut source = vec![slab.clone(), beam];
            let aligned = prepare_for_mesh(&source, &layout, 500.).unwrap();
            let adjusted = aligned.sources(&source).unwrap();
            assert_eq!(adjusted[1].points.len(), 4);
            for (&actual, wanted) in adjusted[1].points.iter().zip(expected) {
                assert!(distance(actual, wanted) < NUM);
            }
            assert_eq!(source[1].points, points);

            // A load on the moving edge must prevent the shift even when it is last → first.
            source.push(contour(3, Kind::LoadPoint, &[[1500., 2.]]));
            assert!(prepare_for_mesh(&source, &layout, 500.).unwrap().is_empty());
            points.rotate_left(1);
            expected.rotate_left(1);
        }
    }

    #[test]
    fn meshing_aligns_a_skew_beam_to_the_slab_without_shortening_its_overhang() {
        let slab = contour(
            1,
            Kind::Slab,
            &[[0., 0.], [6000., 0.], [6000., 4000.], [0., 4000.]],
        );
        let beam = contour(2, Kind::Beam, &[[0., 0.], [6010., 2.5]]);
        let mut offset = contour(3, Kind::Beam, &[[0., 4000.4], [6000., 4000.4]]);
        offset.placement.rigid_yz_mm = [10., 0.];
        let layout = building_mesh::Layout {
            levels: vec![building_mesh::Level {
                id: 1,
                z: 0.,
                top: 3000.,
            }],
            owners: [(1, 1), (2, 1), (3, 1)].into(),
            legacy_wall_extent: None,
        };
        let source = [slab, beam, offset];
        let alignment = prepare_for_mesh(&source, &layout, 500.).unwrap();
        assert_eq!(alignment.points.len(), 1);
        let adjusted = alignment.sources(&source).unwrap();
        assert_eq!(adjusted[1].points, [[0., 0.], [6010., 0.]]);
        assert_eq!(source[1].points[1], [6010., 2.5]);
        assert_eq!(adjusted[2], source[2]);
        let data = serde_json::to_value(&alignment).unwrap();
        let restored: MeshAlignment = serde_json::from_value(data).unwrap();
        assert_eq!(
            restored.sources(&source).unwrap().as_ref(),
            adjusted.as_ref()
        );

        let mut source = source.to_vec();
        source.push(contour(4, Kind::LoadPoint, &[[3005., 1.25]]));
        let mut layout = layout;
        layout.owners.insert(4, 1);
        assert!(prepare_for_mesh(&source, &layout, 500.).unwrap().is_empty());
    }

    #[test]
    fn moving_a_beam_end_keeps_the_interval_of_a_coincident_line_load() {
        let load = Edge {
            a: [0., 0.],
            b: [3000., 0.],
            z: [0., 0.],
            order: 0,
        };
        let original = [load.a, load.b];
        assert!(preserves_junction(
            &original,
            &[[-0.2, 0.], load.b],
            &load,
            Kind::LoadLine
        ));
        assert!(!preserves_junction(
            &original,
            &[[0.2, 0.], load.b],
            &load,
            Kind::LoadLine
        ));
    }

    #[test]
    fn beam_alignment_keeps_the_original_line_load_if_the_slab_carries_it() {
        use crate::plan_trace::loads::{Direction, ForceUnits, LoadData, Magnitude};

        let slab = contour(
            1,
            Kind::Slab,
            &[[0., 0.], [6000., 0.], [6000., 4000.], [0., 4000.]],
        );
        let layout = building_mesh::Layout {
            levels: vec![building_mesh::Level {
                id: 1,
                z: 0.,
                top: 3000.,
            }],
            owners: [(1, 1), (2, 1), (3, 1), (4, 1)].into(),
            legacy_wall_extent: None,
        };

        for (end, mesh_constraint, opening, allowed) in [
            ([6000., 2.5], false, false, true),
            ([6000., 2.5], true, false, false),
            ([6000., 2.5], false, true, false),
            ([6000., -2.5], false, false, false),
        ] {
            let beam = contour(2, Kind::Beam, &[[0., 0.], end]);
            let mut load = contour(3, Kind::LoadLine, &beam.points);
            load.load = Some(LoadData {
                direction: Direction::Z,
                moment: false,
                additive: false,
                name: String::new(),
                mesh_constraint,
                case_id: 1,
                magnitude: Magnitude {
                    value: 10.,
                    units: ForceUnits::KiloNewton,
                },
                closed: false,
            });
            let mut sources = vec![slab.clone(), beam, load];
            if opening {
                let mut hole = contour(
                    4,
                    Kind::Hole,
                    &[[2000., 0.5], [4000., 0.5], [4000., 50.], [2000., 50.]],
                );
                hole.parent = Some(1);
                sources.push(hole);
            }
            let alignment = prepare_for_mesh(&sources, &layout, 500.).unwrap();
            let adjusted = alignment.sources(&sources).unwrap();
            assert_eq!(
                adjusted[1].points[1],
                if allowed { [6000., 0.] } else { end }
            );
            assert_eq!(adjusted[2], sources[2]);
        }
    }

    #[test]
    fn alignment_keeps_the_axis_of_an_adjacent_straight_beam_segment() {
        let mut boundaries = [
            line(1, &[[10., 9000.], [0., 0.]], false),
            line(2, &[[10., 9000.], [0., -90.], [3000., -90.]], true),
        ];
        align(&mut boundaries, &Options::default(), true).unwrap();
        let joint = boundaries[1].points[1];
        assert_eq!(joint[1], -90.);
        assert!((joint[0] + 0.1).abs() < NUM);
    }
    fn slabs() -> App {
        let mut app = App::default();
        app.contours = vec![
            contour(
                1,
                Kind::Slab,
                &[[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]],
            ),
            contour(
                2,
                Kind::Slab,
                &[[1000.8, 250.], [2000., 250.], [2000., 750.], [1000.8, 750.]],
            ),
        ];
        app.next_id = 3;
        app.sync_building_objects();
        app
    }
    #[test]
    fn boundary_alignment_partial_overlap_different_sampling_is_order_independent_and_idempotent() {
        let original = vec![
            line(1, &[[0., 0.], [1000., 0.]], false),
            line(2, &[[100., 0.8], [400., 0.6], [900., 0.4]], true),
        ];
        let mut a = original.clone();
        repair(&mut a, &Options::default()).unwrap();
        assert_eq!(a[0].points, original[0].points);
        assert_eq!(a[1].points, vec![[100., 0.], [400., 0.], [900., 0.]]);
        let once = a.clone();
        repair(&mut a, &Options::default()).unwrap();
        assert_eq!(a[1].points, once[1].points);
        let mut reversed = original.into_iter().rev().collect::<Vec<_>>();
        repair(&mut reversed, &Options::default()).unwrap();
        assert_eq!(reversed[0].points, once[1].points);
    }
    #[test]
    fn boundary_alignment_t_junction_and_corner_snap_to_finite_edges_and_vertices() {
        let mut a = vec![
            line(1, &[[0., 1000.], [0., 0.], [1000., 0.]], false),
            line(2, &[[250., 0.6], [250., 500.]], true),
            line(3, &[[-0.4, -0.3], [-100., -100.]], true),
            line(4, &[[1002., 0.], [1002., 500.]], true),
        ];
        repair(&mut a, &Options::default()).unwrap();
        assert_eq!(a[1].points[0], [250., 0.]);
        assert_eq!(a[2].points[0], [0., 0.]);
        assert_eq!(a[3].points[0], [1002., 0.]);
    }
    #[test]
    fn boundary_alignment_preserves_levels_angle_limit_and_displacement_bound() {
        let mut a = vec![
            line(1, &[[0., 0.], [1000., 0.]], false),
            line(2, &[[100., 0.5], [900., 0.5]], true),
            line(3, &[[100., 1.1], [900., 1.1]], true),
            line(4, &[[100., 0.], [900., 28.]], true),
        ];
        a[1].z = [0.5, 0.5];
        let original = a.clone();
        repair(
            &mut a,
            &Options {
                tolerance_mm: 30.,
                angle_deg: 1.,
            },
        )
        .unwrap();
        assert_eq!(a[1].points, original[1].points);
        assert_eq!(a[3].points, original[3].points);
        for (before, after) in original.iter().zip(&a) {
            assert_eq!(before.z, after.z);
            for (&p, &q) in before.points.iter().zip(&after.points) {
                assert!(distance(p, q) <= 30. + NUM);
            }
        }
        assert!(!compatible([0., 3000.], [3000., 6000.]));
        assert!(compatible([0., 3000.], [3000., 3000.]));
    }
    #[test]
    fn boundary_alignment_preview_apply_undo_and_conforming_mesh() {
        let mut app = slabs();
        let before = app.contours.clone();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert_eq!(app.contours, before, "preview must not edit the source");
        assert_eq!(preview.changes.len(), 1);
        app.apply_boundary_alignment(preview).unwrap();
        assert_eq!(app.contours[1].points[0], [1000., 250.]);
        assert_eq!(app.contours[1].points[3], [1000., 750.]);
        assert!(app.prepare_boundary_alignment().unwrap().changes.is_empty());
        let mesh = crate::plan_trace::meshing::generate(&app.contours, 250.).unwrap();
        assert!(mesh
            .elements
            .iter()
            .all(
                |e| crate::plan_trace::mesh_pack::valid_triangle(e.nodes.map(|n| {
                    let p = mesh.nodes[n].xy;
                    [p[0], p[1], 0.]
                }))
            ));
        for y in [250., 500., 750.] {
            assert_eq!(
                mesh.nodes
                    .iter()
                    .filter(|n| distance(n.xy, [1000., y]) < 1e-5)
                    .count(),
                1
            );
        }
        app.undo();
        assert_eq!(app.contours, before);
    }
    #[test]
    fn boundary_alignment_selection_locked_reference_and_stale_preview() {
        let mut app = slabs();
        app.selected = Some(1);
        app.selection_ids.insert(1);
        app.contours[1].placement.movement_locked = true;
        let fixed = app.contours[1].clone();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert!(!preview.changes.is_empty());
        assert_eq!(preview.after[1], fixed);
        app.contour_locks[0] = true;
        assert!(app.apply_boundary_alignment(preview).is_err());
        assert!(app.history.is_empty());
        app.contour_locks[0] = false;
        let preview = app.prepare_boundary_alignment().unwrap();
        app.contours[0].name = "changed after preview".into();
        assert!(app.apply_boundary_alignment(preview).is_err());
        assert!(app.history.is_empty());
    }
    #[test]
    fn boundary_alignment_invalid_collapse_is_atomic_and_curves_are_preserved() {
        let mut app = slabs();
        app.contours[1].points = vec![
            [1000.2, 250.],
            [1000.8, 250.],
            [1000.8, 750.],
            [1000.2, 750.],
        ];
        let before = app.contours.clone();
        assert!(app.prepare_boundary_alignment().is_err());
        assert_eq!(app.contours, before);
        assert!(app.history.is_empty());
        let mut app = slabs();
        app.contours[1].curves = vec![Curve::Arc([[1000.8, 250.], [1200., 500.], [1000.8, 750.]])];
        let before = app.contours.clone();
        let p = app.prepare_boundary_alignment().unwrap();
        assert_eq!(p.skipped, 1);
        assert!(p.changes.is_empty());
        assert_eq!(app.contours, before);
        let mut app = slabs();
        let points = app.contours[1].points.clone();
        app.contours[1].curves = (0..points.len())
            .map(|i| Curve::Line(points[i], points[(i + 1) % points.len()]))
            .collect();
        let p = app.prepare_boundary_alignment().unwrap();
        assert_eq!(p.after[1].points[0], [1000., 250.]);
        assert!(matches!(
            p.after[1].curves[0],
            Curve::Line([1000., 250.], [2000., 250.])
        ));
    }
    #[test]
    fn boundary_alignment_settings_roundtrip_and_legacy_defaults() {
        let mut app = slabs();
        app.boundary_alignment.options = Options {
            tolerance_mm: 2.5,
            angle_deg: 0.4,
        };
        let project = app.project_snapshot();
        let mut data = serde_json::to_value(project).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_value(data.clone()).unwrap(),
                PathBuf::from("boundary-test.slab.zip"),
            )
            .unwrap();
        assert!(restored.boundary_alignment.options == app.boundary_alignment.options);
        data["settings"]
            .as_object_mut()
            .unwrap()
            .remove("boundary_alignment_options");
        restored
            .apply_project(
                serde_json::from_value(data).unwrap(),
                PathBuf::from("boundary-test.slab.zip"),
            )
            .unwrap();
        assert!(restored.boundary_alignment.options == Options::default());
        assert!(!Options {
            tolerance_mm: f64::NAN,
            angle_deg: 1.
        }
        .valid());
    }
    #[test]
    fn boundary_alignment_linked_storeys_follow_together_and_locked_copy_is_an_anchor() {
        let mut app = slabs();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.replicate_contours_to_floors(&[2], &BTreeSet::from([1, 2]))
            .unwrap();
        app.selected = Some(2);
        app.selection_ids.insert(2);
        let before = app.contours.clone();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert_eq!(preview.changes.len(), 2);
        app.apply_boundary_alignment(preview).unwrap();
        assert!(app
            .contours
            .iter()
            .filter(|c| c.id != 1)
            .all(|c| c.points[0][0] == 1000.));
        app.undo();
        assert_eq!(app.contours, before);
        // Undo deliberately clears the selection; select the linked slab again.
        app.selected = Some(2);
        app.selection_ids.insert(2);
        let copy = app
            .contours
            .iter_mut()
            .find(|c| c.id != 1 && c.id != 2)
            .unwrap();
        copy.placement.movement_locked = true;
        app.sync_building_objects();
        let before = app.contours.clone();
        assert!(app.prepare_boundary_alignment().unwrap().changes.is_empty());
        assert_eq!(app.contours, before);
    }
    #[test]
    fn boundary_alignment_wall_openings_follow_and_load_values_survive() {
        let mut app = App::default();
        app.building.enabled = true;
        let mut wall = contour(2, Kind::Support, &[[100., 0.6], [900., 0.6]]);
        wall.placement.movement_locked = false;
        let mut hole = contour(3, Kind::WallOpening, &[[300., 0.6], [500., 0.6]]);
        hole.parent = Some(2);
        hole.placement.wall_opening_bottom_mm = 500.;
        hole.placement.wall_opening_height_mm = 1000.;
        app.contours = vec![
            contour(
                1,
                Kind::Slab,
                &[[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]],
            ),
            wall,
            hole,
        ];
        app.next_id = 4;
        app.sync_building_objects();
        let before = app.contours.clone();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert_eq!(preview.after[1].points, vec![[100., 0.], [900., 0.]]);
        assert_eq!(preview.after[2].points, vec![[300., 0.], [500., 0.]]);
        assert_eq!(preview.after[2].placement, before[2].placement);
        app.apply_boundary_alignment(preview).unwrap();
        app.undo();
        assert_eq!(app.contours, before);
        let mut app = slabs();
        let mut load = contour(3, Kind::LoadLine, &[[1000.6, 300.], [1000.6, 700.]]);
        load.load = Some(serde_json::from_value(serde_json::json!({"case_id": 1, "magnitude": {"value": 7.5, "units": "TonForce"}, "mesh_constraint": true, "closed": false})).unwrap());
        let original = load.load.clone();
        app.contours.push(load);
        app.next_id = 4;
        app.sync_building_objects();
        let preview = app.prepare_boundary_alignment().unwrap();
        assert_eq!(preview.after[2].points, vec![[1000., 300.], [1000., 700.]]);
        assert_eq!(preview.after[2].load, original);
    }
}
