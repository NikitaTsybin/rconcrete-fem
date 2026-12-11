//! Recover constant-thickness wall axes, including rotated orthogonal L/U/T footprints.
use super::*;
use mini_fem::geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
#[path = "generator_wall_network.rs"]
mod network;

#[derive(Clone, Copy, Debug)]
struct Axis {
    horizontal: bool,
    fixed: f64,
    lo: f64,
    hi: f64,
}
impl Axis {
    fn point(self, t: f64) -> Point {
        if self.horizontal {
            [t, self.fixed]
        } else {
            [self.fixed, t]
        }
    }
    fn contains(self, p: Point, tol: f64) -> bool {
        let t = if self.horizontal { p[0] } else { p[1] };
        t >= self.lo - tol && t <= self.hi + tol
    }
}
pub(super) struct WallAxes {
    pub lines: Vec<Vec<Point>>,
    pub thickness: f64,
}
fn inside(p: Point, polygon: &[Point]) -> bool {
    crate::plan_trace::geometry::inside(p, polygon)
}
fn polygon(points: Vec<Point>) -> MultiPolygon<f64> {
    MultiPolygon(vec![Polygon::new(LineString::from(points), vec![])])
}
fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> MultiPolygon<f64> {
    polygon(vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
}
pub(super) fn recognize(points: Vec<Point>, tol: f64) -> Result<WallAxes, String> {
    if points.len() < 4 || points.len() > 256 {
        return Err("Габарит стены должен содержать от 4 до 256 вершин".into());
    }
    model::valid(&points)?;
    if let Ok(f) = profiles::rectangle(String::new(), points.clone(), tol) {
        let (w, h) = f.shape.dimensions();
        let thickness = w.round();
        if thickness < 1. {
            return Err("Толщина стены меньше 1 мм".into());
        }
        let along = [-f.angle.sin(), f.angle.cos()];
        return Ok(WallAxes {
            thickness,
            lines: vec![vec![
                [
                    f.center[0] - along[0] * h / 2.,
                    f.center[1] - along[1] * h / 2.,
                ],
                [
                    f.center[0] + along[0] * h / 2.,
                    f.center[1] + along[1] * h / 2.,
                ],
            ]],
        });
    }
    let origin = points[0];
    let longest = (0..points.len())
        .max_by(|&a, &b| {
            length(sub(points[(a + 1) % points.len()], points[a]))
                .total_cmp(&length(sub(points[(b + 1) % points.len()], points[b])))
        })
        .unwrap();
    let edge = sub(points[(longest + 1) % points.len()], points[longest]);
    let angle = edge[1]
        .atan2(edge[0])
        .rem_euclid(std::f64::consts::FRAC_PI_2);
    let (s, c) = angle.sin_cos();
    let local = points
        .iter()
        .map(|p| {
            let v = sub(*p, origin);
            [c * v[0] + s * v[1], -s * v[0] + c * v[1]]
        })
        .collect::<Vec<_>>();
    if (0..local.len()).any(|i| {
        let d = sub(local[(i + 1) % local.len()], local[i]);
        d[0].abs() > tol && d[1].abs() > tol
    }) {
        return Err("Габарит ломаной стены должен иметь прямоугольные повороты; общий поворот контура допускается".into());
    }
    let snap = |coordinate: usize| {
        let mut values = local.iter().map(|p| p[coordinate]).collect::<Vec<_>>();
        values.sort_by(f64::total_cmp);
        let mut groups: Vec<Vec<f64>> = vec![];
        for v in values {
            if groups.last().is_some_and(|g| v - g[0] <= tol) {
                groups.last_mut().unwrap().push(v);
            } else {
                groups.push(vec![v]);
            }
        }
        groups
            .into_iter()
            .map(|g| (g[0], g.iter().sum::<f64>() / g.len() as f64))
            .collect::<Vec<_>>()
    };
    let xs = snap(0);
    let ys = snap(1);
    let nearest = |v: f64, levels: &[(f64, f64)]| {
        levels
            .iter()
            .min_by(|a, b| (v - a.1).abs().total_cmp(&(v - b.1).abs()))
            .unwrap()
            .1
    };
    let mut outline = local
        .iter()
        .map(|p| [nearest(p[0], &xs), nearest(p[1], &ys)])
        .collect::<Vec<_>>();
    loop {
        let remove = (0..outline.len()).find(|&i| {
            let a = sub(outline[i], outline[(i + outline.len() - 1) % outline.len()]);
            let b = sub(outline[(i + 1) % outline.len()], outline[i]);
            length(a) <= tol * 0.01 || cross(a, b).abs() < 1e-8 && dot(a, b) >= 0.
        });
        if let Some(i) = remove {
            outline.remove(i);
            if outline.len() < 4 {
                return Err("Вырожденный габарит стены".into());
            }
        } else {
            break;
        }
    }
    let edges = (0..outline.len())
        .map(|i| {
            let a = outline[i];
            let b = outline[(i + 1) % outline.len()];
            let horizontal = (a[1] - b[1]).abs() < tol * 0.01;
            let (fixed, u, v) = if horizontal {
                ((a[1] + b[1]) * 0.5, a[0], b[0])
            } else {
                ((a[0] + b[0]) * 0.5, a[1], b[1])
            };
            (
                Axis {
                    horizontal,
                    fixed,
                    lo: u.min(v),
                    hi: u.max(v),
                },
                (v - u).signum(),
            )
        })
        .collect::<Vec<_>>();
    let mut pairs = vec![];
    for i in 0..edges.len() {
        for j in 0..i {
            let (a, da) = edges[i];
            let (b, db) = edges[j];
            if a.horizontal != b.horizontal || da * db >= 0. {
                continue;
            }
            let d = (a.fixed - b.fixed).abs();
            let lo = a.lo.max(b.lo);
            let hi = a.hi.min(b.hi);
            if d <= tol * 0.1 || hi - lo <= tol * 0.01 {
                continue;
            }
            let axis = Axis {
                horizontal: a.horizontal,
                fixed: (a.fixed + b.fixed) * 0.5,
                lo,
                hi,
            };
            if inside(axis.point((lo + hi) * 0.5), &outline) {
                pairs.push((d, axis));
            }
        }
    }
    let raw = pairs
        .iter()
        .map(|(d, _)| *d)
        .min_by(f64::total_cmp)
        .ok_or("Не найдены парные грани стены")?;
    let thickness = raw.round();
    if thickness < 1. || thickness > 100000. {
        return Err("Толщина стены вне допустимого диапазона".into());
    }
    let mut axes = pairs
        .into_iter()
        .filter(|(d, _)| (*d - raw).abs() <= tol)
        .map(|(_, a)| a)
        .collect::<Vec<_>>();
    // Join interrupted opposite faces through a corner or a T-junction, only inside the footprint.
    loop {
        let mut merge = None;
        for i in 0..axes.len() {
            for j in 0..i {
                let (a, b) = (axes[i], axes[j]);
                let gap = a.lo.max(b.lo) - a.hi.min(b.hi);
                if a.horizontal == b.horizontal
                    && (a.fixed - b.fixed).abs() <= tol
                    && gap <= raw + tol
                    && inside(a.point((a.lo.max(b.lo) + a.hi.min(b.hi)) * 0.5), &outline)
                {
                    merge = Some((i, j));
                    break;
                }
            }
            if merge.is_some() {
                break;
            }
        }
        if let Some((i, j)) = merge {
            let a = axes.remove(i);
            axes[j].lo = axes[j].lo.min(a.lo);
            axes[j].hi = axes[j].hi.max(a.hi);
        } else {
            break;
        }
    }
    let mut junctions = vec![];
    for i in 0..axes.len() {
        for j in 0..i {
            if axes[i].horizontal == axes[j].horizontal {
                continue;
            }
            let (h, v) = if axes[i].horizontal {
                (axes[i], axes[j])
            } else {
                (axes[j], axes[i])
            };
            let p = [v.fixed, h.fixed];
            if h.contains(p, raw * 1.5 + tol)
                && v.contains(p, raw * 1.5 + tol)
                && inside(p, &outline)
            {
                for k in [i, j] {
                    let t = if axes[k].horizontal { p[0] } else { p[1] };
                    axes[k].lo = axes[k].lo.min(t);
                    axes[k].hi = axes[k].hi.max(t);
                }
                junctions.push(p);
            }
        }
    }
    // Reject variable-thickness or ambiguous footprints instead of guessing a different wall.
    let mut restored = MultiPolygon(vec![]);
    let half = thickness * 0.5;
    for a in &axes {
        let strip = if a.horizontal {
            rect(a.lo, a.fixed - half, a.hi, a.fixed + half)
        } else {
            rect(a.fixed - half, a.lo, a.fixed + half, a.hi)
        };
        restored = restored.union(&strip);
    }
    for p in &junctions {
        restored = restored.union(&rect(p[0] - half, p[1] - half, p[0] + half, p[1] + half));
    }
    let original = polygon(local.clone());
    let difference = original.difference(&restored).unsigned_area()
        + restored.difference(&original).unsigned_area();
    let perimeter = (0..local.len())
        .map(|i| length(sub(local[(i + 1) % local.len()], local[i])))
        .sum::<f64>();
    if difference > (tol + 0.51) * perimeter * 2. {
        return Err(format!("Не удалось однозначно восстановить стену постоянной толщины: несовпадение площади {:.1} мм²",difference));
    }
    let lines = chains(&axes, &junctions, tol)?;
    if lines.is_empty() {
        return Err("Не найдена средняя линия стены".into());
    }
    Ok(WallAxes {
        thickness,
        lines: lines
            .into_iter()
            .map(|line| {
                line.into_iter()
                    .map(|p| {
                        [
                            origin[0] + c * p[0] - s * p[1],
                            origin[1] + s * p[0] + c * p[1],
                        ]
                    })
                    .collect()
            })
            .collect(),
    })
}
fn chains(axes: &[Axis], junctions: &[Point], tol: f64) -> Result<Vec<Vec<Point>>, String> {
    let mut points: Vec<Point> = vec![];
    let mut edges = vec![];
    let mut unique = BTreeSet::new();
    let mut node = |p: Point| {
        if let Some(id) = points.iter().position(|q| length(sub(*q, p)) <= tol) {
            id
        } else {
            points.push(p);
            points.len() - 1
        }
    };
    for a in axes {
        let mut cuts = vec![a.lo, a.hi];
        cuts.extend(
            junctions
                .iter()
                .filter(|p| {
                    a.contains(**p, tol)
                        && (if a.horizontal {
                            p[1] - a.fixed
                        } else {
                            p[0] - a.fixed
                        })
                        .abs()
                            <= tol
                })
                .map(|p| if a.horizontal { p[0] } else { p[1] }),
        );
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() <= tol);
        for w in cuts.windows(2) {
            let u = node(a.point(w[0]));
            let v = node(a.point(w[1]));
            if u != v && unique.insert((u.min(v), u.max(v))) {
                edges.push((u, v));
            }
        }
    }
    let mut adjacent = vec![vec![]; points.len()];
    for (i, &(a, b)) in edges.iter().enumerate() {
        adjacent[a].push(i);
        adjacent[b].push(i);
    }
    let mut used = BTreeSet::new();
    let mut result = vec![];
    for start in (0..points.len())
        .filter(|&i| adjacent[i].len() != 2)
        .chain(0..points.len())
    {
        for &first in &adjacent[start] {
            if used.contains(&first) {
                continue;
            }
            let mut line = vec![points[start]];
            let mut edge = first;
            let mut at = start;
            loop {
                if !used.insert(edge) {
                    break;
                }
                let (a, b) = edges[edge];
                at = if a == at { b } else { a };
                line.push(points[at]);
                if at == start || adjacent[at].len() != 2 {
                    break;
                }
                edge = *adjacent[at]
                    .iter()
                    .find(|e| !used.contains(e))
                    .ok_or("Оборванная средняя линия")?;
            }
            if line.len() > 1 {
                result.push(line);
            }
        }
    }
    Ok(result)
}
impl Data {
    pub(super) fn walls_from_geometry(
        &self,
        n: &Node,
        underlays: &[underlay::Underlay],
        building: &building::Building,
    ) -> Result<Draft, String> {
        let paths = self.geometry_input(n.id, 0, underlays)?;
        if paths.is_empty() {
            return Err(format!("Узел {}: фильтр не передал ни одной линии", n.id));
        }
        if paths.iter().any(|p| p.points.len() > 4096) {
            return Err(format!(
                "Узел {}: полилиния содержит больше 4096 вершин; упростите исходную геометрию",
                n.id
            ));
        }
        let mut recognized = Vec::new();
        let mut recognized_paths = BTreeSet::<String>::new();
        let mut draft = Draft::default();
        if n.value.recognize_wall_thickness {
            let mut groups = BTreeMap::<(u64, Option<usize>), Vec<&DxfGeometry>>::new();
            for p in paths
                .iter()
                .filter(|p| p.curves.iter().all(|c| matches!(c, model::Curve::Line(..))))
            {
                groups
                    .entry((p.source, p.block_instance))
                    .or_default()
                    .push(p);
            }
            for group in groups.into_values() {
                let rings = profiles::closed_rings(group, n.value.section_tolerance_mm)?;
                for (indices, walls) in
                    network::recognize_available(&rings.rings, n.value.section_tolerance_mm)
                {
                    for i in indices {
                        recognized_paths.extend(rings.members[&rings.rings[i].0].iter().cloned());
                    }
                    recognized.extend(walls);
                }
            }
            draft.notes.push(format!(
                "Стены · распознано габаритов {} · полилиний с толщиной нода {}",
                recognized.len(),
                paths.len().saturating_sub(recognized_paths.len()),
            ));
        }
        for (floor_key, base, _) in self.floor_levels(n, building)? {
            draft.floors.push(base);
            let mut add = |key, points, curves, closed, depth| {
                if draft.specs.len() >= LIMIT {
                    return Err("Слишком много стен".to_owned());
                }
                draft.specs.push(Spec {
                    receives_wind: false,
                    key,
                    parent_key: None,
                    node: n.id,
                    kind: Kind::Support,
                    points,
                    curves,
                    closed,
                    floor_z: base,
                    z: base + n.z_offset,
                    top: base + n.z_offset + n.height,
                    width: n.width,
                    depth,
                    e: n.e,
                    nu: n.nu,
                    angle: 0.,
                    section_shape: None,
                });
                Ok(())
            };
            for (token, wall) in &recognized {
                for (i, line) in wall.lines.iter().enumerate() {
                    let closed = line
                        .first()
                        .zip(line.last())
                        .is_some_and(|(a, b)| length(sub(*a, *b)) <= 0.001);
                    let mut points = line.clone();
                    if closed {
                        points.pop();
                    }
                    add(
                        format!("{}:{floor_key}:wall{token}:{i}", n.id),
                        points,
                        vec![],
                        closed,
                        wall.thickness,
                    )?;
                }
            }
            for path in paths
                .iter()
                .filter(|p| !recognized_paths.contains(&p.token))
            {
                add(
                    format!("{}:{floor_key}:dxf{}", n.id, path.token),
                    path.points.clone(),
                    path.curves.clone(),
                    path.closed,
                    n.depth,
                )?;
            }
        }
        Ok(draft)
    }
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn length(v: Point) -> f64 {
    v[0].hypot(v[1])
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rotate(points: &[Point], angle: f64) -> Vec<Point> {
        let (s, c) = angle.sin_cos();
        points
            .iter()
            .map(|p| [12345. + c * p[0] - s * p[1], -6789. + s * p[0] + c * p[1]])
            .collect()
    }
    #[test]
    fn straight_l_u_and_t_footprints_recover_axes_and_mm_thickness() {
        let rectangle = vec![[0., 0.], [2000., 0.], [2000., 200.4], [0., 200.4]];
        let l = vec![
            [0., 0.],
            [2000., 0.],
            [2000., 200.],
            [200., 200.],
            [200., 3000.],
            [0., 3000.],
        ];
        let u = vec![
            [0., 0.],
            [2000., 0.],
            [2000., 3000.],
            [1800., 3000.],
            [1800., 200.],
            [200., 200.],
            [200., 3000.],
            [0., 3000.],
        ];
        let t = vec![
            [0., 0.],
            [2000., 0.],
            [2000., 200.],
            [1100., 200.],
            [1100., 3000.],
            [900., 3000.],
            [900., 200.],
            [0., 200.],
        ];
        for (points, bends) in [(rectangle, 2), (l, 3), (u.clone(), 4), (t, 2)] {
            for angle in [0., 0.37, -0.6] {
                let result = recognize(rotate(&points, angle), 1.).unwrap();
                assert_eq!(result.thickness, 200.);
                assert!(result.lines.iter().any(|l| l.len() >= bends));
                assert!(result
                    .lines
                    .iter()
                    .all(|l| l.windows(2).all(|w| length(sub(w[0], w[1])) > 1.)));
            }
        }
        let result = recognize(u, 1.).unwrap();
        assert_eq!(result.lines.len(), 1);
        let p = &result.lines[0];
        assert!(p.iter().any(|p| length(sub(*p, [100., 100.])) < 1e-6));
        assert!(p.iter().any(|p| length(sub(*p, [1900., 100.])) < 1e-6));
    }
    #[test]
    fn variable_width_and_skewed_nonrectangular_profiles_are_not_guessed() {
        let variable = vec![
            [0., 0.],
            [2000., 0.],
            [2000., 200.],
            [400., 200.],
            [400., 3000.],
            [0., 3000.],
        ];
        assert!(recognize(variable, 1.).is_err());
        assert!(recognize(vec![[0., 0.], [2000., 0.], [1800., 500.], [100., 300.]], 1.).is_err());
    }
    #[test]
    fn footprint_walls_apply_distinct_thicknesses_with_fallback_for_unrecognized_paths() {
        let mut app = App::new_project();
        let l = vec![
            [0., 0.],
            [2000., 0.],
            [2000., 200.],
            [200., 200.],
            [200., 3000.],
            [0., 3000.],
        ];
        let u = vec![
            [4000., 0.],
            [6000., 0.],
            [6000., 3000.],
            [5700., 3000.],
            [5700., 300.],
            [4300., 300.],
            [4300., 3000.],
            [4000., 3000.],
        ];
        let path = |points, closed| import::Path2 {
            points,
            closed,
            layer: "W".into(),
            curves: vec![],
            color: crate::plan_trace::source_dxf::Color::Aci(7),
        };
        let mut paths = vec![path(l, true)];
        for i in 0..u.len() {
            paths.push(path(vec![u[i], u[(i + 1) % u.len()]], false));
        }
        app.append_dxf(import::Drawing {
            paths,
            unit_mm: 1.,
            ..Default::default()
        });
        app.generator
            .data
            .dxf_template(Some(app.underlays[0].id), app.building.active);
        let wall = app
            .generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 3)
            .unwrap();
        wall.value.recognize_wall_thickness = true;
        wall.depth = 175.;
        app.apply_generator().unwrap();
        assert_eq!(app.contours.len(), 2);
        let widths = app
            .contours
            .iter()
            .map(|c| {
                app.stiffnesses
                    .resolved_entry(c.id)
                    .unwrap()
                    .material
                    .thickness_mm
                    .round() as u32
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(widths, BTreeSet::from([200, 300]));
        assert!(app.contours.iter().any(|c| c.points.len() == 3));
        assert!(app.contours.iter().any(|c| c.points.len() == 4));
        let owned = app.generator.data.owned.clone();
        app.apply_generator().unwrap();
        assert_eq!(app.generator.data.owned, owned);
        let underlay::Data::Dxf(drawing) = &mut app.underlays[0].data else {
            unreachable!()
        };
        drawing.paths[0].points[3][0] = 400.;
        drawing
            .paths
            .push(path(vec![[8000., 0.], [8400., 0.], [8600., 350.]], false));
        assert_eq!(app.apply_generator().unwrap(), 3);
        for c in &app.contours {
            let section = app.stiffnesses.resolved_entry(c.id).unwrap();
            assert_eq!(
                section.material.thickness_mm,
                if c.points[0][0] < 4000. || c.points[0][0] > 7000. {
                    175.
                } else {
                    300.
                }
            );
        }
        assert!(app.contours.iter().any(|c| c.points.len() == 6));
    }

    #[test]
    fn replacing_cad_keeps_the_generator_source_and_undo_restores_drawing_bytes() {
        let bytes = |x| {
            format!("0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nW\n10\n{x}\n20\n0\n11\n{x}\n21\n1000\n0\nENDSEC\n0\nEOF\n")
        };
        let old = bytes(10);
        let next = bytes(210);
        let mut app = App::new_project();
        app.append_dxf(import::from_bytes(old.as_bytes(), "first.dxf").unwrap());
        app.underlays[0].origin = [20., 40.];
        app.underlays[0].scale = 2.;
        app.underlays[0].transparency = 0.35;
        let id = app.underlays[0].id;
        let floor = app.building.active;
        app.building.underlay_floors.insert(id, floor);
        app.generator.data.dxf_template(Some(id), floor);
        app.apply_generator().unwrap();
        assert_eq!(app.contours[0].points[0][0], 40.);
        let initial_id = app.contours[0].id;
        let (tx, rx) = std::sync::mpsc::channel();
        app.load = Some(rx);
        tx.send(App::cad_import_from_browser(next.as_bytes(), "changed.dxf", Some(id)).map(Some))
            .unwrap();
        app.poll_load();
        assert_eq!(app.underlays.len(), 1);
        assert_eq!(app.underlays[0].name, "first.dxf");
        assert_eq!(app.underlays[0].origin, [20., 40.]);
        assert_eq!(app.underlays[0].scale, 2.);
        assert_eq!(app.underlays[0].transparency, 0.35);
        assert_eq!(app.building.underlay_floors[&id], floor);
        assert_eq!(app.contours[0].points[0][0], 40.);
        assert!(app.undo_underlay());
        let underlay::Data::Dxf(drawing) = &app.underlays[0].data else {
            unreachable!()
        };
        assert_eq!(
            drawing.original.as_ref().unwrap().bytes.as_slice(),
            old.as_bytes()
        );
        app.replace_cad_underlay(
            id,
            import::from_bytes(next.as_bytes(), "changed.dxf").unwrap(),
        )
        .unwrap();
        assert_eq!(app.apply_generator().unwrap(), 1);
        assert_eq!(app.contours[0].points[0][0], 440.);
        assert_eq!(app.contours[0].id, initial_id);
    }

    #[test]
    #[ignore = "requires a local DWG fixture for wall-axis recognition"]
    fn drawing2_dwg_recognizes_walls_by_insertion_and_builds_touching_slabs() {
        let path = std::path::PathBuf::from(std::env::var_os("MINI_FEM_DRAWING2_DWG").unwrap());
        let mut app = App::new_project();
        let drawing = crate::plan_trace::dwg_import::read(&path).unwrap().drawing;
        let walls = drawing
            .paths
            .iter()
            .enumerate()
            .filter(|(_, p)| p.layer == "!Стены" && p.closed)
            .map(|(i, _)| drawing.path_blocks.as_ref().unwrap()[&i])
            .collect::<BTreeSet<_>>();
        assert_eq!(walls.len(), 5);
        // Emulate an earlier saved project with original bytes and no insert metadata.
        let mut drawing = drawing;
        drawing.path_blocks = None;
        app.append_dxf(drawing);
        let floor = app.building.active;
        let data = &mut app.generator.data;
        data.dxf_template(Some(app.underlays[0].id), floor);
        data.nodes.iter_mut().find(|n| n.id == 2).unwrap().layers =
            Some(BTreeSet::from(["!Стены".into()]));
        let wall = data.nodes.iter_mut().find(|n| n.id == 3).unwrap();
        wall.value.recognize_wall_thickness = true;
        wall.depth = 175.;
        for (id, layer) in [(5, "!Плиты"), (6, "!Отверстие")] {
            let mut filter = Node::new(id, NodeKind::LayerFilter, [0.; 2]);
            filter.layers = Some(BTreeSet::from([layer.into()]));
            data.nodes.push(filter);
            data.connect(1, id, 0).unwrap();
        }
        let mut slabs = Node::new(7, NodeKind::Slabs, [0.; 2]);
        slabs.target_floors.insert(floor);
        data.nodes.push(slabs);
        for (from, to, input) in [(5, 7, 2), (6, 7, 3), (7, 4, 0)] {
            data.connect(from, to, input).unwrap();
        }
        assert_eq!(app.apply_generator().unwrap(), 10);
        let mut thicknesses = app
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Support)
            .map(|c| {
                app.stiffnesses
                    .resolved_entry(c.id)
                    .unwrap()
                    .material
                    .thickness_mm as u32
            })
            .collect::<Vec<_>>();
        thicknesses.sort_unstable();
        assert_eq!(thicknesses, [175, 200, 200, 250, 250, 300]);
        assert_eq!(
            app.contours.iter().filter(|c| c.kind == Kind::Slab).count(),
            2
        );
        assert_eq!(
            app.contours.iter().filter(|c| c.kind == Kind::Hole).count(),
            2
        );
        let id = app.underlays[0].id;
        let name = app.underlays[0].name.clone();
        let generated = app.generator.data.owned.clone();
        let bytes = std::fs::read(path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        app.load = Some(rx);
        tx.send(App::cad_import_from_browser(&bytes, "updated.dwg", Some(id)).map(Some))
            .unwrap();
        app.poll_load();
        assert_eq!(app.underlays.len(), 1);
        assert_eq!(app.underlays[0].id, id);
        assert_eq!(app.underlays[0].name, name);
        assert_eq!(app.apply_generator().unwrap(), 10);
        assert_eq!(app.generator.data.owned, generated);
    }
}
