//! Correct terminal wall axes before applying the generator to the physical model.
use super::{model::Curve, Kind, Point, Spec};
use crate::plan_trace::building_mesh::WELD_TOLERANCE_MM as EPS;
use rstar::{primitives::Line, PointDistance, RTree, RTreeObject, AABB};

#[derive(Clone, Copy, PartialEq, Eq)]
struct WallEnd {
    wall: usize,
    side: usize,
}

struct WallSegment {
    line: Line<Point>,
    wall: usize,
    is_end: [bool; 2],
    heights: [f64; 2],
}

impl RTreeObject for WallSegment {
    type Envelope = AABB<[f64; 3]>;

    fn envelope(&self) -> Self::Envelope {
        let [a, b] = [self.line.from, self.line.to];
        AABB::from_corners(
            [a[0].min(b[0]), a[1].min(b[1]), self.heights[0]],
            [a[0].max(b[0]), a[1].max(b[1]), self.heights[1]],
        )
    }
}

fn difference(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn length(v: Point) -> f64 {
    v[0].hypot(v[1])
}

#[derive(Clone, Copy)]
struct Hit {
    point: Point,
    distance: f64,
    mate: Option<WallEnd>,
    aligned_end: Option<WallEnd>,
}

fn closer(a: Hit, b: Hit) -> bool {
    a.distance
        .total_cmp(&b.distance)
        .then(a.mate.is_some().cmp(&b.mate.is_some()))
        .then(a.point[0].total_cmp(&b.point[0]))
        .then(a.point[1].total_cmp(&b.point[1]))
        .is_lt()
}

fn find_hit(
    end: Point,
    direction: Point,
    segment_length: f64,
    target: &WallSegment,
    extend: bool,
    tolerance: f64,
) -> Option<Hit> {
    let [a, b] = [target.line.from, target.line.to];
    let target_direction = difference(b, a);
    let target_length = length(target_direction);
    let from_end = difference(a, end);
    let denominator = cross(direction, target_direction);
    if denominator.abs() <= 1e-10 * target_length {
        if !extend
            || [a, b]
                .into_iter()
                .any(|p| cross(direction, difference(p, end)).abs() > EPS)
        {
            return None;
        }
        let side = usize::from(dot(from_end, direction) >= dot(difference(b, end), direction));
        let point = [a, b][side];
        let distance = dot(difference(point, end), direction);
        return (distance > EPS && distance <= tolerance).then_some(Hit {
            point,
            distance,
            mate: None,
            aligned_end: target.is_end[side].then_some(WallEnd {
                wall: target.wall,
                side,
            }),
        });
    }

    let along = cross(from_end, target_direction) / denominator;
    let distance = if extend { along } else { -along };
    if distance <= EPS || distance > tolerance || (!extend && distance >= segment_length - EPS) {
        return None;
    }
    let target_fraction = cross(from_end, direction) / denominator;
    let tolerance_fraction = EPS / target_length;
    let point = [end[0] + direction[0] * along, end[1] + direction[1] * along];
    if (-tolerance_fraction..=1. + tolerance_fraction).contains(&target_fraction) {
        return Some(Hit {
            point,
            distance,
            mate: None,
            aligned_end: None,
        });
    }
    let side = usize::from(target_fraction > 1.);
    let target_extra = (target_fraction - side as f64).abs() * target_length;
    (extend && target.is_end[side] && target_extra <= tolerance).then_some(Hit {
        point,
        distance,
        mate: Some(WallEnd {
            wall: target.wall,
            side,
        }),
        aligned_end: None,
    })
}

#[derive(Clone, Copy, Default)]
struct Hits {
    on_wall: Option<Hit>,
    corner: Option<Hit>,
}

impl Hits {
    fn best(self) -> Option<Hit> {
        match (self.on_wall, self.corner) {
            (Some(a), Some(b)) if closer(b, a) => Some(b),
            (a, b) => a.or(b),
        }
    }
}

fn wall_segments(wall: &Spec, index: usize) -> impl Iterator<Item = WallSegment> + '_ {
    let count = if wall.curves.is_empty() {
        wall.points.len().saturating_sub(1)
    } else {
        wall.curves.len()
    };
    let segment = move |a, b, is_end| WallSegment {
        line: Line::new(a, b),
        wall: index,
        is_end,
        heights: [wall.z, wall.top],
    };
    (0..count)
        .filter_map(move |i| {
            let [a, b] = if wall.curves.is_empty() {
                [wall.points[i], wall.points[i + 1]]
            } else if let Curve::Line(a, b) = wall.curves[i] {
                [a, b]
            } else {
                return None;
            };
            (length(difference(a, b)) > EPS).then(|| {
                segment(
                    a,
                    b,
                    [!wall.closed && i == 0, !wall.closed && i + 1 == count],
                )
            })
        })
        .chain(
            wall.closed
                .then(|| {
                    wall.points
                        .last()
                        .zip(wall.points.first())
                        .and_then(|(&a, &b)| {
                            // Point-only polygons close with a straight segment. Analytic
                            // closed paths carry their closing segment in the curve list.
                            (wall.curves.is_empty() && length(difference(a, b)) > EPS)
                                .then(|| segment(a, b, [false; 2]))
                        })
                })
                .flatten(),
        )
}

pub(super) fn edit_ends(walls: &mut [Spec], extend: bool, tolerance: f64) -> usize {
    if tolerance <= EPS {
        return 0;
    }
    let index = RTree::bulk_load(
        walls
            .iter()
            .enumerate()
            .filter(|(_, s)| s.kind == Kind::Support)
            .flat_map(|(i, wall)| wall_segments(wall, i))
            .collect(),
    );
    let mut candidates = vec![[Hits::default(); 2]; walls.len()];
    for (i, wall) in walls
        .iter()
        .enumerate()
        .filter(|(_, s)| s.kind == Kind::Support && !s.closed)
    {
        for source in wall_segments(wall, i).filter(|s| s.is_end.contains(&true)) {
            for side in (0..2).filter(|&side| source.is_end[side]) {
                let points = [source.line.from, source.line.to];
                let end = points[side];
                let direction = difference(end, points[1 - side]);
                let segment_length = length(direction);
                let direction = direction.map(|n| n / segment_length);
                let radius = if extend { 2. * tolerance } else { tolerance };
                let bounds = AABB::from_corners(
                    [end[0] - radius, end[1] - radius, wall.z],
                    [end[0] + radius, end[1] + radius, wall.top],
                );
                let mut hits = Hits::default();
                for target in index
                    .locate_in_envelope_intersecting(&bounds)
                    .filter(|target| {
                        target.wall != i
                            && (wall.floor_z - walls[target.wall].floor_z).abs() <= EPS
                            && wall.top.min(target.heights[1]) - wall.z.max(target.heights[0]) > EPS
                    })
                {
                    if target.line.distance_2(&end) <= EPS * EPS {
                        // An end that already meets another wall is a connection.
                        hits = Hits::default();
                        break;
                    }
                    if let Some(hit) =
                        find_hit(end, direction, segment_length, target, extend, tolerance)
                    {
                        let best = if hit.mate.is_some() {
                            &mut hits.corner
                        } else {
                            &mut hits.on_wall
                        };
                        if best.is_none_or(|previous| closer(hit, previous)) {
                            *best = Some(hit);
                        }
                    }
                }
                candidates[i][side] = hits;
            }
        }
    }

    let hits = candidates
        .iter()
        .map(|ends| {
            ends.map(|hits| {
                let hit = hits.best()?;
                if let Some(mate) = hit.mate {
                    let neighbor = candidates[mate.wall][mate.side].best();
                    if !neighbor
                        .is_some_and(|other| length(difference(hit.point, other.point)) <= EPS)
                    {
                        return hits.on_wall;
                    }
                }
                Some(hit)
            })
        })
        .collect::<Vec<_>>();

    let mut changed = 0;
    for (i, wall) in walls
        .iter_mut()
        .enumerate()
        .filter(|(_, s)| s.points.len() >= 2)
    {
        let next: [Option<Point>; 2] = std::array::from_fn(|side| {
            let hit = hits[i][side]?;
            if let Some(other) = hit.aligned_end {
                if let Some(peer) = hits[other.wall][other.side] {
                    if peer.aligned_end == Some(WallEnd { wall: i, side }) {
                        // Opposing collinear ends meet once in the middle of
                        // the gap instead of growing over one another.
                        return Some(std::array::from_fn(|axis| {
                            0.5 * (hit.point[axis] + peer.point[axis])
                        }));
                    }
                }
            }
            Some(hit.point)
        });
        let last = wall.points.len() - 1;
        if last == 1 {
            let [a, b] = [wall.points[0], wall.points[1]];
            let original = difference(b, a);
            let result = difference(next[1].unwrap_or(b), next[0].unwrap_or(a));
            if dot(original, result) <= EPS * length(original) {
                continue;
            }
        }
        let last_curve = wall.curves.len().saturating_sub(1);
        for (side, point) in next
            .into_iter()
            .enumerate()
            .filter_map(|(side, p)| p.map(|p| (side, p)))
        {
            wall.points[side * last] = point;
            if let Some(Curve::Line(a, b)) = wall.curves.get_mut(side * last_curve) {
                if side == 0 {
                    *a = point;
                } else {
                    *b = point;
                }
            }
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn wall_end_nodes_extend_corners_and_trim_overhangs_before_applying() {
        let mut app = App::new_project();
        let original = [
            [[0., 500.], [980., 500.]],
            [[1000., 100.], [1000., 940.]],
            [[1250., 700.], [975., 700.]],
            [[2000., 0.], [2475., 0.]],
            [[2500., 25.], [2500., 400.]],
            [[1000., 1600.], [1500., 1600.]],
            [[1540., 1600.], [2100., 1600.]],
        ];
        app.append_dxf(import::Drawing {
            paths: original
                .iter()
                .map(|points| import::Path2 {
                    layer: "Стены".into(),
                    points: points.to_vec(),
                    curves: vec![],
                    closed: false,
                    color: crate::plan_trace::source_dxf::Color::Aci(7),
                })
                .collect(),
            ..Default::default()
        });
        let mut cad = Node::new(1, NodeKind::DxfImport, [0.; 2]);
        cad.underlay = Some(app.underlays[0].id);
        let mut walls = Node::new(2, NodeKind::DxfWalls, [0.; 2]);
        walls.target_floors.insert(1);
        let graph = &mut app.generator.data;
        graph.nodes = vec![cad, walls, Node::new(3, NodeKind::Output, [0.; 2])];
        graph.edges.clear();
        graph.connect(1, 2, 0).unwrap();
        graph.connect(2, 3, 0).unwrap();
        assert_eq!(app.apply_generator().unwrap(), original.len());
        let owned = app.generator.data.owned.clone();

        let graph = &mut app.generator.data;
        graph.edges.retain(|e| e.to != 3);
        let mut trim = Node::new(5, NodeKind::TrimWalls, [0.; 2]);
        trim.value.wall_end_tolerance_mm = 30.;
        graph.nodes.extend([
            Node::new(4, NodeKind::ExtendWalls, [0.; 2]),
            trim,
            Node::new(6, NodeKind::InfoPanel, [0.; 2]),
            Node::new(7, NodeKind::Slabs, [0.; 2]),
        ]);
        for (from, to) in [(2, 4), (4, 5), (5, 3), (5, 6)] {
            graph.connect(from, to, 0).unwrap();
        }
        assert!(graph.connect(7, 4, 0).is_err());
        assert!(graph
            .inspect_input(6, &app.underlays, &app.building)
            .unwrap()
            .summary
            .contains("Объектов: 7"));
        assert_eq!(app.apply_generator().unwrap(), original.len());
        assert_eq!(app.generator.data.owned, owned);
        let axes = app
            .contours
            .iter()
            .map(|c| c.points.as_slice())
            .collect::<Vec<_>>();
        for axis in [
            [[0., 500.], [1000., 500.]],
            [[1000., 100.], [1000., 940.]],
            [[1250., 700.], [1000., 700.]],
            [[2000., 0.], [2500., 0.]],
            [[2500., 0.], [2500., 400.]],
            [[1000., 1600.], [1520., 1600.]],
            [[1520., 1600.], [2100., 1600.]],
        ] {
            assert!(
                axes.contains(&axis.as_slice()),
                "{axis:?} missing from {axes:?}"
            );
        }
        let graph: Data =
            serde_json::from_value(serde_json::to_value(&app.generator.data).unwrap()).unwrap();
        graph.validate().unwrap();
    }
}
