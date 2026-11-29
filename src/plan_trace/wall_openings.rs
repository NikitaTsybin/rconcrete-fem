//! Rectangular wall voids. Geometry is in millimetres and shared by meshing,
//! source drawing, picking, contacts and parent edits.
use super::{
    building_mesh::WELD_TOLERANCE_MM as EPS,
    geometry::Point,
    model::{Contour, Kind},
};
use mini_fem::geo::{BooleanOps, LineString, MultiPolygon, Polygon};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Patch {
    pub ends: [Point; 2],
    pub z: [f64; 2],
}
impl Patch {
    pub fn corners(self) -> [[f64; 3]; 4] {
        let [a, b] = self.ends;
        let [lo, hi] = self.z;
        [
            [a[0], a[1], lo],
            [b[0], b[1], lo],
            [b[0], b[1], hi],
            [a[0], a[1], hi],
        ]
    }
    pub fn contains(self, p: [f64; 3], tol: f64) -> bool {
        let [a, b] = self.ends;
        let d = [b[0] - a[0], b[1] - a[1]];
        let length = d[0].hypot(d[1]);
        if length <= EPS || p[2] < self.z[0] - tol || p[2] > self.z[1] + tol {
            return false;
        }
        let v = [p[0] - a[0], p[1] - a[1]];
        let s = (v[0] * d[0] + v[1] * d[1]) / length;
        (v[0] * d[1] - v[1] * d[0]).abs() / length <= tol && s >= -tol && s <= length + tol
    }
}
#[derive(Clone, Debug)]
pub struct Resolved {
    pub segment_index: usize,
    pub origin_xy: Point,
    pub tangent_xy: Point,
    pub s: [f64; 2],
    pub z: [f64; 2],
    pub rectangle_xyz: [[f64; 3]; 4],
}
fn axis(opening: &Contour, parent: &Contour) -> Result<(usize, Point, Point, [f64; 2]), String> {
    if opening.kind != Kind::WallOpening
        || parent.kind != Kind::Support
        || opening.parent != Some(parent.id)
    {
        return Err("Отверстие должно относиться к существующей стене".into());
    }
    if opening.points.len() != 2
        || !opening.curves.is_empty()
        || opening.points.iter().flatten().any(|v| !v.is_finite())
    {
        return Err(
            "Отверстие стены: укажите две точки ширины на одном прямом участке стены".into(),
        );
    }
    let [p, q] = [opening.points[0], opening.points[1]];
    if (p[0] - q[0]).hypot(p[1] - q[1]) <= EPS {
        return Err("Отверстие стены: ширина должна быть положительной".into());
    }
    for (index, a, b) in parent.straight_edges() {
        let d = [b[0] - a[0], b[1] - a[1]];
        let length = d[0].hypot(d[1]);
        if length <= EPS {
            continue;
        }
        let tangent = d.map(|v| v / length);
        let station = |p: Point| {
            let v = [p[0] - a[0], p[1] - a[1]];
            (
                (v[0] * tangent[0] + v[1] * tangent[1]),
                (v[0] * tangent[1] - v[1] * tangent[0]).abs(),
            )
        };
        let (s, ds) = station(p);
        let (t, dt) = station(q);
        if ds <= EPS
            && dt <= EPS
            && s >= -EPS
            && s <= length + EPS
            && t >= -EPS
            && t <= length + EPS
        {
            return Ok((
                index,
                a,
                tangent,
                [s.min(t).clamp(0., length), s.max(t).clamp(0., length)],
            ));
        }
    }
    Err(
        "Отверстие стены: обе точки должны лежать на одном прямом участке родительской стены"
            .into(),
    )
}
pub fn validate(opening: &Contour, all: &[Contour]) -> Result<(), String> {
    let parent = all
        .iter()
        .find(|c| Some(c.id) == opening.parent && c.kind == Kind::Support)
        .ok_or("Сначала выберите стену для отверстия")?;
    validate_parent(opening, parent)
}
pub(super) fn validate_parent(opening: &Contour, parent: &Contour) -> Result<(), String> {
    opening.placement.validate()?;
    axis(opening, parent).map(|_| ())
}
fn clipped_z(opening: &Contour, parent_z: [f64; 2]) -> Result<[f64; 2], String> {
    opening.placement.validate()?;
    if parent_z.iter().any(|v| !v.is_finite()) || parent_z[1] - parent_z[0] <= EPS {
        return Err("Стена: некорректные отметки".into());
    }
    let lo = parent_z[0] + opening.placement.wall_opening_bottom_mm;
    let hi = lo + opening.placement.wall_opening_height_mm;
    let z = [lo.max(parent_z[0]), hi.min(parent_z[1])];
    if z[1] - z[0] <= EPS {
        return Err(format!(
            "Отверстие {} полностью вне высоты родительской стены",
            opening.id
        ));
    }
    Ok(z)
}
pub fn opening_face(opening: &Contour, parent_z: [f64; 2]) -> Result<[[f64; 3]; 4], String> {
    let [a, b]: [Point; 2] = opening
        .points
        .as_slice()
        .try_into()
        .map_err(|_| "Отверстие стены: нужны две точки")?;
    Ok(Patch {
        ends: [a, b],
        z: clipped_z(opening, parent_z)?,
    }
    .corners())
}
pub fn resolve(
    opening: &Contour,
    parent: &Contour,
    parent_z: [f64; 2],
) -> Result<Resolved, String> {
    let (segment_index, origin_xy, tangent_xy, s) = axis(opening, parent)?;
    let z = clipped_z(opening, parent_z)?;
    let ends = s.map(|s| {
        [
            origin_xy[0] + s * tangent_xy[0],
            origin_xy[1] + s * tangent_xy[1],
        ]
    });
    Ok(Resolved {
        segment_index,
        origin_xy,
        tangent_xy,
        s,
        z,
        rectangle_xyz: Patch { ends, z }.corners(),
    })
}
/// Stations in millimetres remain fixed when a wall edge is stretched. The
/// hole is never silently narrowed or moved onto another side of a corner.
pub fn remap_axis(opening: &Contour, old: &Contour, new: &Contour) -> Result<[Point; 2], String> {
    let (index, _, _, s) = axis(opening, old)?;
    let (_, a, b) = new
        .straight_edges()
        .into_iter()
        .find(|(i, _, _)| *i == index)
        .ok_or("Изменение стены удаляет прямой участок отверстия")?;
    let d = [b[0] - a[0], b[1] - a[1]];
    let length = d[0].hypot(d[1]);
    if length <= EPS || s[1] > length + EPS {
        return Err("Изменение стены оставляет отверстие за концом её участка".into());
    }
    Ok(s.map(|s| [a[0] + d[0] * s / length, a[1] + d[1] * s / length]))
}
pub fn patches(
    wall: &Contour,
    all: &[Contour],
    z: [f64; 2],
    step_mm: f64,
) -> Result<Vec<Patch>, String> {
    if wall.kind != Kind::Support {
        return Err("Для отверстия нужна стена".into());
    }
    if z.iter().any(|v| !v.is_finite()) || z[1] - z[0] <= EPS {
        return Err(format!("Стена {}: некорректная высота", wall.id));
    }
    let path = wall.mesh_boundary(wall.mesh_step(step_mm))?;
    patches_from_path(wall, all, z, &path)
}
pub(super) fn patches_from_path(
    wall: &Contour,
    all: &[Contour],
    z: [f64; 2],
    path: &[Point],
) -> Result<Vec<Patch>, String> {
    let holes = all
        .iter()
        .filter(|h| h.kind == Kind::WallOpening && h.parent == Some(wall.id))
        .map(|h| resolve(h, wall, z))
        .collect::<Result<Vec<_>, _>>()?;
    let mut path = path.to_vec();
    if wall.closed() && !path.is_empty() && path.first() != path.last() {
        path.push(path[0]);
    }
    let mut out = Vec::<Patch>::new();
    for edge in path.windows(2) {
        let [a, b] = [edge[0], edge[1]];
        let d = [b[0] - a[0], b[1] - a[1]];
        let length = d[0].hypot(d[1]);
        if length <= EPS {
            continue;
        }
        let tangent = d.map(|v| v / length);
        let station = |p: Point| {
            let v = [p[0] - a[0], p[1] - a[1]];
            (
                v[0] * tangent[0] + v[1] * tangent[1],
                (v[0] * tangent[1] - v[1] * tangent[0]).abs(),
            )
        };
        let mut cuts = vec![0., length];
        let mut removed = vec![];
        for hole in &holes {
            let corners = hole.rectangle_xyz;
            let (x, dx) = station([corners[0][0], corners[0][1]]);
            let (y, dy) = station([corners[1][0], corners[1][1]]);
            let interval = [x.min(y).max(0.), x.max(y).min(length)];
            if dx <= EPS && dy <= EPS && interval[1] - interval[0] > EPS {
                cuts.extend(interval);
                removed.push((interval, hole.z));
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() <= EPS);
        let mut previous = BTreeMap::<(u64, u64), usize>::new();
        for x in cuts.windows(2) {
            if x[1] - x[0] <= EPS {
                continue;
            }
            let middle = (x[0] + x[1]) * 0.5;
            let mut ranges = removed
                .iter()
                .filter(|(s, _)| middle > s[0] && middle < s[1])
                .map(|(_, z)| *z)
                .collect::<Vec<_>>();
            ranges.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            let mut remaining = vec![];
            let mut lo = z[0];
            for r in ranges {
                if r[0] > lo + EPS {
                    remaining.push([lo, r[0]]);
                }
                lo = lo.max(r[1]);
            }
            if lo < z[1] - EPS {
                remaining.push([lo, z[1]]);
            }
            let ends = [x[0], x[1]].map(|s| [a[0] + s * tangent[0], a[1] + s * tangent[1]]);
            let mut next = BTreeMap::new();
            for z in remaining {
                let key = (z[0].to_bits(), z[1].to_bits());
                let i = if let Some(&i) = previous.get(&key) {
                    out[i].ends[1] = ends[1];
                    i
                } else {
                    out.push(Patch { ends, z });
                    out.len() - 1
                };
                next.insert(key, i);
            }
            previous = next;
            if out.len() > super::limits::MAX_ELEMENTS {
                return Err("Слишком много частей стены после вырезания отверстий".into());
            }
        }
    }
    Ok(out)
}
/// Outer and inner physical perimeters, without artificial patch seams.
pub fn boundary_edges(patches: &[Patch]) -> Vec<[[f64; 3]; 2]> {
    struct Group {
        origin: Point,
        axis: Point,
        domain: MultiPolygon<f64>,
    }
    let mut groups = Vec::<Group>::new();
    for &patch in patches {
        let [a, b] = patch.ends;
        let d = [b[0] - a[0], b[1] - a[1]];
        let length = d[0].hypot(d[1]);
        if length <= EPS {
            continue;
        }
        let index = groups.iter().position(|g| {
            [a, b].iter().all(|p| {
                ((p[0] - g.origin[0]) * g.axis[1] - (p[1] - g.origin[1]) * g.axis[0]).abs() <= EPS
            })
        });
        let i = index.unwrap_or_else(|| {
            groups.push(Group {
                origin: a,
                axis: d.map(|v| v / length),
                domain: MultiPolygon(vec![]),
            });
            groups.len() - 1
        });
        let g = &mut groups[i];
        let x = [a, b].map(|p| (p[0] - g.origin[0]) * g.axis[0] + (p[1] - g.origin[1]) * g.axis[1]);
        let [lo, hi] = patch.z;
        let ring = LineString::from(vec![
            (x[0], lo),
            (x[1], lo),
            (x[1], hi),
            (x[0], hi),
            (x[0], lo),
        ]);
        g.domain = g
            .domain
            .union(&MultiPolygon(vec![Polygon::new(ring, vec![])]));
    }
    let mut edges = vec![];
    for g in groups {
        for polygon in g.domain.0 {
            for ring in std::iter::once(polygon.exterior()).chain(polygon.interiors()) {
                for pair in ring.0.windows(2) {
                    edges.push([pair[0], pair[1]].map(|p| {
                        [
                            g.origin[0] + g.axis[0] * p.x,
                            g.origin[1] + g.axis[1] * p.x,
                            p.y,
                        ]
                    }));
                }
            }
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_trace::{
        building_mesh::{self, Layout, Level},
        fem,
        loads::{LoadCase, LoadType},
        quad_mesh,
    };
    use mini_fem::geo::Area;
    use std::collections::BTreeSet;
    fn c(id: u64, kind: Kind, points: Vec<Point>) -> Contour {
        serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"points":points,"curves":[],"support_open":true})).unwrap()
    }
    fn opening(id: u64, parent: u64, ends: [Point; 2], bottom: f64, height: f64) -> Contour {
        let mut c = c(id, Kind::WallOpening, ends.to_vec());
        c.parent = Some(parent);
        c.placement.wall_opening_bottom_mm = bottom;
        c.placement.wall_opening_height_mm = height;
        c
    }
    fn layout(all: &[Contour]) -> Layout {
        Layout {
            levels: vec![Level {
                id: 1,
                z: 0.,
                top: 3000.,
            }],
            owners: all.iter().map(|c| (c.id, 1)).collect(),
            legacy_wall_extent: None,
        }
    }
    fn area(patches: &[Patch]) -> f64 {
        patches
            .iter()
            .map(|p| {
                (p.ends[1][0] - p.ends[0][0]).hypot(p.ends[1][1] - p.ends[0][1]) * (p.z[1] - p.z[0])
            })
            .sum()
    }
    fn ring(points: impl IntoIterator<Item = Point>) -> LineString<f64> {
        let mut points = points.into_iter().map(|p| (p[0], p[1])).collect::<Vec<_>>();
        points.push(points[0]);
        LineString::from(points)
    }

    #[test]
    fn wall_opening_windows_doors_overlap_and_perimeters_share_one_geometry() {
        let wall = c(1, Kind::Support, vec![[0., 0.], [6000., 0.]]);
        let window = opening(2, 1, [[2000., 0.], [4000., 0.]], 800., 1200.);
        let p = patches(&wall, &[window.clone()], [0., 3000.], 500.).unwrap();
        assert!((area(&p) - 15_600_000.).abs() < 1e-6);
        let perimeter = boundary_edges(&p)
            .iter()
            .map(|[a, b]| (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2]))
            .sum::<f64>();
        assert!(
            (perimeter - 24400.).abs() < 1e-5,
            "outer18m plus window6.4m, without patch seams: {perimeter}"
        );
        assert!(!p.iter().any(|p| p.contains([3000., 0., 1400.], 0.)));
        let overlapping = opening(3, 1, [[3000., 0.], [5000., 0.]], 1500., 1000.);
        let door = opening(4, 1, [[500., 0.], [1500., 0.]], -500., 2500.);
        let all = [window, overlapping, door];
        let p = patches(&wall, &all, [0., 3000.], 500.).unwrap();
        assert!(
            (area(&p) - 12_100_000.).abs() < 1e-6,
            "union of overlapping voids, door clipped at base"
        );
        for probe in [[3000., 0., 1400.], [4500., 0., 2000.], [1000., 0., 500.]] {
            assert!(!p.iter().any(|p| p.contains(probe, 0.)));
        }
        assert!(p.iter().any(|p| p.contains([1000., 0., 2500.], 0.)));
        assert!(opening_face(&all[2], [0., 3000.])
            .unwrap()
            .iter()
            .all(|p| p[2] >= 0.));
    }

    #[test]
    fn wall_opening_oblique_axis_remap_preserves_mm_width_and_serde_defaults() {
        let wall = c(1, Kind::Support, vec![[1000., 2000.], [4600., 6800.]]);
        let hole = opening(2, 1, [[1600., 2800.], [2200., 3600.]], 800., 1200.);
        let r = resolve(&hole, &wall, [-300., 2700.]).unwrap();
        assert_eq!(r.segment_index, 0);
        assert!((r.s[0] - 1000.).abs() < 1e-8);
        assert!((r.s[1] - 2000.).abs() < 1e-8);
        assert_eq!(r.z, [500., 1700.]);
        assert!(
            (area(&patches(&wall, &[hole.clone()], [-300., 2700.], 500.).unwrap()) - 16_800_000.)
                .abs()
                < 1e-5
        );
        let moved = c(1, Kind::Support, vec![[100., -200.], [100., 6800.]]);
        assert_eq!(
            remap_axis(&hole, &wall, &moved).unwrap(),
            [[100., 800.], [100., 1800.]]
        );
        let short = c(1, Kind::Support, vec![[100., -200.], [100., 1700.]]);
        assert!(remap_axis(&hole, &wall, &short).is_err());
        let default = c(3, Kind::WallOpening, vec![[0., 0.], [1000., 0.]]);
        assert_eq!(default.placement.wall_opening_bottom_mm, 0.);
        assert_eq!(default.placement.wall_opening_height_mm, 2100.);
        let json = serde_json::to_string(&default).unwrap();
        assert!(!json.contains("wall_opening_"));
        let json = serde_json::to_string(&hole).unwrap();
        let restored: Contour = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, hole);
    }

    #[test]
    fn wall_opening_rejects_missing_parent_corner_curves_and_empty_vertical_overlap() {
        let wall = c(
            1,
            Kind::Support,
            vec![[0., 0.], [3000., 0.], [3000., 2000.]],
        );
        let mut hole = opening(2, 1, [[1000., 0.], [3000., 1000.]], 0., 2100.);
        assert!(validate(&hole, &[wall.clone()]).is_err());
        hole.points = vec![[1000., 0.], [2000., 0.]];
        assert!(validate(&hole, &[wall.clone()]).is_ok());
        assert!(validate(&hole, &[]).is_err());
        hole.placement.wall_opening_height_mm = 0.;
        assert!(validate(&hole, &[wall.clone()]).is_err());
        hole.placement.wall_opening_height_mm = 2100.;
        hole.placement.wall_opening_bottom_mm = 4000.;
        assert!(resolve(&hole, &wall, [0., 3000.])
            .unwrap_err()
            .contains("полностью вне"));
        let curved:Contour=serde_json::from_value(serde_json::json!({"id":1,"kind":"Support","points":[[0,0],[3000,0]],"curves":[{"Arc":[[0,0],[1500,500],[3000,0]]}],"support_open":true})).unwrap();
        hole.placement.wall_opening_bottom_mm = 0.;
        assert!(validate(&hole, &[curved]).is_err());
    }

    #[test]
    fn wall_opening_wall_only_mesh_has_no_void_faces_or_phantom_nodes_and_solves() {
        for oblique in [false, true] {
            for merge in [false, true] {
                let xy = |s: f64| {
                    if oblique {
                        [1000. + 0.6 * s, 2000. + 0.8 * s]
                    } else {
                        [s, 0.]
                    }
                };
                let wall = c(1, Kind::Support, vec![xy(0.), xy(6000.)]);
                let window = opening(2, 1, [xy(2000.), xy(4000.)], 800., 1400.);
                let door = opening(3, 1, [xy(500.), xy(1500.)], 0., 2100.);
                let all = [wall, window, door];
                let mesh = building_mesh::generate(
                    &all,
                    500.,
                    layout(&all),
                    quad_mesh::Options {
                        merge,
                        ..Default::default()
                    },
                )
                .unwrap();
                assert!(
                    mesh.elements.is_empty(),
                    "wall-only source must not create a phantom slab"
                );
                let material = fem::element::Material::default();
                let settings = fem::shell::Settings {
                    automatic_building_bottom: true,
                    automatic_building_top: false,
                    building_bottom_mask: 63,
                    materials: BTreeMap::from([(1, material)]),
                    ..Default::default()
                };
                let scene = fem::shell::scene(&mesh, &[], &settings, 500., &all).unwrap();
                let used = scene
                    .surfaces
                    .iter()
                    .flat_map(|s| s.nodes.iter().copied())
                    .chain(scene.beams.iter().flat_map(|b| b.nodes))
                    .collect::<BTreeSet<_>>();
                assert_eq!(
                    used.len(),
                    scene.xyz.len(),
                    "no source skeleton node may survive inside a door without an FE"
                );
                let origin = xy(0.);
                let tangent = if oblique { [0.6, 0.8] } else { [1., 0.] };
                let mut physical_area = 0.;
                let holes = [
                    Polygon::new(
                        ring([[2000., 800.], [4000., 800.], [4000., 2200.], [2000., 2200.]]),
                        vec![],
                    ),
                    Polygon::new(
                        ring([[500., 0.], [1500., 0.], [1500., 2100.], [500., 2100.]]),
                        vec![],
                    ),
                ];
                for surface in &scene.surfaces {
                    assert_eq!(surface.support, Some(1));
                    let p = surface
                        .nodes
                        .iter()
                        .map(|&n| {
                            let p = scene.xyz[n];
                            [
                                (p[0] - origin[0]) * tangent[0] + (p[1] - origin[1]) * tangent[1],
                                p[2],
                            ]
                        })
                        .collect::<Vec<_>>();
                    let polygon = Polygon::new(ring(p), vec![]);
                    physical_area += polygon.unsigned_area();
                    for h in &holes {
                        assert!(
                            polygon.intersection(h).unsigned_area() < 1e-3,
                            "FE crosses a void"
                        );
                    }
                }
                assert!(
                    (physical_area - 13_100_000.).abs() < 1e-2,
                    "area {physical_area} oblique{oblique} merge{merge}"
                );
                let mut case = LoadCase::new(1);
                case.kind = LoadType::SelfWeight;
                let result = fem::solve_with_support_height(
                    &mesh,
                    &all,
                    &BTreeMap::new(),
                    &[case],
                    10.,
                    500.,
                    fem::ElementType::Mindlin,
                    &settings,
                )
                .unwrap();
                eprintln!("WALL_OPENING_BALANCE oblique={oblique} merge={merge} applied={:.12} balance={:.12} reaction={:.12} moments={:?} residual={:.3e}",result.cases[0].applied_kn,result.cases[0].balance_kn,result.cases[0].shell.as_ref().unwrap().restrained_reactions_kn.iter().map(|f|f[2]).sum::<f64>(),result.cases[0].balance_m_knm,result.cases[0].relative_residual);
                assert!((result.cases[0].applied_kn - 72.05).abs() < 1e-7);
                assert!(result.cases[0].balance_kn.abs() < 1e-6);
                assert!(result.cases[0].balance_m_knm.iter().all(|m| m.abs() < 1e-6));
            }
        }
    }

    #[test]
    fn wall_opening_slab_nodes_inside_door_are_not_wall_support_nodes() {
        let wall = c(1, Kind::Support, vec![[0., 0.], [6000., 0.]]);
        let hole = opening(2, 1, [[1000., 0.], [3000., 0.]], 0., 2100.);
        let mut slab = c(
            3,
            Kind::Slab,
            vec![[0., 0.], [6000., 0.], [6000., 3000.], [0., 3000.]],
        );
        slab.support_open = false;
        let all = [wall, hole, slab];
        let mesh = building_mesh::generate(&all, 500., layout(&all), quad_mesh::Options::default())
            .unwrap();
        let settings = fem::shell::Settings::default();
        let scene = fem::shell::scene(
            &mesh,
            &vec![fem::element::Material::default(); mesh.elements.len()],
            &settings,
            500.,
            &all,
        )
        .unwrap();
        let inside = scene
            .xyz
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p[0] > 1000. + EPS && p[0] < 3000. - EPS && p[1].abs() < EPS && p[2].abs() < EPS
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        assert!(!inside.is_empty());
        for n in inside {
            assert!(!scene.support_nodes[&1].contains(&n));
            assert!(!mesh.support_boundary[&1].contains(&n));
        }
    }

    #[test]
    fn wall_opening_contacts_and_bound_rigid_links_stop_at_void_boundaries() {
        let wall = c(1, Kind::Support, vec![[0., 0.], [6000., 0.]]);
        let hole = opening(2, 1, [[2000., 0.], [4000., 0.]], 800., 1400.);
        let mut slab = c(
            3,
            Kind::Slab,
            vec![[0., -1000.], [6000., -1000.], [6000., 1000.], [0., 1000.]],
        );
        slab.placement.slab.offset_mm = 1500.;
        slab.support_open = false;
        let crossing = c(4, Kind::Support, vec![[3000., -1000.], [3000., 1000.]]);
        let mut all = vec![wall, hole, slab, crossing];
        let graph = crate::plan_trace::intersections::build(&all, Some(&layout(&all)), [0., 3000.])
            .unwrap();
        let slab_length = graph
            .lines
            .iter()
            .filter(|l| l.owners.contains(&1) && l.owners.contains(&3))
            .map(|l| {
                let [a, b] = l.ends;
                assert!(!((a[0] + b[0]) * 0.5 > 2000. + EPS && (a[0] + b[0]) * 0.5 < 4000. - EPS));
                (a[0] - b[0]).hypot(a[1] - b[1])
            })
            .sum::<f64>();
        assert!((slab_length - 4000.).abs() < 1e-6);
        let vertical = graph
            .lines
            .iter()
            .filter(|l| l.owners.contains(&1) && l.owners.contains(&4))
            .map(|l| {
                let [a, b] = l.ends;
                let z = (a[2] + b[2]) * 0.5;
                assert!(z < 800. + EPS || z > 2200. - EPS);
                (a[2] - b[2]).abs()
            })
            .sum::<f64>();
        assert!((vertical - 1600.).abs() < 1e-6);
        all.truncate(2);
        all.push(c(10, Kind::Column, vec![[3000., -500.]]));
        let mut link = c(11, Kind::RigidLink, vec![[3000., -500.], [3000., 0.]]);
        link.placement.rigid_link_targets = Some([10, 1]);
        all.push(link);
        let stations =
            crate::plan_trace::rigid_links::prepare(&all, &layout(&all), 400., &[]).unwrap();
        assert!(!stations.is_empty());
        for station in &stations {
            let z = station.master.xyz[2];
            assert!(z <= 800. + EPS || z >= 2200. - EPS);
            assert!(station.slaves.iter().all(|s| s.owner == 1));
        }
        for z in [0., 800., 2200., 3000.] {
            assert!(stations.iter().any(|s| (s.master.xyz[2] - z).abs() < EPS));
        }
    }
}
