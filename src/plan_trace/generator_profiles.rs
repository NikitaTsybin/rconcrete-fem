//! Recognize section geometry before creating members. No bounding-box substitution for unknown shapes.
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum SectionShape {
    Rectangle { width: f64, depth: f64 },
}
impl SectionShape {
    pub fn dimensions(&self) -> (f64, f64) {
        match self {
            Self::Rectangle { width, depth } => (*width, *depth),
        }
    }
    pub fn compatible(
        &self,
        entry: &crate::plan_trace::stiffness::Entry,
        tolerance: f64,
    ) -> Option<f64> {
        if entry.family.section_family() != Family::Beam {
            return None;
        }
        let (w, h) = self.dimensions();
        if (entry.width_mm - w).abs() <= tolerance
            && (entry.material.thickness_mm - h).abs() <= tolerance
        {
            return Some(0.);
        }
        if (entry.width_mm - h).abs() <= tolerance
            && (entry.material.thickness_mm - w).abs() <= tolerance
        {
            return Some(std::f64::consts::FRAC_PI_2);
        }
        None
    }
}
#[derive(Clone, Debug)]
pub(super) struct Footprint {
    pub token: String,
    pub center: Point,
    pub angle: f64,
    pub shape: SectionShape,
}
#[derive(Default)]
pub(super) struct Rings {
    pub rings: Vec<(String, Vec<Point>)>,
    pub members: BTreeMap<String, BTreeSet<String>>,
    pub open: usize,
    pub input: usize,
}
pub(super) fn closed_rings<'a>(
    paths: impl IntoIterator<Item = &'a DxfGeometry>,
    tolerance: f64,
) -> Result<Rings, String> {
    let mut result = Rings::default();
    let mut segments = vec![];
    for path in paths {
        result.input += 1;
        if path
            .curves
            .iter()
            .any(|c| !matches!(c, model::Curve::Line(..)))
        {
            return Err(format!(
                "Линия {}: криволинейное сечение пока не поддержано",
                path.index + 1
            ));
        }
        let mut points = path.points.clone();
        let geometric_closed =
            points.len() > 2 && distance(points[0], *points.last().unwrap()) <= tolerance;
        if geometric_closed {
            points.pop();
        }
        if (path.closed || geometric_closed) && points.len() >= 3 {
            result.rings.push((path.token.clone(), points));
            result
                .members
                .insert(path.token.clone(), BTreeSet::from([path.token.clone()]));
            continue;
        }
        for (i, w) in points.windows(2).enumerate() {
            if distance(w[0], w[1]) > tolerance * 0.01 {
                segments.push((
                    format!("{}:{i}", path.token),
                    w[0],
                    w[1],
                    path.token.as_str(),
                ));
            }
        }
    }
    if segments.len() > 40_000 {
        return Err("Слишком много отрезков для распознавания сечений".into());
    }
    let mut vertices: Vec<Point> = vec![];
    let mut cells = BTreeMap::<(i64, i64), Vec<usize>>::new();
    let mut node = |p: Point| {
        let cell = (
            (p[0] / tolerance).floor() as i64,
            (p[1] / tolerance).floor() as i64,
        );
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(ids) = cells.get(&(cell.0 + dx, cell.1 + dy)) {
                    if let Some(&id) = ids
                        .iter()
                        .find(|&&id| distance(vertices[id], p) <= tolerance)
                    {
                        return id;
                    }
                }
            }
        }
        let id = vertices.len();
        vertices.push(p);
        cells.entry(cell).or_default().push(id);
        id
    };
    let mut edges = Vec::<(String, usize, usize, BTreeSet<&str>)>::new();
    let mut unique = BTreeMap::<_, usize>::new();
    for (token, a, b, path) in segments {
        let a = node(a);
        let b = node(b);
        if a != b {
            let key = (a.min(b), a.max(b));
            if let Some(&i) = unique.get(&key) {
                edges[i].3.insert(path);
            } else {
                unique.insert(key, edges.len());
                edges.push((token, a, b, BTreeSet::from([path])));
            }
        }
    }
    let mut adjacent = vec![vec![]; vertices.len()];
    for (i, (_, a, b, _)) in edges.iter().enumerate() {
        adjacent[*a].push(i);
        adjacent[*b].push(i);
    }
    let mut visited = BTreeSet::new();
    for seed in 0..edges.len() {
        if visited.contains(&seed) {
            continue;
        }
        let mut component = vec![];
        let mut queue = vec![seed];
        let mut nodes = BTreeSet::new();
        while let Some(i) = queue.pop() {
            if !visited.insert(i) {
                continue;
            }
            component.push(i);
            let (_, a, b, _) = &edges[i];
            for p in [*a, *b] {
                nodes.insert(p);
                queue.extend(adjacent[p].iter().copied().filter(|i| !visited.contains(i)));
            }
        }
        if nodes.iter().any(|&id| adjacent[id].len() != 2) {
            result.open += 1;
            continue;
        }
        let start = *nodes
            .iter()
            .min_by(|&&a, &&b| {
                vertices[a][0]
                    .total_cmp(&vertices[b][0])
                    .then(vertices[a][1].total_cmp(&vertices[b][1]))
            })
            .unwrap();
        let mut points = vec![vertices[start]];
        let mut at = start;
        let mut previous = None;
        loop {
            let i = *adjacent[at]
                .iter()
                .find(|&&i| Some(i) != previous)
                .ok_or("Оборванный контур сечения")?;
            let (_, a, b, _) = &edges[i];
            at = if *a == at { *b } else { *a };
            if at == start {
                break;
            }
            points.push(vertices[at]);
            previous = Some(i);
            if points.len() > component.len() {
                return Err("Не удалось замкнуть сечение".into());
            }
        }
        if points.len() >= 3 {
            let token = component
                .iter()
                .map(|&i| edges[i].0.as_str())
                .min()
                .unwrap()
                .to_owned();
            result.members.insert(
                token.clone(),
                component
                    .iter()
                    .flat_map(|&i| edges[i].3.iter().map(|&path| path.to_owned()))
                    .collect(),
            );
            result.rings.push((token, points));
        }
    }
    Ok(result)
}
pub(super) fn rectangle(
    token: String,
    mut points: Vec<Point>,
    tolerance: f64,
) -> Result<Footprint, String> {
    // Remove intermediate points on a straight side, preserving corners and rotations.
    loop {
        if points.len() <= 4 {
            break;
        }
        let remove = (0..points.len()).find(|&i| {
            let a = points[(i + points.len() - 1) % points.len()];
            let b = points[i];
            let c = points[(i + 1) % points.len()];
            let ab = [b[0] - a[0], b[1] - a[1]];
            let bc = [c[0] - b[0], c[1] - b[1]];
            cross(ab, bc).abs() <= tolerance * (norm(ab) + norm(bc)) && dot(ab, bc) > 0.
        });
        if let Some(i) = remove {
            points.remove(i);
        } else {
            break;
        }
    }
    if points.len() != 4 {
        return Err(format!(
            "Замкнутое сечение {token}: {} углов, пока поддерживается прямоугольник",
            points.len()
        ));
    }
    let e = (0..4)
        .map(|i| {
            [
                points[(i + 1) % 4][0] - points[i][0],
                points[(i + 1) % 4][1] - points[i][1],
            ]
        })
        .collect::<Vec<_>>();
    let l = e.iter().map(|e| norm(*e)).collect::<Vec<_>>();
    if l.iter().any(|l| *l <= tolerance * 2.)
        || (0..4).any(|i| dot(e[i], e[(i + 1) % 4]).abs() > tolerance * (l[i] + l[(i + 1) % 4]))
        || (l[0] - l[2]).abs() > tolerance * 2.
        || (l[1] - l[3]).abs() > tolerance * 2.
        || distance(
            [
                (points[0][0] + points[2][0]) * 0.5,
                (points[0][1] + points[2][1]) * 0.5,
            ],
            [
                (points[1][0] + points[3][0]) * 0.5,
                (points[1][1] + points[3][1]) * 0.5,
            ],
        ) > tolerance
    {
        return Err(format!(
            "Замкнутое сечение {token}: форма не является прямоугольником"
        ));
    }
    let a = (l[0] + l[2]) * 0.5;
    let b = (l[1] + l[3]) * 0.5;
    let axis = if a <= b { e[0] } else { e[1] };
    let mut angle = axis[1].atan2(axis[0]).rem_euclid(std::f64::consts::PI);
    if (a - b).abs() < 1e-6 {
        angle = angle.rem_euclid(std::f64::consts::FRAC_PI_2);
    }
    Ok(Footprint {
        token,
        center: [
            points.iter().map(|p| p[0]).sum::<f64>() / 4.,
            points.iter().map(|p| p[1]).sum::<f64>() / 4.,
        ],
        angle,
        shape: SectionShape::Rectangle {
            width: a.min(b),
            depth: a.max(b),
        },
    })
}
pub(super) fn canonical_rectangle(width: f64, depth: f64, angle: f64) -> (SectionShape, f64) {
    if width <= depth {
        (SectionShape::Rectangle { width, depth }, angle)
    } else {
        (
            SectionShape::Rectangle {
                width: depth,
                depth: width,
            },
            angle + std::f64::consts::FRAC_PI_2,
        )
    }
}
impl Data {
    pub(super) fn columns_from_geometry(
        &self,
        n: &Node,
        underlays: &[underlay::Underlay],
        building: &building::Building,
    ) -> Result<Draft, String> {
        let source = self
            .edges
            .iter()
            .find(|e| e.to == n.id && e.input == 0)
            .ok_or("Подключите точки или контуры к колоннам")?;
        let value = self.payload(source.from, source.output, underlays)?;
        let mut notes = vec![];
        let footprints = match value {
            Value::Points(points) => {
                let (shape, angle) =
                    canonical_rectangle(n.width, n.depth, n.value.column_angle_deg.to_radians());
                points
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| {
                        (
                            Footprint {
                                token: format!("point{i}"),
                                center: [p[0], p[1]],
                                angle,
                                shape: shape.clone(),
                            },
                            p[2],
                        )
                    })
                    .collect::<Vec<_>>()
            }
            Value::Lines(paths) => {
                let rings = closed_rings(&paths, n.value.section_tolerance_mm)?;
                notes.push(format!(
                    "Колонны: исходных линий {} · замкнутых сечений {} · открытых цепочек {}",
                    rings.input,
                    rings.rings.len(),
                    rings.open
                ));
                rings
                    .rings
                    .into_iter()
                    .map(|(token, points)| {
                        rectangle(token, points, n.value.section_tolerance_mm).map(|f| (f, 0.))
                    })
                    .collect::<Result<Vec<_>, _>>()?
            }
            _ => return Err("Колонны принимают точки, контуры сечений или сетку".into()),
        };
        if footprints.is_empty() {
            return Err("Не найдены точки или замкнутые сечения колонн".into());
        }
        let floors = self.floor_levels(n, building)?;
        if footprints.len().saturating_mul(floors.len()) > LIMIT {
            return Err("Слишком много колонн".into());
        }
        let mut draft = Draft {
            notes,
            ..Default::default()
        };
        for (floor_key, base, top) in floors {
            draft.floors.push(base);
            if top <= base {
                continue;
            }
            for (f, z) in &footprints {
                let (width, depth) = f.shape.dimensions();
                draft.specs.push(Spec {
                    receives_wind: false,
                    key: format!("{}:{floor_key}:column{}", n.id, f.token),
                    parent_key: None,
                    node: n.id,
                    kind: Kind::Column,
                    points: vec![f.center],
                    curves: vec![],
                    closed: false,
                    floor_z: base,
                    z: base + n.z_offset + z,
                    top: top + n.z_offset + z,
                    width,
                    depth,
                    e: n.e,
                    nu: n.nu,
                    angle: f.angle,
                    section_shape: Some(f.shape.clone()),
                });
            }
        }
        Ok(draft)
    }
}
fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn norm(v: Point) -> f64 {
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
    fn rectangle_points(center: Point, w: f64, h: f64, angle: f64) -> Vec<Point> {
        let (s, c) = angle.sin_cos();
        [
            [-w / 2., -h / 2.],
            [w / 2., -h / 2.],
            [w / 2., h / 2.],
            [-w / 2., h / 2.],
        ]
        .iter()
        .map(|p| {
            [
                center[0] + c * p[0] - s * p[1],
                center[1] + s * p[0] + c * p[1],
            ]
        })
        .collect()
    }
    fn path(index: usize, points: Vec<Point>, closed: bool) -> DxfGeometry {
        DxfGeometry {
            block_instance: None,
            source: 1,
            index,
            token: format!("1:{index}"),
            layer: "C".into(),
            points,
            closed,
            curves: vec![],
        }
    }
    #[test]
    fn recognizes_rotated_rectangles_and_four_unordered_lines_without_bbox_guessing() {
        for angle in [0., 0.3, 1.9] {
            let points = rectangle_points([10000., -20000.], 200., 600., angle);
            let r = rectangle("a".into(), points.clone(), 0.01).unwrap();
            assert!(distance(r.center, [10000., -20000.]) < 1e-7);
            let (w, h) = r.shape.dimensions();
            assert!((w - 200.).abs() < 1e-7 && (h - 600.).abs() < 1e-7);
            assert!((r.angle - angle.rem_euclid(std::f64::consts::PI)).abs() < 1e-7);
            let lines = [2, 0, 3, 1]
                .iter()
                .map(|&i| path(i, vec![points[(i + 1) % 4], points[i]], false))
                .collect::<Vec<_>>();
            let rings = closed_rings(&lines, 0.01).unwrap();
            assert_eq!(rings.rings.len(), 1);
            rectangle("b".into(), rings.rings[0].1.clone(), 0.01).unwrap();
        }
        assert!(rectangle(
            "triangle".into(),
            vec![[0., 0.], [100., 0.], [0., 100.]],
            1.
        )
        .is_err());
        assert!(rectangle(
            "skew".into(),
            vec![[0., 0.], [300., 0.], [400., 500.], [0., 500.]],
            1.
        )
        .is_err());
    }
    #[test]
    fn cad_coordinate_rounding_runs_after_placement_and_persists_in_the_generator() {
        let mut app = App::new_project();
        let points = rectangle_points([200.02, 500.04], 199.999999999, 1000., 0.);
        app.append_dxf(import::Drawing {
            paths: vec![import::Path2 {
                layer: "C".into(),
                points: points.clone(),
                closed: true,
                curves: vec![],
                color: crate::plan_trace::source_dxf::Color::Aci(7),
            }],
            unit_mm: 1.,
            ..Default::default()
        });
        let source = &mut app.underlays[0];
        source.origin = [12.2, -0.2];
        let data = &mut app.generator.data;
        data.dxf_template(Some(source.id), app.building.active);
        let old = data.dxf_geometry(2, &app.underlays).unwrap();
        assert!(old[0].points.iter().flatten().any(|v| v.fract() != 0.));
        data.nodes
            .iter_mut()
            .find(|n| n.id == 1)
            .unwrap()
            .coordinate_step_mm = 1.;
        let data: Data = serde_json::from_slice(&serde_json::to_vec(data).unwrap()).unwrap();
        let rounded = data.dxf_geometry(2, &app.underlays).unwrap();
        assert_eq!(
            rounded[0].points,
            vec![[112., 0.], [312., 0.], [312., 1000.], [112., 1000.]]
        );
        let footprint = rectangle("1".into(), rounded[0].points.clone(), 1.).unwrap();
        assert_eq!(footprint.shape.dimensions(), (200., 1000.));
        let underlay::Data::Dxf(drawing) = &app.underlays[0].data else {
            panic!("CAD fixture");
        };
        assert_eq!(drawing.paths[0].points, points);
    }

    #[test]
    fn geometry_columns_reuse_sections_preserve_angles_and_reapply_without_duplicates() {
        let mut app = App::new_project();
        let paths = [
            ([0., 0.], 200., 500., 0.),
            ([3000., 0.], 200., 500., 0.4),
            ([6000., 0.], 300., 600., 0.2),
        ]
        .iter()
        .map(|&(center, w, h, angle)| import::Path2 {
            layer: "C".into(),
            points: rectangle_points(center, w, h, angle),
            closed: true,
            curves: vec![],
            color: crate::plan_trace::source_dxf::Color::Aci(7),
        })
        .collect();
        app.append_dxf(import::Drawing {
            paths,
            unit_mm: 1.,
            ..Default::default()
        });
        let source = app.underlays[0].id;
        app.generator
            .data
            .dxf_template(Some(source), app.building.active);
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 3)
            .unwrap()
            .kind = NodeKind::Columns;
        let before = app.stiffnesses.entries.len();
        app.apply_generator().unwrap();
        assert_eq!(app.contours.len(), 3);
        assert_eq!(app.stiffnesses.entries.len(), before + 1);
        assert_eq!(app.stiffnesses.assignments[&app.contours[0].id], 3);
        assert_eq!(app.stiffnesses.assignments[&app.contours[1].id], 3);
        assert!((app.contours[1].column_angle - 0.4).abs() < 1e-6);
        let owned = app.generator.data.owned.clone();
        let count = app.stiffnesses.entries.len();
        app.apply_generator().unwrap();
        assert_eq!(app.generator.data.owned, owned);
        assert_eq!(app.stiffnesses.entries.len(), count);
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::new_project();
        restored
            .apply_project(
                serde_json::from_slice(&bytes).unwrap(),
                "recognized-columns.zip".into(),
            )
            .unwrap();
        restored.apply_generator().unwrap();
        assert_eq!(restored.contours.len(), 3);
        assert_eq!(restored.stiffnesses.entries.len(), count);
    }
    #[test]
    fn point_columns_use_properties_and_existing_reversed_sections_with_rotation() {
        let mut app = App::new_project();
        let mut point = Node::new(1, NodeKind::Point, [0.; 2]);
        point.value.xyz = [1200., 3000., 100.];
        let mut column = Node::new(2, NodeKind::Columns, [0.; 2]);
        column.target_floors.insert(app.building.active);
        column.width = 500.;
        column.depth = 200.;
        column.e = 9000.;
        app.generator.data.nodes = vec![point, column, Node::new(3, NodeKind::Output, [0.; 2])];
        app.generator.data.edges = vec![
            Edge {
                from: 1,
                to: 2,
                input: 0,
                output: 0,
            },
            Edge {
                from: 2,
                to: 3,
                input: 0,
                output: 0,
            },
        ];
        let section = app.stiffnesses.entries.get_mut(&3).unwrap();
        section.width_mm = 500.;
        section.material.thickness_mm = 200.;
        let before = app.stiffnesses.entries.len();
        app.apply_generator().unwrap();
        assert_eq!(app.contours.len(), 1);
        let c = &app.contours[0];
        assert_eq!(c.points, vec![[1200., 3000.]]);
        assert_eq!(app.stiffnesses.assignments[&c.id], 3);
        assert!(c.column_angle.abs() < 1e-7);
        assert_eq!(app.stiffnesses.entries.len(), before);
        assert_eq!(
            app.stiffnesses.resolved_entry(c.id).unwrap().material.e_mpa,
            9000.
        );
        assert_eq!(app.stiffnesses.entries[&3].material.e_mpa, 30000.);
        assert_eq!(c.placement.bottom.offset_mm, 100.);
    }
}
