//! Snap generated column rigid-zone outlines to the physical mesh constraints.
use super::{contains, envelope, outlines_intersect, Footprint, Joint};
use crate::plan_trace::{
    building_mesh::{Layout, WELD_TOLERANCE_MM as EPS},
    geometry::Point,
    model::{self, Contour, Curve, Kind},
};
use mini_fem::geo::{
    line_intersection::{line_intersection, LineIntersection},
    orient::{Direction, Orient},
    validation::Validation,
    Intersects, Line, Polygon,
};
use rstar::{primitives::Line as IndexedLine, RTree, AABB};
use std::collections::BTreeMap;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(in crate::plan_trace) struct Outline {
    column: u64,
    floor: u64,
    z: f64,
    original: Vec<Point>,
    adjusted: Vec<Point>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(in crate::plan_trace) struct Alignment {
    pub(super) outlines: Vec<Outline>,
    pub(in crate::plan_trace) conflicts: Vec<(u64, [f64; 3])>,
}

impl Alignment {
    pub(in crate::plan_trace) fn is_empty(&self) -> bool {
        self.outlines.is_empty() && self.conflicts.is_empty()
    }
}

pub(super) fn apply(joint: &mut Joint, outlines: &[Outline]) {
    for footprint in &mut joint.footprints {
        if let Some(change) = outlines.iter().find(|a| {
            a.column == footprint.column
                && a.floor == joint.floor
                && (a.z - joint.z).abs() < EPS
                && a.original == footprint.outline
        }) {
            footprint.outline.clone_from(&change.adjusted);
            footprint.bounds = envelope(&footprint.outline);
        }
    }
    joint.bounds = envelope(
        &joint
            .footprints
            .iter()
            .flat_map(|f| f.outline.iter().copied())
            .collect::<Vec<_>>(),
    );
}

fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn near_box([a, b]: [Point; 2], tolerance: f64) -> AABB<Point> {
    AABB::from_corners(
        std::array::from_fn(|i| a[i].min(b[i]) - tolerance),
        std::array::from_fn(|i| a[i].max(b[i]) + tolerance),
    )
}

fn line([a, b]: [Point; 2]) -> Line<f64> {
    Line::new((a[0], a[1]), (b[0], b[1]))
}

fn crossing(a: [Point; 2], b: [Point; 2]) -> Option<Point> {
    match line_intersection(line(a), line(b)) {
        Some(LineIntersection::SinglePoint { intersection, .. }) => {
            Some([intersection.x, intersection.y])
        }
        _ => None,
    }
}

fn projection(p: Point, [a, b]: [Point; 2]) -> Point {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]);
    let t = t.clamp(0., 1.);
    [a[0] + t * d[0], a[1] + t * d[1]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn delta(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn same_section(a: &Footprint, b: &Footprint, tolerance: f64) -> bool {
    let n = a.outline.len();
    n >= 3
        && n == b.outline.len()
        && distance(a.master, b.master) <= EPS
        && (0..n).any(|offset| {
            (0..n).all(|i| {
                let [p, q] = [a.outline[i], a.outline[(i + 1) % n]];
                let [u, v] = [b.outline[(i + offset) % n], b.outline[(i + offset + 1) % n]];
                distance(p, u) <= tolerance && (distance(p, q) - distance(u, v)).abs() <= EPS
            })
        })
}

fn within_tolerance(a: &[Point], b: &[Point], tolerance: f64) -> bool {
    a.iter().all(|&p| {
        b.iter()
            .copied()
            .zip(b.iter().copied().cycle().skip(1))
            .any(|(u, v)| distance(p, projection(p, [u, v])) <= tolerance)
    })
}

fn overlaps_distinct_outline(index: usize, footprints: &[Footprint], tolerance: f64) -> bool {
    let current = &footprints[index];
    footprints.iter().enumerate().any(|(i, other)| {
        i != index
            && !same_section(current, other, tolerance)
            && outlines_intersect(&current.outline, &other.outline)
    })
}

struct Plane {
    edges: RTree<IndexedLine<Point>>,
    pins: RTree<Point>,
    openings: RTree<IndexedLine<Point>>,
}

impl Plane {
    fn new(
        all: &[Contour],
        layout: &Layout,
        floor: u64,
        z: f64,
        mesh_step: Option<f64>,
    ) -> Result<Self, String> {
        let mut edges = Vec::new();
        let mut pins = Vec::new();
        let mut openings = Vec::new();
        for c in model::mesh_sources(all) {
            let present = match c.kind {
                Kind::Support | Kind::Column | Kind::Beam => {
                    let [lo, hi] = layout.extent(c);
                    !c.is_free_beam() && lo - EPS <= z && z <= hi + EPS
                }
                _ => layout.matches_source_plane(c, all, floor, z, EPS),
            };
            if !present
                || matches!(c.kind, Kind::WallOpening | Kind::RigidLink)
                || c.kind == Kind::Hole && !c.active_hole()
            {
                continue;
            }
            let points = match mesh_step {
                Some(step) if c.kind == Kind::Hole => c.mesh_boundary(step)?,
                Some(step) => c.mesh_boundary(c.mesh_step(step))?,
                None => c.points.clone(),
            };
            if c.kind == Kind::Hole && c.curves.iter().all(|c| matches!(c, Curve::Line(..))) {
                let opening = Polygon::new(super::ring(&points), vec![]).orient(Direction::Default);
                openings.extend(opening.exterior().lines().filter_map(|l| {
                    let [a, b] = [l.start, l.end].map(|p| [p.x, p.y]);
                    (distance(a, b) > EPS).then(|| IndexedLine::new(a, b))
                }));
            }
            if matches!(
                c.kind,
                Kind::LoadPoint | Kind::PointRestraint | Kind::Column
            ) {
                pins.extend(points);
                continue;
            }
            let last = points.last().zip(points.first()).filter(|_| c.closed());
            edges.extend(
                points
                    .windows(2)
                    .map(|w| (&w[0], &w[1]))
                    .chain(last)
                    .filter(|(a, b)| distance(**a, **b) > EPS)
                    .map(|(&a, &b)| IndexedLine::new(a, b)),
            );
        }
        Ok(Self {
            edges: RTree::bulk_load(edges),
            pins: RTree::bulk_load(pins),
            openings: RTree::bulk_load(openings),
        })
    }

    fn target(
        &self,
        p: Point,
        incident: Option<[Point; 2]>,
        tolerance: f64,
        conflicts: &mut Vec<Point>,
    ) -> Option<Point> {
        let bounds = near_box([p; 2], tolerance);
        let nearby = self
            .edges
            .locate_in_envelope_intersecting(&bounds)
            .map(|e| [e.from, e.to])
            .filter(|&e| distance(p, projection(p, e)) <= tolerance)
            .collect::<Vec<_>>();
        if nearby.is_empty() {
            return None;
        }
        let mut anchors = self
            .pins
            .locate_in_envelope_intersecting(&bounds)
            .copied()
            .chain(nearby.iter().flatten().copied())
            .collect::<Vec<_>>();
        for (i, &a) in nearby.iter().enumerate() {
            anchors.extend(nearby[i + 1..].iter().filter_map(|&b| crossing(a, b)));
        }
        anchors.retain(|&q| distance(p, q) <= tolerance);
        if anchors.iter().any(|&q| distance(p, q) <= EPS) {
            return None;
        }
        let mut unique = |points: Vec<Point>| {
            let &first = points.first()?;
            if points.iter().any(|&q| distance(q, first) > EPS) {
                conflicts.push(p);
                return None;
            }
            (distance(first, p) > EPS).then_some(first)
        };
        if let Some(edge) = incident {
            // A crossing generated by the rigid perimeter may share a station on
            // this edge, while independent stations keep their own coordinates.
            anchors.retain(|&q| distance(q, projection(q, edge)) <= EPS);
            return unique(anchors);
        }
        anchors.retain(|&q| nearby.iter().any(|&e| distance(q, projection(q, e)) <= EPS));
        if !anchors.is_empty() {
            let anchor = unique(anchors)?;
            return nearby
                .iter()
                .filter(|&&e| distance(p, projection(p, e)) <= EPS)
                .all(|&e| distance(anchor, projection(anchor, e)) <= EPS)
                .then_some(anchor);
        }
        unique(nearby.iter().map(|&edge| projection(p, edge)).collect())
    }

    fn adjusted(
        &self,
        footprint: &Footprint,
        tolerance: f64,
        conflicts: &mut Vec<Point>,
    ) -> Vec<Point> {
        let mut result = Vec::new();
        let points = &footprint.outline;
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
            let edge = [a, b];
            let mut cuts = self
                .edges
                .locate_in_envelope_intersecting(&near_box(edge, EPS))
                .filter_map(|e| {
                    let physical = [e.from, e.to];
                    let p = crossing(edge, physical)?;
                    if distance(a, p) <= tolerance || distance(b, p) <= tolerance {
                        return None;
                    }
                    self.target(p, Some(physical), tolerance, conflicts)
                        .map(|q| (distance(a, p), q))
                })
                .collect::<Vec<_>>();
            cuts.sort_by(|(a, _), (b, _)| a.total_cmp(b));
            result.push(self.target(a, None, tolerance, conflicts).unwrap_or(a));
            result.extend(cuts.into_iter().map(|(_, p)| p));
        }
        result.dedup_by(|a, b| distance(*a, *b) <= EPS);
        if result
            .first()
            .zip(result.last())
            .is_some_and(|(&a, &b)| distance(a, b) <= EPS)
        {
            result.pop();
        }
        if result == footprint.outline {
            if let Some(outline) = self.join_short_opening(footprint, tolerance) {
                return outline;
            }
        }
        result
    }

    // An opening can face the middle of a side, beyond the search radius
    // of either corner. Extend this rectangular footprint to the opening.
    fn join_short_opening(&self, footprint: &Footprint, tolerance: f64) -> Option<Vec<Point>> {
        let p: &[Point; 4] = footprint.outline.as_slice().try_into().ok()?;
        let mut candidate = None;
        for i in 0..4 {
            let next = (i + 1) % 4;
            let edge = [p[i], p[next]];
            let d = delta(edge[1], edge[0]);
            let length = distance(edge[0], edge[1]);
            if length <= 2. * tolerance {
                continue;
            }
            let axis = d.map(|v| v / length);
            if dot(delta(p[(i + 3) % 4], edge[0]), axis).abs() > EPS
                || dot(delta(p[(i + 2) % 4], edge[1]), axis).abs() > EPS
            {
                continue;
            }
            for h in self
                .openings
                .locate_in_envelope_intersecting(&near_box(edge, tolerance))
            {
                let direction = delta(h.to, h.from);
                let length_hole = distance(h.from, h.to);
                let inward = [-direction[1] / length_hole, direction[0] / length_hole];
                let side = |q| dot(delta(q, h.from), inward);
                let offsets = edge.map(side);
                if side(footprint.master) >= -EPS
                    || offsets.iter().any(|&s| s >= -EPS || s < -tolerance)
                    || (offsets[1] - offsets[0]).abs() > EPS
                    || [h.from, h.to].into_iter().any(|q| {
                        let t = dot(delta(q, edge[0]), axis);
                        t <= tolerance || t >= length - tolerance
                    })
                {
                    continue;
                }
                let shifted: [Point; 2] = std::array::from_fn(|j| {
                    std::array::from_fn(|k| edge[j][k] - offsets[j] * inward[k])
                });
                let band = Polygon::new(
                    super::ring(&[edge[0], edge[1], shifted[1], shifted[0]]),
                    vec![],
                );
                let bounds = near_box(edge, tolerance);
                if self
                    .pins
                    .locate_in_envelope_intersecting(&bounds)
                    .any(|&[x, y]| band.intersects(&mini_fem::geo::Point::new(x, y)))
                    || self
                        .edges
                        .locate_in_envelope_intersecting(&bounds)
                        .any(|e| {
                            // Allow opening edges on the far side of the new perimeter.
                            [e.from, e.to].into_iter().any(|q| side(q) < -EPS)
                                && band.intersects(&line([e.from, e.to]))
                        })
                {
                    continue;
                }
                let mut outline = p.to_vec();
                outline[i] = shifted[0];
                outline[next] = shifted[1];
                if candidate
                    .as_ref()
                    .is_some_and(|current| current != &outline)
                {
                    return None;
                }
                candidate = Some(outline);
            }
        }
        candidate
    }
}

pub(super) fn adjust(
    all: &[Contour],
    layout: &Layout,
    joints: &mut [Joint],
    mesh_step: Option<f64>,
    tolerance: f64,
) -> Result<Alignment, String> {
    let columns = all
        .iter()
        .filter(|c| c.kind == Kind::Column)
        .map(|c| c.id)
        .collect::<std::collections::BTreeSet<_>>();
    let mut plates = BTreeMap::new();
    let mut result = Alignment::default();
    for i in 0..joints.len() {
        crate::plan_trace::fem::progress::check_cancel()?;
        let Joint { floor, z, .. } = joints[i];
        let plane = match plates.entry((floor, z.to_bits())) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Plane::new(all, layout, floor, z, mesh_step)?)
            }
        };
        let originals = joints[i].footprints.clone();
        for (j, original) in originals.iter().enumerate() {
            if !columns.contains(&original.column) || original.outline.len() < 3 {
                continue;
            }
            let mut conflicts = Vec::new();
            let shared_outline = originals[..j]
                .iter()
                .position(|older| {
                    columns.contains(&older.column) && same_section(original, older, tolerance)
                })
                .map(|k| &joints[i].footprints[k].outline)
                .filter(|outline| {
                    within_tolerance(outline, &original.outline, tolerance)
                        && within_tolerance(&original.outline, outline, tolerance)
                })
                .cloned();
            let mut adjusted = shared_outline
                .unwrap_or_else(|| plane.adjusted(original, tolerance, &mut conflicts));
            // Different sections may share part of a side. Moving one
            // perimeter independently would open a thin strip there.
            if adjusted != original.outline && overlaps_distinct_outline(j, &originals, tolerance) {
                conflicts.extend(
                    adjusted
                        .into_iter()
                        .filter(|p| !original.outline.contains(p)),
                );
                adjusted = original.outline.clone();
            }
            let available = 1000_usize.saturating_sub(result.conflicts.len());
            result.conflicts.extend(
                conflicts
                    .into_iter()
                    .take(available)
                    .map(|[x, y]| (original.column, [x, y, z])),
            );
            if adjusted == original.outline
                || adjusted.len() < 3
                || !Polygon::new(super::ring(&adjusted), vec![]).is_valid()
            {
                continue;
            }
            let mut candidate = joints[i].clone();
            candidate.footprints[j].outline = adjusted.clone();
            if !contains(&candidate, candidate.master)
                || joints.iter().enumerate().any(|(k, q)| {
                    k != i
                        && (q.z - z).abs() < EPS
                        && q.footprints
                            .iter()
                            .any(|f| outlines_intersect(&adjusted, &f.outline))
                })
            {
                continue;
            }
            result.outlines.push(Outline {
                column: original.column,
                floor,
                z,
                original: original.outline.clone(),
                adjusted,
            });
            joints[i].footprints[j]
                .outline
                .clone_from(&result.outlines.last().unwrap().adjusted);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn almost_equal_column_rotation_shares_one_outline_but_other_sections_stay_distinct() {
        let master = [111210., 52220.];
        let footprint = |column, width: f64, angle: f64| {
            let (sin, cos) = angle.sin_cos();
            let w = width / 2.;
            let outline = [[-w, -250.], [w, -250.], [w, 250.], [-w, 250.]]
                .map(|[x, y]| [master[0] + x * cos - y * sin, master[1] + x * sin + y * cos])
                .to_vec();
            Footprint {
                column,
                master,
                bounds: envelope(&outline),
                outline,
            }
        };
        let straight = footprint(1, 500., 0.);
        let rotated = footprint(2, 500., 0.0009277936541058912);
        assert!(same_section(&straight, &rotated, 5.));
        assert!(!same_section(&straight, &footprint(3, 501., 0.), 5.));
        assert!(within_tolerance(&straight.outline, &rotated.outline, 5.));
        assert!(within_tolerance(&rotated.outline, &straight.outline, 5.));
        assert!(!overlaps_distinct_outline(0, &[straight, rotated], 5.));
        assert!(overlaps_distinct_outline(
            0,
            &[footprint(1, 500., 0.), footprint(3, 501., 0.)],
            5.
        ));
    }

    #[test]
    fn snap_prefers_physical_intersection_and_preserves_two_independent_stations() {
        let axis = [[-30., 0.], [30., 0.]];
        let plane = Plane {
            edges: RTree::bulk_load(vec![
                IndexedLine::new(axis[0], axis[1]),
                IndexedLine::new([0., -30.], [0., 30.]),
            ]),
            pins: RTree::new(),
            openings: RTree::new(),
        };
        let mut conflicts = vec![];
        assert_eq!(
            plane.target([2., 1.], None, 5., &mut conflicts),
            Some([0., 0.])
        );
        assert_eq!(
            plane.target([12., 1.], None, 5., &mut conflicts),
            Some([12., 0.])
        );
        let plane = Plane {
            pins: RTree::bulk_load(vec![[1., 0.], [3., 0.]]),
            ..plane
        };
        assert!(plane
            .target([2., 0.], Some(axis), 5., &mut conflicts)
            .is_none());
        assert_eq!(conflicts, [[2., 0.]]);
        assert!(plane.target([1., 0.], None, 5., &mut conflicts).is_none());
    }

    #[test]
    fn a_short_opening_joins_the_middle_of_the_rigid_side_without_moving_its_master() {
        let points = [[-250., -250.], [250., -250.], [250., 250.], [-250., 250.]];
        let footprint = Footprint {
            column: 1,
            master: [0., 0.],
            bounds: envelope(&points),
            outline: points.to_vec(),
        };
        for (gap, pin, expected) in [
            (0.25, false, true),
            (5.1, false, false),
            (0.25, true, false),
        ] {
            let x = 250. + gap;
            let side = IndexedLine::new([x, 125.], [x, -125.]);
            let plane = Plane {
                edges: RTree::bulk_load(vec![side]),
                pins: RTree::bulk_load(pin.then_some([250. + gap / 2., 0.]).into_iter().collect()),
                openings: RTree::bulk_load(vec![side]),
            };
            let adjusted = plane.adjusted(&footprint, 5., &mut vec![]);
            let mut wanted = points;
            if expected {
                wanted[1][0] = x;
                wanted[2][0] = x;
            }
            assert_eq!(adjusted, wanted);
            assert_eq!(footprint.master, [0., 0.]);
        }
    }
}
