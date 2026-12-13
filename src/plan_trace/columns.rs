//! Column joints and exact rigid-body footprints. Coordinates in mm.
use super::{
    building_mesh::Layout,
    fem::{beam::Section, shell},
    geometry::Point,
    model::{Contour, Kind},
};
use mini_fem::geo::{orient::Direction, unary_union, Intersects, LineString, Orient, Polygon};
use rstar::{RTree, RTreeObject, AABB};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
#[path = "rigid_mesh_snap.rs"]
pub(super) mod rigid_mesh_snap;
#[path = "wall_rigid.rs"]
mod wall_rigid;
pub(super) use wall_rigid::WallJointCache;
#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    pub z: f64,
    pub floor: u64,
    pub master: Point,
    pub bounds: [f64; 4],
    pub footprints: Vec<Footprint>,
    pub lower: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Footprint {
    pub column: u64,
    pub master: Point,
    pub bounds: [f64; 4],
    pub outline: Vec<Point>,
}
pub fn corners(b: [f64; 4]) -> [Point; 4] {
    [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]
}
pub fn section_corners(c: &Contour, s: &Section) -> [Point; 4] {
    let p = c.points[0];
    let (sin, cos) = c.column_angle.sin_cos();
    corners(bounds([0., 0.], s)).map(|q| {
        [
            p[0] + cos * q[0] - sin * q[1],
            p[1] + sin * q[0] + cos * q[1],
        ]
    })
}
fn envelope(q: &[Point]) -> [f64; 4] {
    [
        q.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min),
        q.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min),
        q.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max),
        q.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max),
    ]
}
pub fn contains(j: &Joint, p: Point) -> bool {
    j.footprints.iter().any(|f| footprint_contains(f, p))
}
pub fn footprint_contains(f: &Footprint, p: Point) -> bool {
    super::geometry::inside(p, &f.outline)
        || (0..f.outline.len()).any(|i| {
            let a = f.outline[i];
            let b = f.outline[(i + 1) % f.outline.len()];
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0] * d[0] + d[1] * d[1];
            let t = if l > 0. {
                ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l
            } else {
                0.
            };
            let t = t.clamp(0., 1.);
            (p[0] - a[0] - t * d[0]).hypot(p[1] - a[1] - t * d[1])
                < if f.outline.len() == 2 {
                    super::building_mesh::WELD_TOLERANCE_MM
                } else {
                    1e-6
                }
        })
}
pub fn bounds(p: Point, s: &Section) -> [f64; 4] {
    [
        p[0] - s.width_mm / 2.,
        p[1] - s.material.thickness_mm / 2.,
        p[0] + s.width_mm / 2.,
        p[1] + s.material.thickness_mm / 2.,
    ]
}
fn outlines_intersect(a: &[Point], b: &[Point]) -> bool {
    let line = |p: &[Point]| LineString::from(p.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>());
    if a.len() == 2 && b.len() == 2 {
        return line(a).intersects(&line(b));
    }
    if a.len() == 2 {
        return line(a).intersects(&Polygon::new(ring(b), vec![]));
    }
    if b.len() == 2 {
        return line(b).intersects(&Polygon::new(ring(a), vec![]));
    }
    let polygon = |p: &[Point]| {
        mini_fem::geo::Polygon::new(
            mini_fem::geo::LineString::from(p.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>()),
            vec![],
        )
    };
    mini_fem::geo::Intersects::intersects(&polygon(a), &polygon(b))
}
/// True source contact, including holes; a remote slab's elevation is not a joint.
fn plate_contact(column: &Contour, section: &Section, slab: &Contour, all: &[Contour]) -> bool {
    use mini_fem::geo::{Intersects, LineString, Polygon};
    let ring = |p: &[Point]| {
        let mut p = p.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>();
        if !p.is_empty() {
            p.push(p[0]);
        }
        LineString::from(p)
    };
    let footprint = Polygon::new(ring(&section_corners(column, section)), vec![]);
    let holes = all
        .iter()
        .filter(|c| c.active_hole() && c.parent == Some(slab.id))
        .map(|h| ring(&h.points))
        .collect();
    footprint.intersects(&Polygon::new(ring(&slab.points), holes))
}
fn ring(points: &[Point]) -> LineString<f64> {
    let mut points = points.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>();
    if let Some(&first) = points.first() {
        points.push(first);
    }
    LineString::from(points)
}

fn clean_union_ring(points: &mut Vec<Point>) {
    const TOL: f64 = super::building_mesh::WELD_TOLERANCE_MM;
    let close = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]) <= TOL;
    points.dedup_by(|a, b| close(*a, *b));
    // The Boolean union can leave tiny steps at almost coincident corners or
    // extra vertices where nearly collinear sides cross. The mesher already
    // treats those positions as one constraint within its weld tolerance.
    while points
        .first()
        .zip(points.last())
        .is_some_and(|(&a, &b)| close(a, b))
    {
        points.pop();
    }
    while points.len() >= 3 {
        let n = points.len();
        let redundant = (0..n).find(|&i| {
            let [a, p, b] = [points[(i + n - 1) % n], points[i], points[(i + 1) % n]];
            let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
            let [x, y] = [p[0] - a[0], p[1] - a[1]];
            let length = dx.hypot(dy);
            length > TOL
                && (0. ..=length * length).contains(&(x * dx + y * dy))
                && (x * dy - y * dx).abs() <= TOL * length
        });
        let Some(i) = redundant else { break };
        points.remove(i);
    }
}

fn mesh_perimeters(joint: &Joint) -> Vec<Vec<Point>> {
    let mut polygons = joint
        .footprints
        .iter()
        .filter(|f| f.outline.len() >= 3)
        .map(|f| Polygon::new(ring(&f.outline), vec![]).orient(Direction::Default))
        .collect::<Vec<_>>();
    let merged = polygons.len() > 1;
    if merged {
        polygons = unary_union(&polygons).0;
    }
    polygons
        .into_iter()
        .flat_map(|p| {
            let (outer, holes) = p.orient(Direction::Default).into_inner();
            std::iter::once(outer)
                .chain(holes)
                .filter_map(move |mut ring| {
                    ring.0.pop(); // Contour supplies the closing edge.
                    let mut points = ring.0.into_iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
                    if merged {
                        clean_union_ring(&mut points);
                    }
                    (points.len() >= 3).then_some(points)
                })
        })
        .chain(
            joint
                .footprints
                .iter()
                .filter(|f| f.outline.len() == 2)
                .map(|f| f.outline.clone()),
        )
        .collect()
}

#[derive(Clone)]
struct SpatialItem {
    bounds: AABB<Point>,
    id: u64,
}
impl RTreeObject for SpatialItem {
    type Envelope = AABB<Point>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}
fn spatial_bounds(bounds: [f64; 4]) -> AABB<Point> {
    AABB::from_corners([bounds[0], bounds[1]], [bounds[2], bounds[3]])
}

/// Only the geometry used by contact detection belongs to this snapshot.
/// Material E, display names, loads and unrelated source objects do not invalidate it.
#[derive(Clone)]
struct ContactSource {
    id: u64,
    kind: Kind,
    parent: Option<u64>,
    points: Vec<Point>,
    extent: [f64; 2],
    floor: u64,
    closed: bool,
    opening: Option<[f64; 2]>,
}
impl ContactSource {
    fn relevant(c: &Contour) -> bool {
        matches!(
            c.kind,
            Kind::Slab | Kind::Support | Kind::Beam | Kind::WallOpening
        ) || c.active_hole()
    }
    fn new(c: &Contour, layout: &Layout) -> Self {
        let hole = c.active_hole() || c.kind == Kind::WallOpening;
        Self {
            id: c.id,
            kind: c.kind,
            parent: c.parent,
            points: c.points.clone(),
            extent: if hole { [0., 0.] } else { layout.extent(c) },
            floor: if hole { 0 } else { layout.owner(c.id) },
            closed: c.closed(),
            opening: (c.kind == Kind::WallOpening).then_some([
                c.placement.wall_opening_bottom_mm,
                c.placement.wall_opening_height_mm,
            ]),
        }
    }
    fn matches(&self, c: &Contour, layout: &Layout) -> bool {
        self.id == c.id
            && self.kind == c.kind
            && self.parent == c.parent
            && self.points == c.points
            && self.closed == c.closed()
            && self.opening
                == (c.kind == Kind::WallOpening).then_some([
                    c.placement.wall_opening_bottom_mm,
                    c.placement.wall_opening_height_mm,
                ])
            && (c.active_hole()
                || c.kind == Kind::WallOpening
                || (self.extent == layout.extent(c) && self.floor == layout.owner(c.id)))
    }
}
enum ContactShape {
    Plate(Polygon<f64>),
    Path(LineString<f64>),
}
struct ContactBody {
    source: usize,
    extent: [f64; 2],
    shape: ContactShape,
}
struct ContactDomain {
    enabled: bool,
    levels: Vec<(u64, f64)>,
    sources: Vec<ContactSource>,
    bodies: Vec<ContactBody>,
    index: RTree<SpatialItem>,
}
impl ContactDomain {
    fn matches(&self, all: &[Contour], layout: Option<&Layout>) -> bool {
        if self.enabled != layout.is_some() {
            return false;
        }
        let Some(layout) = layout else {
            return true;
        };
        if !self
            .levels
            .iter()
            .copied()
            .eq(layout.levels.iter().map(|l| (l.id, l.z)))
        {
            return false;
        }
        let mut current = all.iter().filter(|c| ContactSource::relevant(c));
        self.sources
            .iter()
            .all(|s| current.next().is_some_and(|c| s.matches(c, layout)))
            && current.next().is_none()
    }
    fn new(all: &[Contour], layout: Option<&Layout>) -> Self {
        let sources = layout.map_or_else(Vec::new, |l| {
            all.iter()
                .filter(|c| ContactSource::relevant(c))
                .map(|c| ContactSource::new(c, l))
                .collect::<Vec<_>>()
        });
        let mut holes = BTreeMap::<u64, Vec<LineString<f64>>>::new();
        let mut wall_holes = BTreeMap::<u64, Vec<Contour>>::new();
        let walls = all
            .iter()
            .filter(|c| c.kind == Kind::Support)
            .map(|c| (c.id, c))
            .collect::<BTreeMap<_, _>>();
        for c in all.iter().filter(|c| c.kind == Kind::WallOpening) {
            if let Some(parent) = c.parent {
                wall_holes.entry(parent).or_default().push(c.clone());
            }
        }
        for c in all.iter().filter(|c| c.active_hole()) {
            if let Some(parent) = c.parent {
                holes.entry(parent).or_default().push(ring(&c.points));
            }
        }
        let mut bodies = vec![];
        let mut entries = vec![];
        for (source, s) in sources.iter().enumerate() {
            if !matches!(s.kind, Kind::Slab | Kind::Support | Kind::Beam) || s.points.is_empty() {
                continue;
            }
            if s.kind == Kind::Support {
                if let (Some(wall), Some(mut family)) = (walls.get(&s.id), wall_holes.remove(&s.id))
                {
                    family.push((*wall).clone());
                    if let Ok(patches) = crate::plan_trace::wall_openings::patches_from_path(
                        wall,
                        &family,
                        s.extent,
                        &wall.points,
                    ) {
                        for patch in patches {
                            entries.push(SpatialItem {
                                bounds: spatial_bounds(envelope(&patch.ends)),
                                id: bodies.len() as u64,
                            });
                            bodies.push(ContactBody {
                                source,
                                extent: patch.z,
                                shape: ContactShape::Path(LineString::from(
                                    patch.ends.map(|p| (p[0], p[1])).to_vec(),
                                )),
                            });
                        }
                    }
                    continue;
                }
            }
            let shape = if s.kind == Kind::Slab {
                ContactShape::Plate(Polygon::new(
                    ring(&s.points),
                    holes.remove(&s.id).unwrap_or_default(),
                ))
            } else {
                let path = if s.kind == Kind::Support && s.closed {
                    ring(&s.points)
                } else {
                    LineString::from(s.points.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>())
                };
                ContactShape::Path(path)
            };
            entries.push(SpatialItem {
                bounds: spatial_bounds(envelope(&s.points)),
                id: bodies.len() as u64,
            });
            bodies.push(ContactBody {
                source,
                extent: s.extent,
                shape,
            });
        }
        Self {
            enabled: layout.is_some(),
            levels: layout
                .map_or_else(Vec::new, |l| l.levels.iter().map(|v| (v.id, v.z)).collect()),
            sources,
            bodies,
            index: RTree::bulk_load(entries),
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
struct ColumnInput {
    id: u64,
    master: Point,
    outline: [Point; 4],
    extent: [f64; 2],
    floor: u64,
}
impl ColumnInput {
    fn new(c: &Contour, section: &Section, layout: Option<&Layout>) -> Self {
        Self {
            id: c.id,
            master: c.points[0],
            outline: section_corners(c, section),
            extent: layout.map_or([0., 0.], |l| l.extent(c)),
            floor: layout.map_or(0, |l| l.owner(c.id)),
        }
    }
    fn shares_end(&self, other: &Self) -> bool {
        self.extent
            .iter()
            .any(|z| other.extent.iter().any(|v| (z - v).abs() < 1e-5))
    }
}
struct CachedColumn {
    input: ColumnInput,
    footprint: Polygon<f64>,
    raw: Vec<Joint>,
}
impl CachedColumn {
    fn new(input: ColumnInput) -> Self {
        Self {
            footprint: Polygon::new(ring(&input.outline), vec![]),
            input,
            raw: vec![],
        }
    }
}
/// A drag changes one footprint, rather than rebuilding every slab polygon and
/// testing every column against every source. Neighbouring columns are dirtied
/// too: moving a column can create/remove their endpoint contacts.
#[derive(Default)]
pub(super) struct JointCache {
    domain: Option<ContactDomain>,
    columns: BTreeMap<u64, CachedColumn>,
    order: Vec<u64>,
    index: RTree<SpatialItem>,
    revision: u64,
    joints: Arc<Vec<Joint>>,
    #[cfg(test)]
    domain_builds: usize,
    #[cfg(test)]
    column_builds: usize,
}
impl JointCache {
    pub(super) fn has_rigid_zone(&self, column: u64) -> bool {
        self.columns.get(&column).is_some_and(|c| !c.raw.is_empty())
    }
    #[cfg(test)]
    pub(super) fn rebuild_counts(&self) -> (usize, usize) {
        (self.domain_builds, self.column_builds)
    }
    pub(super) fn refresh(
        &mut self,
        all: &[Contour],
        sections: &BTreeMap<u64, Section>,
        layout: Option<&Layout>,
    ) -> (u64, Arc<Vec<Joint>>) {
        let inputs = all
            .iter()
            .filter(|c| c.kind == Kind::Column && !c.points.is_empty())
            .filter_map(|c| sections.get(&c.id).map(|s| ColumnInput::new(c, s, layout)))
            .collect::<Vec<_>>();
        if inputs.is_empty() {
            if !self.order.is_empty() {
                self.columns.clear();
                self.order.clear();
                self.index = RTree::new();
                self.joints = Arc::new(vec![]);
                self.revision = self.revision.wrapping_add(1);
            }
            return (self.revision, self.joints.clone());
        }
        let domain_changed = self.domain.as_ref().is_none_or(|d| !d.matches(all, layout));
        let order = inputs.iter().map(|c| c.id).collect::<Vec<_>>();
        let mut dirty = BTreeSet::new();
        let current_ids = order.iter().copied().collect::<BTreeSet<_>>();
        let mut changed = self
            .columns
            .iter()
            .filter(|(id, _)| !current_ids.contains(*id))
            .map(|(_, c)| c.input.clone())
            .collect::<Vec<_>>();
        for input in &inputs {
            if self
                .columns
                .get(&input.id)
                .is_none_or(|c| c.input != *input)
            {
                changed.push(input.clone());
                if let Some(old) = self.columns.get(&input.id) {
                    changed.push(old.input.clone());
                }
                dirty.insert(input.id);
            }
        }
        if !domain_changed && changed.is_empty() && self.order == order {
            return (self.revision, self.joints.clone());
        }
        // Query the previous footprints before replacing changed/deleted columns.
        for input in &changed {
            for entry in self
                .index
                .locate_in_envelope_intersecting(&spatial_bounds(envelope(&input.outline)))
            {
                if let Some(other) = self.columns.get(&entry.id) {
                    if input.shares_end(&other.input) {
                        dirty.insert(entry.id);
                    }
                }
            }
        }
        self.columns.retain(|id, _| current_ids.contains(id));
        for input in inputs {
            if self.columns.get(&input.id).is_none_or(|c| c.input != input) {
                self.columns.insert(input.id, CachedColumn::new(input));
            }
        }
        self.order = order;
        if !changed.is_empty() {
            self.index = RTree::bulk_load(
                self.columns
                    .iter()
                    .map(|(&id, c)| SpatialItem {
                        bounds: spatial_bounds(envelope(&c.input.outline)),
                        id,
                    })
                    .collect(),
            );
        }
        // New footprints may touch one another, not just old footprints.
        for input in &changed {
            for entry in self
                .index
                .locate_in_envelope_intersecting(&spatial_bounds(envelope(&input.outline)))
            {
                if input.shares_end(&self.columns[&entry.id].input) {
                    dirty.insert(entry.id);
                }
            }
        }
        if domain_changed {
            self.domain = Some(ContactDomain::new(all, layout));
            dirty.extend(self.order.iter().copied());
            #[cfg(test)]
            {
                self.domain_builds += 1;
            }
        }
        let domain = self.domain.as_ref().unwrap();
        let rebuilt = dirty
            .into_iter()
            .filter_map(|id| {
                self.columns.get(&id).map(|c| {
                    let raw = column_joints(c, domain, &self.columns, &self.index);
                    (id, raw)
                })
            })
            .collect::<Vec<_>>();
        #[cfg(test)]
        {
            self.column_builds += rebuilt.len();
        }
        for (id, raw) in rebuilt {
            self.columns.get_mut(&id).unwrap().raw = raw;
        }
        let raw = self
            .order
            .iter()
            .flat_map(|id| self.columns[id].raw.iter().cloned())
            .collect();
        self.joints = Arc::new(merge_joints(raw));
        self.revision = self.revision.wrapping_add(1);
        (self.revision, self.joints.clone())
    }
}
fn column_joints(
    c: &CachedColumn,
    domain: &ContactDomain,
    columns: &BTreeMap<u64, CachedColumn>,
    index: &RTree<SpatialItem>,
) -> Vec<Joint> {
    let input = &c.input;
    let bounds = envelope(&input.outline);
    let query = spatial_bounds(bounds);
    let mut levels = BTreeMap::<i64, u64>::new();
    if domain.enabled {
        // Slabs at the same Z retain source order, including their owner priority.
        let mut bodies = domain
            .index
            .locate_in_envelope_intersecting(&query)
            .map(|e| e.id as usize)
            .collect::<Vec<_>>();
        bodies.sort_unstable();
        let mut ends = [false; 2];
        for id in bodies {
            let body = &domain.bodies[id];
            let source = &domain.sources[body.source];
            let slab_level = source.kind == Kind::Slab
                && body.extent[0] >= input.extent[0] - 1e-6
                && body.extent[0] <= input.extent[1] + 1e-6;
            let contacts = input.extent.map(|z| match source.kind {
                Kind::Slab | Kind::Beam => (body.extent[0] - z).abs() < 1e-5,
                Kind::Support => z >= body.extent[0] - 1e-5 && z <= body.extent[1] + 1e-5,
                _ => false,
            });
            if !slab_level && !contacts.into_iter().any(|v| v) {
                continue;
            }
            let intersects = match &body.shape {
                ContactShape::Plate(p) => c.footprint.intersects(p),
                ContactShape::Path(p) => c.footprint.intersects(p),
            };
            if !intersects {
                continue;
            }
            if slab_level {
                levels.insert((body.extent[0] * 1e6).round() as i64, source.floor);
            }
            for (end, contact) in ends.iter_mut().zip(contacts) {
                *end |= contact;
            }
        }
        for entry in index.locate_in_envelope_intersecting(&query) {
            if entry.id == input.id {
                continue;
            }
            let other = &columns[&entry.id];
            if input.shares_end(&other.input) && c.footprint.intersects(&other.footprint) {
                for (end, z) in input.extent.iter().enumerate() {
                    ends[end] |= other.input.extent.iter().any(|v| (z - v).abs() < 1e-5);
                }
            }
        }
        for (z, contact) in input.extent.into_iter().zip(ends) {
            if contact {
                let owner = domain
                    .levels
                    .iter()
                    .find(|(_, v)| (v - z).abs() < 1e-6)
                    .map_or(input.floor, |(id, _)| *id);
                levels.entry((z * 1e6).round() as i64).or_insert(owner);
            }
        }
    } else {
        levels.insert(0, input.floor);
    }
    levels
        .into_iter()
        .map(|(z, floor)| Joint {
            z: z as f64 / 1e6,
            floor,
            master: input.master,
            bounds,
            footprints: vec![Footprint {
                column: input.id,
                master: input.master,
                bounds,
                outline: input.outline.to_vec(),
            }],
            lower: input.extent[0],
        })
        .collect()
}
pub fn joints(
    all: &[Contour],
    sections: &BTreeMap<u64, Section>,
    layout: Option<&Layout>,
) -> Vec<Joint> {
    JointCache::default()
        .refresh(all, sections, layout)
        .1
        .as_ref()
        .clone()
}
/// Connected rigid bodies retain each source section; wall opt-ins are
/// independent of the global column-rigidity switch.
pub fn rigid_joints(
    all: &[Contour],
    settings: &shell::Settings,
    layout: Option<&Layout>,
    scene: Option<&shell::Scene>,
    step: f64,
) -> Vec<Joint> {
    let mut groups = if settings.rigid_columns {
        joints(all, &settings.columns, layout)
    } else {
        vec![]
    };
    groups.extend(
        WallJointCache::default()
            .refresh(all, settings, layout, scene, step)
            .1
            .iter()
            .cloned(),
    );
    merge_joints(groups)
}
fn merge_joints(groups: Vec<Joint>) -> Vec<Joint> {
    // Build connected components once. Restarting the pairwise search after
    // every merge made large column libraries cubic in the number of joints.
    let mut parents = (0..groups.len()).collect::<Vec<_>>();
    fn root(parents: &mut [usize], mut i: usize) -> usize {
        while parents[i] != i {
            parents[i] = parents[parents[i]];
            i = parents[i];
        }
        i
    }
    let mut planes = BTreeMap::<(u64, i64), Vec<usize>>::new();
    for (i, j) in groups.iter().enumerate() {
        planes
            .entry((j.floor, (j.z * 1e6).round() as i64))
            .or_default()
            .push(i);
    }
    for ids in planes.values_mut() {
        ids.sort_by(|&a, &b| groups[a].bounds[0].total_cmp(&groups[b].bounds[0]));
        for (at, &i) in ids.iter().enumerate() {
            for &j in &ids[at + 1..] {
                let (a, b) = (&groups[i], &groups[j]);
                if b.bounds[0] > a.bounds[2] + 1e-6 {
                    break;
                }
                if a.bounds[1] > b.bounds[3] + 1e-6 || b.bounds[1] > a.bounds[3] + 1e-6 {
                    continue;
                }
                if a.footprints.iter().any(|a| {
                    b.footprints
                        .iter()
                        .any(|b| outlines_intersect(&a.outline, &b.outline))
                }) {
                    let (a, b) = (root(&mut parents, i), root(&mut parents, j));
                    parents[b] = a;
                }
            }
        }
    }
    let mut merged = BTreeMap::<usize, Joint>::new();
    for (i, b) in groups.into_iter().enumerate() {
        let key = root(&mut parents, i);
        if let Some(a) = merged.get_mut(&key) {
            if b.lower < a.lower {
                a.master = b.master;
                a.lower = b.lower;
            }
            a.bounds = [
                a.bounds[0].min(b.bounds[0]),
                a.bounds[1].min(b.bounds[1]),
                a.bounds[2].max(b.bounds[2]),
                a.bounds[3].max(b.bounds[3]),
            ];
            // The AABB is only a search accelerator. It is not rigid material:
            // retain each actual section, including rotations and eccentricity.
            a.footprints.extend(b.footprints);
        } else {
            merged.insert(key, b);
        }
    }
    let groups = merged.into_values().collect();
    groups
}
pub fn meshing_sources(
    all: &[Contour],
    settings: &shell::Settings,
    layout: &mut Option<Layout>,
) -> Vec<Contour> {
    meshing_sources_with_step(all, settings, layout, 500.)
}
pub fn meshing_sources_with_step(
    all: &[Contour],
    settings: &shell::Settings,
    layout: &mut Option<Layout>,
    step: f64,
) -> Vec<Contour> {
    let joints = rigid_joints(all, settings, layout.as_ref(), None, step);
    meshing_sources_for_joints(all, settings, layout, step, joints, None)
}

pub(super) fn meshing_sources_with_rigid_snap(
    all: &[Contour],
    settings: &shell::Settings,
    layout: &mut Option<Layout>,
    step: f64,
    align_joints: bool,
    front_columns: Option<&mut Vec<super::meshing::FrontColumn>>,
) -> Result<(Vec<Contour>, rigid_mesh_snap::Alignment), String> {
    let (joints, outlines) = mesh_joints(all, settings, layout.as_ref(), step, align_joints)?;
    Ok((
        meshing_sources_for_joints(all, settings, layout, step, joints, front_columns),
        outlines,
    ))
}

fn mesh_joints(
    all: &[Contour],
    settings: &shell::Settings,
    layout: Option<&Layout>,
    step: f64,
    align_joints: bool,
) -> Result<(Vec<Joint>, rigid_mesh_snap::Alignment), String> {
    let mut joints = rigid_joints(all, settings, layout, None, step);
    let outlines = match layout {
        Some(layout) if align_joints => rigid_mesh_snap::adjust(
            all,
            layout,
            &mut joints,
            Some(step),
            super::app::boundary_alignment::MESH_TOLERANCE_MM,
        )?,
        _ => Default::default(),
    };
    Ok((joints, outlines))
}

pub(super) fn rigid_intersection_segments(
    all: &[Contour],
    settings: &shell::Settings,
    layout: Option<&Layout>,
    align_joints: bool,
) -> Result<Vec<(u64, super::intersections::Segment)>, String> {
    let mut joints = if settings.rigid_columns {
        joints(all, &settings.columns, layout)
    } else {
        vec![]
    };
    if let Some(layout) = layout.filter(|_| align_joints) {
        rigid_mesh_snap::adjust(
            all,
            layout,
            &mut joints,
            None,
            super::app::boundary_alignment::MESH_TOLERANCE_MM,
        )?;
    }
    let mut segments = Vec::new();
    let mut push_outline = |floor, z, points: Vec<Point>, owners: &[u64]| {
        let count = if points.len() > 2 { points.len() } else { 1 };
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)).take(count) {
            if (a[0] - b[0]).hypot(a[1] - b[1]) > super::building_mesh::WELD_TOLERANCE_MM {
                segments.push((
                    floor,
                    super::intersections::Segment {
                        ends: [a, b].map(|[x, y]| [x, y, z]),
                        owners: owners.to_vec(),
                    },
                ));
            }
        }
    };
    for joint in joints {
        let owners = joint
            .footprints
            .iter()
            .map(|f| f.column)
            .collect::<Vec<_>>();
        for points in mesh_perimeters(&joint) {
            push_outline(joint.floor, joint.z, points, &owners);
        }
    }
    for (points, floor, z, wall) in wall_rigid::outlines(all, settings, layout) {
        push_outline(floor, z, points, &[wall]);
    }
    Ok(segments)
}

fn meshing_sources_for_joints(
    all: &[Contour],
    settings: &shell::Settings,
    layout: &mut Option<Layout>,
    step: f64,
    joints: Vec<Joint>,
    mut front_columns: Option<&mut Vec<super::meshing::FrontColumn>>,
) -> Vec<Contour> {
    let keep_column_axes = layout.is_some() && all.iter().any(|c| c.kind == Kind::RigidLink);
    let mut output = all
        .iter()
        .filter(|c| c.kind != Kind::Column || keep_column_axes)
        .cloned()
        .collect::<Vec<_>>();
    let mut id = all.iter().map(|c| c.id).max().unwrap_or(0) + 1;

    let mut additions = vec![];
    let mut rigid_stations = BTreeMap::<u64, Vec<f64>>::new();
    if front_columns.is_some() {
        for j in &joints {
            for f in &j.footprints {
                rigid_stations.entry(f.column).or_default().push(j.z);
            }
        }
    }
    let mut add_column_front = |c: &Contour, center: Point, z: f64| {
        if let Some(columns) = front_columns.as_deref_mut() {
            if !rigid_stations.get(&c.id).is_some_and(|levels| {
                levels
                    .iter()
                    .any(|&level| (level - z).abs() < super::building_mesh::WELD_TOLERANCE_MM)
            }) {
                columns.push(super::meshing::FrontColumn::Axis {
                    center,
                    angle: c.column_angle,
                    z,
                });
            }
        }
    };
    for c in all.iter().filter(|c| c.kind == Kind::Column) {
        if let Some(&p) = c.points.first() {
            if let Some(l) = layout.as_ref() {
                if l.levels.iter().any(|v| v.id == l.owner(c.id)) {
                    let extent = l.extent(c);
                    for slab in all.iter().filter(|c| c.kind == Kind::Slab) {
                        let z = l.extent(slab)[0];
                        if z >= extent[0] - 1e-5
                            && z <= extent[1] + 1e-5
                            && settings
                                .columns
                                .get(&c.id)
                                .is_some_and(|s| plate_contact(c, s, slab, all))
                        {
                            additions.push((Kind::LoadPoint, vec![p], l.owner(slab.id), z));
                            add_column_front(c, p, z);
                        }
                    }
                }
            } else {
                additions.push((Kind::LoadPoint, vec![p], 0, 0.));
                add_column_front(c, p, 0.);
            }
        }
    }
    for j in joints {
        for footprint in &j.footprints {
            additions.push((Kind::LoadPoint, vec![footprint.master], j.floor, j.z));
        }
        for outline in mesh_perimeters(&j) {
            if let Some(columns) = front_columns.as_deref_mut() {
                columns.push(super::meshing::FrontColumn::RigidBoundary {
                    points: outline.clone(),
                    z: j.z,
                });
            }
            if outline.len() > 2 && super::model::valid(&outline).is_err() {
                // A union may touch at a vertex within the numerical tolerance.
                // Keep its edges as constraints without requiring a simple loop.
                additions.extend(
                    outline
                        .iter()
                        .zip(outline.iter().cycle().skip(1))
                        .filter(|(a, b)| {
                            (a[0] - b[0]).hypot(a[1] - b[1])
                                > super::building_mesh::WELD_TOLERANCE_MM
                        })
                        .map(|(&a, &b)| (Kind::Triangulation, vec![a, b], j.floor, j.z)),
                );
            } else {
                additions.push((Kind::Triangulation, outline, j.floor, j.z));
            }
        }
    }
    additions.extend(
        wall_rigid::outlines(all, settings, layout.as_ref())
            .into_iter()
            .map(|(points, floor, z, _)| (Kind::Triangulation, points, floor, z)),
    );
    for (kind, points, floor, z) in additions {
        let mut placement = super::model::Placement::default();
        if let Some(l) = layout.as_ref() {
            if let Some(level) = l.levels.iter().find(|v| v.id == floor) {
                placement.slab.offset_mm = z - level.z;
            }
        }
        let load = (kind == Kind::LoadPoint).then(|| super::loads::LoadData {
            direction: Default::default(),
            moment: false,
            additive: false,
            name: String::new(),
            mesh_constraint: true,
            case_id: u64::MAX,
            magnitude: super::loads::Magnitude {
                value: 0.,
                units: super::loads::ForceUnits::KiloNewton,
            },
            closed: false,
        });
        let support_open = kind == Kind::Triangulation && points.len() == 2;
        output.push(Contour {
            auxiliary_style: None,
            name: String::new(),
            placement,
            mesh_size_mm: 0.,
            column_angle: 0.,
            calculate_effective_length: false,
            restraint_mask: 4,
            use_foundation: false,
            foundation: None,
            id,
            kind,
            points,
            parent: None,
            curves: vec![],
            grid: None,
            support_open,
            refinement: None,
            load,
        });
        if let Some(l) = layout.as_mut() {
            l.owners.insert(id, floor);
        }
        id += 1;
    }

    output
}
pub fn attach(
    scene: &mut shell::Scene,
    mesh: &super::meshing::Mesh,
    all: &[Contour],
    settings: &shell::Settings,
    mesh_step: f64,
) -> Result<(), String> {
    let layout = mesh.building.as_ref().map(|d| &d.layout);
    let free_ids = all
        .iter()
        .filter(|c| c.is_free_beam())
        .map(|c| c.id)
        .collect::<std::collections::BTreeSet<_>>();
    let beam_nodes: rstar::RTree<[f64; 3]> = rstar::RTree::bulk_load(
        mesh.building
            .iter()
            .flat_map(|data| {
                data.beams.iter().flat_map(move |beam| {
                    beam.nodes.map(|n| {
                        let [x, y] = mesh.nodes[n].xy;
                        [x, y, data.z[n]]
                    })
                })
            })
            .collect(),
    );
    let load_pins = rstar::RTree::bulk_load(layout.map_or_else(Vec::new, |layout| {
        all.iter()
            .filter(|c| matches!(c.kind, Kind::LoadPoint | Kind::PointRestraint))
            .filter_map(|c| {
                c.points
                    .first()
                    .map(|&[x, y]| [x, y, layout.source_z(c, all)])
            })
            .collect()
    }));
    let tolerance = if free_ids.is_empty() {
        1e-6
    } else {
        super::building_mesh::WELD_TOLERANCE_MM
    };
    for c in all.iter().filter(|c| c.kind == Kind::Column) {
        let (Some(&p), Some(section)) = (c.points.first(), settings.columns.get(&c.id)) else {
            continue;
        };
        let extent = layout
            .map(|l| l.extent(c))
            .unwrap_or_else(|| settings.extent());
        let mut zs = if layout.is_some() {
            let mut zs = vec![extent[0], extent[1]];
            zs.extend(
                all.iter()
                    .filter(|slab| slab.kind == Kind::Slab && plate_contact(c, section, slab, all))
                    .map(|slab| layout.unwrap().extent(slab)[0])
                    .filter(|&z| z > extent[0] + 1e-6 && z < extent[1] - 1e-6),
            );
            if let Some(data) = &mesh.building {
                zs.extend(
                    data.rigid_links
                        .iter()
                        .flat_map(|s| std::iter::once(&s.master).chain(&s.slaves))
                        .filter_map(|a| (a.owner == c.id).then_some(a.xyz[2])),
                );
                let query = rstar::AABB::from_corners(
                    [p[0] - tolerance, p[1] - tolerance, extent[0]],
                    [p[0] + tolerance, p[1] + tolerance, extent[1]],
                );
                zs.extend(
                    beam_nodes
                        .locate_in_envelope_intersecting(&query)
                        .chain(load_pins.locate_in_envelope_intersecting(&query))
                        .filter(|q| {
                            (q[0] - p[0]).abs() < tolerance && (q[1] - p[1]).abs() < tolerance
                        })
                        .map(|p| p[2]),
                );
            }
            zs.sort_by(f64::total_cmp);
            zs.dedup_by(|a, b| (*a - *b).abs() < tolerance);
            zs
        } else if settings.enabled {
            let mut z = vec![extent[0], 0., extent[1]];
            z.sort_by(f64::total_cmp);
            z.dedup();
            z
        } else {
            vec![0.]
        };
        if c.placement.column_subdivide && zs.len() > 1 {
            let step = c.mesh_step(mesh_step);
            if !step.is_finite() || step <= 0. {
                return Err("Размер КЭ колонны должен быть положительным".into());
            }
            let mut levels = vec![zs[0]];
            for pair in zs.windows(2) {
                let count = (((pair[1] - pair[0]) / step - 1e-10).ceil() as usize).max(1);
                levels.extend(
                    (1..count).map(|i| pair[0] + (pair[1] - pair[0]) * i as f64 / count as f64),
                );
                levels.push(pair[1]);
            }
            zs = levels;
        }
        let mut nodes = vec![];
        for z in zs {
            let xyz = [p[0], p[1], z];
            let n = scene
                .xyz
                .iter()
                .position(|q| (0..3).all(|a| (q[a] - xyz[a]).abs() < tolerance))
                .unwrap_or_else(|| {
                    scene.xyz.push(xyz);
                    scene.xyz.len() - 1
                });
            while scene.plan.len() < scene.xyz.len() {
                let q = scene.xyz[scene.plan.len()];
                let closest = mesh
                    .nodes
                    .iter()
                    .enumerate()
                    .min_by(|(i, a), (j, b)| {
                        let distance = |i: usize, p: Point| {
                            (p[0] - q[0]).powi(2)
                                + (p[1] - q[1]).powi(2)
                                + (mesh.node_z(i) - q[2]).powi(2)
                        };
                        distance(*i, a.xy).total_cmp(&distance(*j, b.xy))
                    })
                    .map_or(usize::MAX, |(i, _)| i);
                scene.plan.push(closest);
            }
            nodes.push(n);
            if (layout.is_none() && !settings.enabled)
                || layout.is_none() && (z - extent[0]).abs() < 1e-6
            {
                scene.fixed.extend([3 * n, 3 * n + 1, 3 * n + 2]);
            }
            if layout.is_none() && settings.enabled && (z - extent[1]).abs() < 1e-6 {
                scene.fixed.extend([3 * n, 3 * n + 1]);
            }
        }
        scene.support_nodes.insert(c.id, nodes.clone());
        for pair in nodes.windows(2) {
            if pair[0] != pair[1] {
                scene.beams.push(shell::BeamGeometry {
                    end_releases: [0; 2],
                    rigid_offset_mm: [0.; 2],
                    roll_angle_rad: c.column_angle,
                    id: c.id,
                    nodes: [pair[0], pair[1]],
                    section: section.clone(),
                });
            }
        }
    }
    Ok(())
}
#[derive(Clone)]
pub struct Rigid {
    pub master: usize,
    pub nodes: Vec<usize>,
}
pub fn rigid(
    all: &[Contour],
    settings: &shell::Settings,
    mesh: &super::meshing::Mesh,
    scene: &shell::Scene,
) -> Vec<Rigid> {
    let outlines = mesh
        .building
        .as_ref()
        .map_or(&[][..], |d| d.rigid_alignment.outlines.as_slice());
    rigid_joints(
        all,
        settings,
        mesh.building.as_ref().map(|d| &d.layout),
        Some(scene),
        mesh.building.as_ref().map_or(500., |d| d.wall_mesh_step),
    )
    .into_iter()
    .filter_map(|mut j| {
        if !outlines.is_empty() {
            rigid_mesh_snap::apply(&mut j, outlines);
        }
        let master = scene.xyz.iter().position(|p| {
            (p[0] - j.master[0]).abs() < 1e-6
                && (p[1] - j.master[1]).abs() < 1e-6
                && (p[2] - j.z).abs() < 1e-6
        })?;
        let nodes = scene
            .xyz
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                (p[2] - j.z).abs() < 1e-6
                    && p[0] >= j.bounds[0] - 1e-6
                    && p[0] <= j.bounds[2] + 1e-6
                    && p[1] >= j.bounds[1] - 1e-6
                    && p[1] <= j.bounds[3] + 1e-6
                    && contains(&j, [p[0], p[1]])
            })
            .map(|(n, _)| n)
            .collect();
        Some(Rigid { master, nodes })
    })
    .collect()
}

pub(super) fn append_contour_rigid_links(
    mut groups: Vec<Rigid>,
    mesh: &super::meshing::Mesh,
    scene: &shell::Scene,
) -> Result<Vec<Rigid>, String> {
    use super::{building_mesh::WELD_TOLERANCE_MM, rigid_links::Attachment};
    use rstar::{primitives::GeomWithData, RTree, AABB};
    use std::collections::BTreeSet;
    let Some(data) = mesh.building.as_ref().filter(|d| !d.rigid_links.is_empty()) else {
        return Ok(groups);
    };
    let mut membership = BTreeSet::new();
    let wanted = data
        .rigid_links
        .iter()
        .flat_map(|s| std::iter::once(s.master.owner).chain(s.slaves.iter().map(|a| a.owner)))
        .collect::<BTreeSet<_>>();
    for surface in &scene.surfaces {
        let owner = surface
            .support
            .or_else(|| surface.display.first().map(|&i| data.element_slabs[i]));
        if let Some(owner) = owner.filter(|id| wanted.contains(id)) {
            membership.extend(surface.nodes.iter().map(|&n| (owner, n)));
        }
    }
    for beam in scene.beams.iter().filter(|b| wanted.contains(&b.id)) {
        membership.extend(beam.nodes.map(|n| (beam.id, n)));
    }
    let index = RTree::bulk_load(
        membership
            .into_iter()
            .map(|(id, n)| GeomWithData::new(scene.xyz[n], (id, n)))
            .collect(),
    );
    let mut owners = BTreeMap::new();
    let mut master_group = BTreeMap::new();
    for (i, group) in groups.iter().enumerate() {
        master_group.insert(group.master, i);
        for node in std::iter::once(group.master).chain(group.nodes.iter().copied()) {
            owners.insert(node, group.master);
        }
    }
    fn representative(parents: &mut BTreeMap<usize, usize>, mut n: usize) -> usize {
        while parents[&n] != n {
            let parent = parents[&n];
            let grandparent = parents[&parent];
            parents.insert(n, grandparent);
            n = grandparent;
        }
        n
    }
    let mut explicit_parents = BTreeMap::new();
    let mut explicit_masters = BTreeSet::new();
    let mut explicit_slaves = BTreeSet::new();
    for station in &data.rigid_links {
        let contour = station.contour;
        let resolve = |a: Attachment| {
            let radius = WELD_TOLERANCE_MM;
            let bounds = AABB::from_corners(a.xyz.map(|v| v - radius), a.xyz.map(|v| v + radius));
            let distance = |p: &[f64; 3]| {
                p.iter()
                    .zip(a.xyz)
                    .map(|(x, y)| (x - y).powi(2))
                    .sum::<f64>()
            };
            index.locate_in_envelope_intersecting(&bounds)
                .filter(|entry| entry.data.0 == a.owner)
                .min_by(|p, q| distance(p.geom()).total_cmp(&distance(q.geom())).then(p.data.1.cmp(&q.data.1)))
                .map(|entry| entry.data.1)
                .ok_or_else(|| format!(
                    "АЖТ {contour}: объект {} не содержит узел ({:.3}, {:.3}, {:.3}) мм. Проверьте сетку и пересечение.",
                    a.owner, a.xyz[0], a.xyz[1], a.xyz[2]
                ))
        };
        let master = resolve(station.master)?;
        let nodes = station
            .slaves
            .iter()
            .copied()
            .map(resolve)
            .collect::<Result<Vec<_>, _>>()?;
        for &n in std::iter::once(&master).chain(&nodes) {
            if owners.get(&n).is_some_and(|&m| m != master) {
                return Err(format!(
                    "АЖТ {contour}: узел {} уже входит в АЖТ с другим ведущим узлом",
                    n + 1
                ));
            }
            explicit_parents.entry(n).or_insert(n);
        }
        explicit_masters.insert(master);
        explicit_slaves.extend(nodes.iter().copied());
        for n in nodes {
            let a = representative(&mut explicit_parents, master);
            let b = representative(&mut explicit_parents, n);
            if a != b {
                explicit_parents.insert(a.max(b), a.min(b));
            }
        }
    }
    let mut components = BTreeMap::<usize, Vec<usize>>::new();
    let nodes = explicit_parents.keys().copied().collect::<Vec<_>>();
    for n in nodes {
        let root = representative(&mut explicit_parents, n);
        components.entry(root).or_default().push(n);
    }
    for nodes in components.into_values() {
        let mut original = nodes
            .iter()
            .filter(|n| master_group.contains_key(n))
            .copied();
        let fixed_master = original.next();
        if let Some(other) = original.next() {
            return Err(format!(
                "АЖТ объединяют два автоматических АЖТ с ведущими узлами {} и {}",
                fixed_master.unwrap() + 1,
                other + 1,
            ));
        }
        // Two explicit stations sharing a physical node form one rigid body.
        // Prefer a root of the explicit relations, then its stable mesh node ID.
        let master = fixed_master.unwrap_or_else(|| {
            nodes
                .iter()
                .copied()
                .filter(|n| explicit_masters.contains(n))
                .min_by_key(|n| (explicit_slaves.contains(n), *n))
                .expect("every explicit component contains a master")
        });
        let i = *master_group.entry(master).or_insert_with(|| {
            groups.push(Rigid {
                master,
                nodes: vec![master],
            });
            groups.len() - 1
        });
        groups[i].nodes.extend(nodes);
        groups[i].nodes.sort_unstable();
        groups[i].nodes.dedup();
    }
    Ok(groups)
}

pub fn tag_mesh(mesh: &mut super::meshing::Mesh, all: &[Contour], settings: &shell::Settings) {
    let js = joints(
        all,
        &settings.columns,
        mesh.building.as_ref().map(|d| &d.layout),
    );
    for c in all.iter().filter(|c| c.kind == Kind::Column) {
        let Some(&p) = c.points.first() else {
            continue;
        };
        let floor = mesh.contour_floor(c.id);
        let extent = mesh
            .building
            .as_ref()
            .map_or([0., 0.], |d| d.layout.extent(c));
        let z = extent[0];
        let top = extent[1];
        let nodes = mesh
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| {
                let at = mesh.node_z(*i);
                if at < z - 1e-6 || at > top + 1e-6 {
                    return false;
                }
                if settings.rigid_columns {
                    js.iter()
                        .find(|j| {
                            (j.z - at).abs() < 1e-6
                                && p[0] >= j.bounds[0]
                                && p[0] <= j.bounds[2]
                                && p[1] >= j.bounds[1]
                                && p[1] <= j.bounds[3]
                        })
                        .is_some_and(|j| {
                            n.xy[0] >= j.bounds[0] - 1e-6
                                && n.xy[0] <= j.bounds[2] + 1e-6
                                && n.xy[1] >= j.bounds[1] - 1e-6
                                && n.xy[1] <= j.bounds[3] + 1e-6
                                && contains(j, n.xy)
                        })
                } else {
                    (n.xy[0] - p[0]).hypot(n.xy[1] - p[1]) < 1e-6
                }
            })
            .map(|(i, _)| i)
            .collect();
        mesh.support_boundary.insert(c.id, nodes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_trace::{
        building_mesh::{generate, Level},
        fem,
        loads::{ForceUnits, LoadCase, LoadData, Magnitude},
        quad_mesh,
    };
    fn c(id: u64, kind: Kind, points: Vec<Point>) -> Contour {
        Contour {
            auxiliary_style: None,
            name: String::new(),
            placement: Default::default(),
            mesh_size_mm: 0.,
            column_angle: 0.,
            calculate_effective_length: false,
            restraint_mask: 4,
            use_foundation: false,
            foundation: None,
            id,
            kind,
            points,
            parent: None,
            curves: vec![],
            grid: None,
            support_open: false,
            refinement: None,
            load: None,
        }
    }
    fn column_attachment_mesh(all: &[Contour]) -> super::super::meshing::Mesh {
        let layout = Layout {
            levels: vec![Level {
                id: 1,
                z: 0.,
                top: 3000.,
            }],
            owners: all.iter().map(|c| (c.id, 1)).collect(),
            ..Default::default()
        };
        super::super::meshing::Mesh {
            building: Some(
                serde_json::from_value(serde_json::json!({
                    "layout": layout, "z": [], "node_floors": [], "element_floors": [],
                    "element_slabs": [], "walls": [], "beams": []
                }))
                .unwrap(),
            ),
            nodes: vec![],
            quads: vec![],
            elements: vec![],
            edges: vec![],
            constrained_nodes: Default::default(),
            constrained_edges: Default::default(),
            support_boundary: Default::default(),
        }
    }
    #[test]
    fn column_subdivision_is_opt_in_and_uses_project_or_individual_step() {
        let mut all = vec![c(1, Kind::Column, vec![[0., 0.]])];
        let mesh = column_attachment_mesh(&all);
        let mut settings = shell::Settings::default();
        settings.columns.insert(
            1,
            Section {
                width_mm: 250.,
                material: crate::plan_trace::stiffness::column_material(),
            },
        );
        for (enabled, size, expected) in [(false, 100., 1), (true, 0., 6), (true, 750., 4)] {
            all[0].placement.column_subdivide = enabled;
            all[0].mesh_size_mm = size;
            let mut scene = shell::Scene::default();
            attach(&mut scene, &mesh, &all, &settings, 500.).unwrap();
            assert_eq!(scene.beams.len(), expected);
            assert!(scene.beams.iter().all(|beam| beam.id == 1));
            let z = scene.support_nodes[&1]
                .iter()
                .map(|&n| scene.xyz[n][2])
                .collect::<Vec<_>>();
            let step = 3000. / expected as f64;
            assert_eq!(
                z,
                (0..=expected).map(|i| i as f64 * step).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn column_subdivision_off_keeps_plate_beam_force_restraint_and_rigid_link_nodes() {
        use crate::plan_trace::{
            building_mesh::Beam,
            meshing::Node,
            rigid_links::{Attachment, Station},
        };
        let mut all = vec![
            c(1, Kind::Column, vec![[0., 0.]]),
            c(
                2,
                Kind::Slab,
                vec![
                    [-1000., -1000.],
                    [1000., -1000.],
                    [1000., 1000.],
                    [-1000., 1000.],
                ],
            ),
            c(3, Kind::LoadPoint, vec![[0., 0.]]),
            c(4, Kind::PointRestraint, vec![[0., 0.]]),
            c(5, Kind::Beam, vec![[0., 0.], [1000., 0.]]),
        ];
        all[0].mesh_size_mm = 100.;
        for (contour, z) in all.iter_mut().skip(1).zip([900., 1200., 1500., 1800.]) {
            contour.placement.slab.offset_mm = z;
        }
        let mut mesh = column_attachment_mesh(&all);
        mesh.nodes = vec![
            Node {
                id: 1,
                xy: [0., 0.],
            },
            Node {
                id: 2,
                xy: [1000., 0.],
            },
        ];
        let data = mesh.building.as_mut().unwrap();
        data.z = vec![1800.; 2];
        data.node_floors = vec![1; 2];
        data.beams.push(Beam {
            id: 5,
            nodes: [0, 1],
            roll_angle_rad: 0.,
        });
        data.rigid_links = vec![
            Station {
                contour: 6,
                master: Attachment {
                    owner: 1,
                    xyz: [0., 0., 2400.],
                },
                slaves: vec![Attachment {
                    owner: 2,
                    xyz: [1000., 0., 2400.],
                }],
            },
            Station {
                contour: 7,
                master: Attachment {
                    owner: 2,
                    xyz: [1000., 0., 2100.],
                },
                slaves: vec![Attachment {
                    owner: 1,
                    xyz: [0., 0., 2100.],
                }],
            },
        ];
        let mut settings = shell::Settings::default();
        settings.columns.insert(
            1,
            Section {
                width_mm: 250.,
                material: crate::plan_trace::stiffness::column_material(),
            },
        );
        let mut scene = shell::Scene {
            xyz: vec![[0., 0., 1800.], [1000., 0., 1800.]],
            plan: vec![0, 1],
            ..Default::default()
        };
        attach(&mut scene, &mesh, &all, &settings, 200.).unwrap();
        let nodes = &scene.support_nodes[&1];
        assert_eq!(
            nodes.iter().map(|&n| scene.xyz[n][2]).collect::<Vec<_>>(),
            [0., 900., 1200., 1500., 1800., 2100., 2400., 3000.]
        );
        assert!(nodes.contains(&0)); // The beam's existing physical endpoint is reused.
        assert_eq!(scene.beams.len(), 7);
    }
    fn cached_contact_fixture() -> (Vec<Contour>, BTreeMap<u64, Section>, Layout) {
        let mut all = vec![c(
            100,
            Kind::Slab,
            vec![[0., 0.], [100000., 0.], [100000., 10000.], [0., 10000.]],
        )];
        let mut sections = BTreeMap::new();
        let mut layout = Layout {
            levels: vec![Level {
                id: 1,
                z: 0.,
                top: 3000.,
            }],
            ..Default::default()
        };
        layout.owners.insert(100, 1);
        for id in 1..=32 {
            all.push(c(id, Kind::Column, vec![[id as f64 * 2000., 2000.]]));
            layout.owners.insert(id, 1);
            sections.insert(
                id,
                Section {
                    width_mm: 250.,
                    material: crate::plan_trace::stiffness::column_material(),
                },
            );
        }
        (all, sections, layout)
    }
    #[test]
    fn joint_cache_rebuilds_only_moved_column_and_ignores_material_and_name() {
        let (mut all, mut sections, layout) = cached_contact_fixture();
        let mut cache = JointCache::default();
        let (revision, first) = cache.refresh(&all, &sections, Some(&layout));
        assert_eq!(first.len(), 32);
        assert_eq!(cache.column_builds, 32);
        assert_eq!(cache.domain_builds, 1);
        let material = &mut sections.get_mut(&1).unwrap().material;
        material.e_mpa *= 2.;
        material.nu = 0.25;
        material.weight.value = 0.;
        all[1].name = "renamed".into();
        let (same, again) = cache.refresh(&all, &sections, Some(&layout));
        assert_eq!(same, revision);
        assert!(Arc::ptr_eq(&first, &again));
        all[1].points[0][0] += 50.;
        let (_, moved) = cache.refresh(&all, &sections, Some(&layout));
        assert_eq!(cache.column_builds, 33);
        assert_eq!(cache.domain_builds, 1);
        assert_eq!(moved.as_ref(), &joints(&all, &sections, Some(&layout)));
        assert_eq!(moved[0].master, [2050., 2000.]);
        assert_eq!(&moved[1..], &first[1..]);
        sections.get_mut(&1).unwrap().width_mm += 100.;
        let (_, wider) = cache.refresh(&all, &sections, Some(&layout));
        assert_eq!(cache.column_builds, 34);
        assert_eq!(wider[0].bounds, [1875., 1625., 2225., 2375.]);
    }
    #[test]
    fn joint_cache_invalidates_when_parent_hole_or_plate_changes() {
        let (mut all, sections, mut layout) = cached_contact_fixture();
        let mut hole = c(
            101,
            Kind::Hole,
            vec![
                [1500., 1500.],
                [2500., 1500.],
                [2500., 2500.],
                [1500., 2500.],
            ],
        );
        hole.parent = Some(100);
        all.push(hole);
        layout.owners.insert(101, 1);
        let mut cache = JointCache::default();
        let (_, with_hole) = cache.refresh(&all, &sections, Some(&layout));
        assert!(!with_hole.iter().any(|j| j.master == [2000., 2000.]));
        for p in &mut all.last_mut().unwrap().points {
            p[1] += 5000.;
        }
        let (_, without_hole) = cache.refresh(&all, &sections, Some(&layout));
        assert!(without_hole.iter().any(|j| j.master == [2000., 2000.]));
        assert_eq!(cache.domain_builds, 2);
        for p in &mut all[0].points {
            p[1] += 20000.;
        }
        let (_, remote) = cache.refresh(&all, &sections, Some(&layout));
        assert!(remote.is_empty());
        assert_eq!(cache.domain_builds, 3);
    }

    #[test]
    fn wall_opening_joint_cache_never_connects_column_through_a_void() {
        let mut wall = c(100, Kind::Support, vec![[0., 0.], [4000., 0.]]);
        wall.support_open = true;
        let mut opening = c(101, Kind::WallOpening, vec![[1500., 0.], [2500., 0.]]);
        opening.parent = Some(100);
        opening.placement.wall_opening_height_mm = 3000.;
        let mut all = vec![c(1, Kind::Column, vec![[2000., 0.]]), wall, opening];
        let section = Section {
            width_mm: 250.,
            material: crate::plan_trace::stiffness::column_material(),
        };
        let sections = BTreeMap::from([(1, section)]);
        let layout = Layout {
            levels: vec![Level {
                id: 1,
                z: 0.,
                top: 3000.,
            }],
            owners: BTreeMap::from([(1, 1), (100, 1), (101, 1)]),
            ..Default::default()
        };
        let mut cache = JointCache::default();
        let (_, empty) = cache.refresh(&all, &sections, Some(&layout));
        assert!(empty.is_empty());
        all[2].placement.wall_opening_height_mm = 2000.;
        let (_, lintel) = cache.refresh(&all, &sections, Some(&layout));
        assert_eq!(lintel.len(), 1);
        assert_eq!(lintel[0].z, 3000.);
        assert_eq!(cache.domain_builds, 2);
        all[2].placement.wall_opening_bottom_mm = 1000.;
        let (_, sill) = cache.refresh(&all, &sections, Some(&layout));
        assert_eq!(sill.len(), 1);
        assert_eq!(sill[0].z, 0.);
        assert_eq!(cache.domain_builds, 3);
    }
    #[test]
    fn joint_cache_refreshes_neighbour_end_contact_and_merges_after_move_or_delete() {
        let mut all = vec![
            c(1, Kind::Column, vec![[0., 0.]]),
            c(2, Kind::Column, vec![[100., 0.]]),
        ];
        let section = Section {
            width_mm: 250.,
            material: crate::plan_trace::stiffness::column_material(),
        };
        let sections = BTreeMap::from([(1, section.clone()), (2, section)]);
        let layout = Layout {
            levels: vec![Level {
                id: 1,
                z: 0.,
                top: 3000.,
            }],
            owners: BTreeMap::from([(1, 1), (2, 1)]),
            ..Default::default()
        };
        let mut cache = JointCache::default();
        let (_, touching) = cache.refresh(&all, &sections, Some(&layout));
        assert_eq!(touching.len(), 2);
        assert_eq!(touching[0].bounds, [-125., -375., 225., 375.]);
        all[1].points[0][0] = 1000.;
        let (_, separated) = cache.refresh(&all, &sections, Some(&layout));
        assert!(separated.is_empty());
        assert_eq!(cache.column_builds, 4);
        all[1].points[0][0] = 100.;
        let (_, touching_again) = cache.refresh(&all, &sections, Some(&layout));
        assert_eq!(touching_again.as_ref(), touching.as_ref());
        assert_eq!(cache.column_builds, 6);
        all.pop();
        let (_, single) = cache.refresh(&all, &sections, Some(&layout));
        assert!(single.is_empty());
        assert_eq!(cache.column_builds, 7);
    }
    #[test]
    fn eccentric_columns_keep_each_footprint_and_exclude_empty_envelope_corners() {
        let all = vec![
            c(1, Kind::Column, vec![[0., 0.]]),
            c(2, Kind::Column, vec![[100., 50.]]),
        ];
        let section = Section {
            width_mm: 250.,
            material: crate::plan_trace::stiffness::column_material(),
        };
        let layout = Layout {
            legacy_wall_extent: None,
            levels: vec![
                Level {
                    id: 1,
                    z: 0.,
                    top: 3000.,
                },
                Level {
                    id: 2,
                    z: 3000.,
                    top: 6000.,
                },
            ],
            owners: BTreeMap::from([(1, 1), (2, 2)]),
        };
        let groups = joints(
            &all,
            &BTreeMap::from([(1, section.clone()), (2, section)]),
            Some(&layout),
        );
        let g = groups.iter().find(|g| g.z == 3000.).unwrap();
        assert_eq!(g.master, [0., 0.]);
        assert_eq!(g.bounds, [-125., -375., 225., 425.]);
        assert_eq!(g.footprints.len(), 2);
        assert_eq!(g.footprints[0].column, 1);
        assert_eq!(g.footprints[1].column, 2);
        assert_eq!(g.footprints[0].master, [0., 0.]);
        assert_eq!(g.footprints[1].master, [100., 50.]);
        assert!(contains(g, [0., 0.]) && contains(g, [100., 50.]));
        assert!(
            !contains(g, [-125., 425.]),
            "the joint AABB must not become rigid material"
        );
        assert!(!contains(g, [225., -375.]));
        let settings = shell::Settings {
            rigid_columns: true,
            columns: BTreeMap::from([
                (
                    1,
                    Section {
                        width_mm: 250.,
                        material: crate::plan_trace::stiffness::column_material(),
                    },
                ),
                (
                    2,
                    Section {
                        width_mm: 250.,
                        material: crate::plan_trace::stiffness::column_material(),
                    },
                ),
            ]),
            ..Default::default()
        };
        let mut source_layout = Some(layout.clone());
        let sources = meshing_sources(&all, &settings, &mut source_layout);
        let boundaries = sources
            .iter()
            .filter(|c| c.kind == Kind::Triangulation)
            .collect::<Vec<_>>();
        assert_eq!(boundaries.len(), 1);
        let expected_corners = [
            [-125., -375.],
            [125., -375.],
            [125., -325.],
            [225., -325.],
            [225., 425.],
            [-25., 425.],
            [-25., 375.],
            [-125., 375.],
        ];
        assert_eq!(boundaries[0].points.len(), expected_corners.len());
        for [x, y] in expected_corners {
            assert!(boundaries[0]
                .points
                .iter()
                .any(|p| (p[0] - x).hypot(p[1] - y) < 1e-6));
        }
        let mesh = super::super::meshing::Mesh {
            building: Some(Box::new(super::super::building_mesh::Data {
                layout,
                wall_mesh_step: 0.,
                wall_mesh: None,
                wall_quads: vec![],
                wall_quad_options: Default::default(),
                joint_alignment: Default::default(),
                rigid_alignment: Default::default(),
                contacts: vec![],
                rigid_links: vec![],
                z: vec![],
                node_floors: vec![],
                element_floors: vec![],
                element_slabs: vec![],
                walls: vec![],
                beams: vec![],
            })),
            nodes: vec![],
            quads: vec![],
            elements: vec![],
            edges: vec![],
            constrained_nodes: Default::default(),
            constrained_edges: Default::default(),
            support_boundary: Default::default(),
        };
        let scene = shell::Scene {
            xyz: vec![[0., 0., 3000.], [100., 50., 3000.], [-125., 425., 3000.]],
            ..Default::default()
        };
        let links = rigid(&all, &settings, &mesh, &scene);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].master, 0);
        assert_eq!(links[0].nodes, vec![0, 1]);
    }

    #[test]
    fn almost_coincident_column_sections_supply_one_valid_perimeter() {
        let center = [134030., 64080.];
        let column = |id, angle| {
            let mut column = c(id, Kind::Column, vec![center]);
            column.column_angle = angle;
            column
        };
        let all = vec![column(1, 0.), column(2, 1.57079633)];
        let section = Section {
            width_mm: 500.,
            material: fem::element::Material {
                thickness_mm: 500.,
                ..crate::plan_trace::stiffness::column_material()
            },
        };
        // This rounded quarter turn produced union edges of 9.54e-7 mm.
        let expected = section_corners(&all[0], &section);
        let settings = shell::Settings {
            rigid_columns: true,
            columns: [(1, section.clone()), (2, section)].into(),
            ..Default::default()
        };
        let prepared = meshing_sources(&all, &settings, &mut None);
        let perimeters = prepared
            .iter()
            .filter(|c| c.kind == Kind::Triangulation)
            .collect::<Vec<_>>();
        assert_eq!(perimeters.len(), 1);
        let perimeter = perimeters[0];
        super::super::model::valid(&perimeter.points).unwrap();
        assert_eq!(perimeter.points.len(), 4);
        for [x, y] in expected {
            assert!(perimeter.points.iter().any(
                |p| (p[0] - x).hypot(p[1] - y) < super::super::building_mesh::WELD_TOLERANCE_MM
            ));
        }
    }

    #[test]
    fn smaller_column_sharing_outer_sides_does_not_create_25_mm_constraints() {
        use crate::plan_trace::meshing::Backend;
        let slab = c(
            3,
            Kind::Slab,
            vec![
                [-2400., -2200.],
                [2400., -2200.],
                [2400., 2200.],
                [-2400., 2200.],
            ],
        );
        let mut all = vec![
            c(1, Kind::Column, vec![[70., 80.]]),
            c(2, Kind::Column, vec![[70., 80.]]),
            slab,
        ];
        let section = |thickness_mm| Section {
            width_mm: 400.,
            material: fem::element::Material {
                thickness_mm,
                ..crate::plan_trace::stiffness::column_material()
            },
        };
        let outer = section_corners(&all[0], &section(600.));
        let inner = section_corners(&all[1], &section(550.));
        let settings = shell::Settings {
            rigid_columns: true,
            columns: BTreeMap::from([(1, section(600.)), (2, section(550.))]),
            ..Default::default()
        };
        let layout = Layout {
            levels: vec![
                Level {
                    id: 1,
                    z: 0.,
                    top: 3000.,
                },
                Level {
                    id: 2,
                    z: 3000.,
                    top: 6000.,
                },
            ],
            owners: BTreeMap::from([(1, 1), (2, 2), (3, 2), (4, 2)]),
            ..Default::default()
        };
        let build = |all: &[Contour], backend| {
            let mut layout = Some(layout.clone());
            let mut fronts = vec![];
            let (sources, _) = meshing_sources_with_rigid_snap(
                all,
                &settings,
                &mut layout,
                400.,
                true,
                Some(&mut fronts),
            )
            .unwrap();
            let perimeters = sources
                .iter()
                .filter(|c| c.kind == Kind::Triangulation)
                .collect::<Vec<_>>();
            assert_eq!(perimeters.len(), 1);
            assert_eq!(perimeters[0].points.len(), 4);
            assert!(outer.iter().all(|p| perimeters[0].points.contains(p)));
            let preview =
                rigid_intersection_segments(all, &settings, layout.as_ref(), true).unwrap();
            assert_eq!(preview.len(), 4);
            assert!(preview.iter().all(|(floor, line)| {
                *floor == 2
                    && line.owners.contains(&1)
                    && line.owners.contains(&2)
                    && line
                        .ends
                        .iter()
                        .all(|&[x, y, z]| z == 3000. && perimeters[0].points.contains(&[x, y]))
            }));
            assert!(
                matches!(fronts.as_slice(), [super::super::meshing::FrontColumn::RigidBoundary { points, .. }] if points == &perimeters[0].points)
            );
            super::super::building_mesh::generate_with_front_columns(
                &sources,
                400.,
                layout.unwrap(),
                quad_mesh::Options {
                    backend,
                    ..Default::default()
                },
                None,
                &fronts,
            )
            .unwrap()
        };
        let has_slab_node = |mesh: &super::super::meshing::Mesh, [x, y]: Point| {
            mesh.nodes.iter().enumerate().any(|(i, n)| {
                (mesh.node_z(i) - 3000.).abs() < 1e-6 && (n.xy[0] - x).hypot(n.xy[1] - y) < 1e-6
            })
        };
        for backend in [Backend::Spade, Backend::SpadeRegular, Backend::SpadeFront] {
            let mesh = build(&all, backend);
            for point in outer.into_iter().chain([[70., 80.]]) {
                assert!(has_slab_node(&mesh, point), "{backend:?}: {point:?}");
            }
            for point in inner {
                assert!(!has_slab_node(&mesh, point), "{backend:?}: {point:?}");
            }
        }
        let mut pin = c(4, Kind::LoadPoint, vec![inner[0]]);
        pin.load = Some(LoadData {
            direction: Default::default(),
            moment: false,
            additive: false,
            name: String::new(),
            mesh_constraint: true,
            case_id: 1,
            magnitude: Magnitude {
                value: 1.,
                units: ForceUnits::KiloNewton,
            },
            closed: false,
        });
        all.push(pin);
        let mesh = build(&all, Backend::Spade);
        assert!(
            has_slab_node(&mesh, inner[0]),
            "a separate constraint must keep its node"
        );
    }
    #[test]
    fn building_columns_rigid_joints_balance_and_follow_exact_kinematics() {
        let mut all = vec![];
        let mut layout = Layout::default();
        let mut materials = BTreeMap::new();
        let mut settings = shell::Settings::default();
        settings.rigid_columns = true;
        for floor in 1..=2 {
            layout.levels.push(Level {
                id: floor,
                z: (floor - 1) as f64 * 3000.,
                top: floor as f64 * 3000.,
            });
            let id = floor * 10;
            all.push(c(
                id,
                Kind::Slab,
                vec![[0., 0.], [2000., 0.], [2000., 2000.], [0., 2000.]],
            ));
            layout.owners.insert(id, floor);
            materials.insert(id, fem::element::Material::default());
            for (j, p) in [[500., 500.], [1500., 500.], [1500., 1500.], [500., 1500.]]
                .into_iter()
                .enumerate()
            {
                let id = floor * 100 + j as u64;
                let p = if floor == 2 { [p[0] + 40., p[1]] } else { p };
                all.push(c(id, Kind::Column, vec![p]));
                layout.owners.insert(id, floor);
                settings.columns.insert(
                    id,
                    Section {
                        width_mm: 250.,
                        material: crate::plan_trace::stiffness::column_material(),
                    },
                );
            }
        }
        let mut load = c(
            1000,
            Kind::LoadArea,
            vec![[0., 0.], [2000., 0.], [2000., 2000.], [0., 2000.]],
        );
        load.load = Some(LoadData {
            direction: Default::default(),
            moment: false,
            additive: false,
            name: String::new(),
            case_id: 1,
            mesh_constraint: false,
            closed: true,
            magnitude: Magnitude {
                value: 2.,
                units: ForceUnits::KiloNewton,
            },
        });
        all.push(load);
        layout.owners.insert(1000, 2);
        let mut layout = Some(layout);
        let prepared = meshing_sources(&all, &settings, &mut layout);
        let mut mesh = generate(
            &prepared,
            500.,
            layout.unwrap(),
            quad_mesh::Options {
                backend: Default::default(),
                merge: false,
                optimise: false,
                ..Default::default()
            },
        )
        .unwrap();
        tag_mesh(&mut mesh, &all, &settings);
        let request = serde_json::json!({"mesh":&mesh,"first":{"building":mesh.building.as_ref().map(|d|&d.layout),"contours":&all,"materials":&materials,"cases":[[1,false]],"g":10.,"step":500.,"element_type":"Dkt","support_height":&settings},"second":null,"cases":[LoadCase::new(1)]});
        std::fs::write(
            "target/columns_solver_request.json",
            serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();
        let geometry = fem::prepare_cells(&mesh, &all, &materials, 500., 10.).unwrap();
        let scene = shell::scene(
            &mesh,
            &geometry.iter().map(|c| c.material).collect::<Vec<_>>(),
            &settings,
            500.,
            &all,
        )
        .unwrap();
        let result = fem::solve_with_support_height(
            &mesh,
            &all,
            &materials,
            &[LoadCase::new(1)],
            10.,
            500.,
            fem::ElementType::Mindlin,
            &settings,
        )
        .unwrap();
        let case = &result.cases[0];
        assert!((case.applied_kn - 8.).abs() < 1e-6);
        assert!(case.balance_kn.abs() < 1e-6);
        assert!(case.relative_residual < 1e-6);
        let solved = case.shell.as_ref().unwrap();
        for group in rigid(&all, &settings, &mesh, &scene) {
            let m = group.master;
            let u = solved.translations_mm[m];
            let t = solved.rotations_rad[m];
            for n in group.nodes {
                let d = std::array::from_fn::<_, 3, _>(|a| scene.xyz[n][a] - scene.xyz[m][a]);
                let cross = [
                    t[1] * d[2] - t[2] * d[1],
                    t[2] * d[0] - t[0] * d[2],
                    t[0] * d[1] - t[1] * d[0],
                ];
                for a in 0..3 {
                    assert!((solved.translations_mm[n][a] - u[a] - cross[a]).abs() < 1e-7);
                }
            }
        }
    }
}
