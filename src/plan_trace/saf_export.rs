//! Physical source model -> SAF 2.0; does not depend on the FE mesh or visibility.
use super::*;
use crate::plan_trace::loads::{Direction, ForceUnits, LoadType};
#[path = "saf_xlsx.rs"]
mod xlsx;
use xlsx::{Cell, Table};

#[derive(Default)]
pub(super) struct State {
    prepared: Option<Prepared>,
    job: Option<mpsc::Receiver<Result<String, String>>>,
}
struct Prepared {
    tables: Vec<Table>,
    warnings: Vec<String>,
    summary: String,
    filename: String,
}
#[derive(Default)]
struct Book {
    sheets: BTreeMap<String, Table>,
    headers: BTreeMap<String, Vec<String>>,
    nodes: BTreeMap<[u64; 3], String>,
    warnings: BTreeMap<String, (usize, Vec<u64>)>,
    project: String,
}
impl Book {
    fn row(&mut self, sheet: &str, fields: Vec<(&str, Cell)>) {
        let headers = self.headers.entry(sheet.into()).or_default();
        let table = self.sheets.entry(sheet.into()).or_insert_with(|| Table {
            name: sheet.into(),
            rows: vec![vec![]],
        });
        for (key, _) in &fields {
            if !headers.iter().any(|h| h == key) {
                headers.push((*key).into());
                table.rows[0].push((*key).into());
                for row in table.rows.iter_mut().skip(1) {
                    row.push(Cell::Empty);
                }
            }
        }
        let mut row = vec![Cell::Empty; headers.len()];
        for (key, value) in fields {
            row[headers.iter().position(|h| h == key).unwrap()] = value;
        }
        table.rows.push(row);
    }
    fn info(&mut self, name: &str, fields: Vec<(&str, String)>) {
        self.sheets.insert(
            name.into(),
            Table {
                name: name.into(),
                rows: fields
                    .into_iter()
                    .map(|(k, v)| vec![k.into(), v.into()])
                    .collect(),
            },
        );
    }
    fn warn(&mut self, text: &str, id: u64) {
        let (count, examples) = self.warnings.entry(text.into()).or_default();
        *count += 1;
        if examples.len() < 6 {
            examples.push(id);
        }
    }
    fn guid(&self, key: &str) -> String {
        guid(&format!("{}:{key}", self.project))
    }
    fn node(&mut self, p: [f64; 3]) -> Result<String, String> {
        if p.iter().any(|x| !x.is_finite()) {
            return Err("SAF: некорректные координаты".into());
        }
        let key = p.map(|x| if x == 0. { 0 } else { x.to_bits() });
        if let Some(name) = self.nodes.get(&key) {
            return Ok(name.clone());
        }
        let name = format!("N{}", self.nodes.len() + 1);
        let id = self.guid(&format!("node:{key:?}"));
        self.row(
            "StructuralPointConnection",
            vec![
                ("Name", name.clone().into()),
                ("Coordinate X [m]", (p[0] / 1000.).into()),
                ("Coordinate Y [m]", (p[1] / 1000.).into()),
                ("Coordinate Z [m]", (p[2] / 1000.).into()),
                ("Id", id.into()),
            ],
        );
        self.nodes.insert(key, name.clone());
        Ok(name)
    }
    fn node_list(&mut self, points: &[[f64; 3]]) -> Result<String, String> {
        points
            .iter()
            .map(|&p| self.node(p))
            .collect::<Result<Vec<_>, _>>()
            .map(|v| v.join(";"))
    }
    fn surface(
        &mut self,
        name: &str,
        kind: &str,
        material: &str,
        thickness: f64,
        points: &[[f64; 3]],
        key: &str,
    ) -> Result<(), String> {
        let nodes = self.node_list(points)?;
        self.row(
            "StructuralSurfaceMember",
            vec![
                ("Name", name.into()),
                ("Type", kind.into()),
                ("Material", material.into()),
                ("Thickness type", "Constant".into()),
                ("Thickness [mm]", thickness.into()),
                (
                    "System plane at",
                    if kind == "Plate" { "Top" } else { "Centre" }.into(),
                ),
                ("Nodes", nodes.into()),
                ("Edges", lines(points.len()).into()),
                ("Shape", "Flat".into()),
                ("Behavior in analysis", "Isotropic".into()),
                ("Id", self.guid(key).into()),
            ],
        );
        Ok(())
    }
    fn hole(
        &mut self,
        name: &str,
        parent: &str,
        points: &[[f64; 3]],
        key: &str,
    ) -> Result<(), String> {
        let nodes = self.node_list(points)?;
        self.row(
            "StructuralSurfaceMemberOpening",
            vec![
                ("Name", name.into()),
                ("2D Member", parent.into()),
                ("Nodes", nodes.into()),
                ("Edges", lines(points.len()).into()),
                ("Id", self.guid(key).into()),
            ],
        );
        Ok(())
    }
    fn member(
        &mut self,
        name: &str,
        kind: &str,
        section: &str,
        points: [[f64; 3]; 2],
        angle: f64,
        key: &str,
    ) -> Result<(), String> {
        let a = self.node(points[0])?;
        let b = self.node(points[1])?;
        self.row(
            "StructuralCurveMember",
            vec![
                ("Name", name.into()),
                ("Type", kind.into()),
                ("Cross section", section.into()),
                ("Nodes", format!("{a};{b}").into()),
                ("Segments", "Line".into()),
                ("Begin node", a.into()),
                ("End node", b.into()),
                ("LCS Rotation [deg]", angle.to_degrees().into()),
                ("System line", "Centre".into()),
                ("Behaviour in analysis", "Standard".into()),
                ("Id", self.guid(key).into()),
            ],
        );
        Ok(())
    }
}
fn lines(n: usize) -> String {
    std::iter::repeat_n("Line", n).collect::<Vec<_>>().join(";")
}

/// Both SAPFIR readers infer heights from adjacent rows. The 2026 receiver
/// inserts every new storey at zero, shifting the first existing storey.
/// Creating the real zero storey last avoids that defect when its height
/// equals the receiver's hard-coded last-row height (3 m).
fn storey_order(levels: &[f64]) -> (Vec<usize>, bool) {
    let mut order: Vec<_> = (0..levels.len()).collect();
    order.sort_by(|&a, &b| levels[a].total_cmp(&levels[b]));
    let compatible =
        order.len() > 1 && levels[order[0]].abs() < 1e-6 && (levels[order[1]] - 3000.).abs() < 1e-6;
    if compatible {
        order.rotate_left(1);
    }
    (order, compatible)
}

/// SAF free surface actions have one boundary. A simple zone stays one zone;
/// cut through holes only, rather than exposing display triangles as loads.
pub(super) fn polygonal_load_parts(
    shape: mini_fem::geo::MultiPolygon<f64>,
) -> Result<Vec<mini_fem::geo::Polygon<f64>>, String> {
    use mini_fem::geo::{Area, BooleanOps, BoundingRect, Rect};
    let expected = shape.unsigned_area();
    let mut pending = shape.0;
    let mut output = Vec::new();
    while let Some(polygon) = pending.pop() {
        let Some(hole) = polygon.interiors().first() else {
            output.push(polygon);
            continue;
        };
        let bounds = polygon.bounding_rect().ok_or("Пустая область нагрузки")?;
        let opening = hole.bounding_rect().ok_or("Пустое отверстие нагрузки")?;
        let y = opening.min().y + (opening.max().y - opening.min().y) / 2.;
        if !(opening.min().y < y && y < opening.max().y) {
            return Err("Отверстие нагрузки слишком мало для разбиения области".into());
        }
        let clips = [
            Rect::new((bounds.min().x, bounds.min().y), (bounds.max().x, y)),
            Rect::new((bounds.min().x, y), (bounds.max().x, bounds.max().y)),
        ];
        let parts = clips
            .into_iter()
            .flat_map(|clip| polygon.intersection(&clip.to_polygon()).0)
            .filter(|part| part.unsigned_area() > 0.)
            .collect::<Vec<_>>();
        if parts.iter().map(|p| p.interiors().len()).sum::<usize>() >= polygon.interiors().len() {
            return Err("Не удалось разделить область нагрузки по отверстиям".into());
        }
        pending.extend(parts);
    }
    let actual: f64 = output.iter().map(|p| p.unsigned_area()).sum();
    if (actual - expected).abs() > 1e-8 * expected.max(1.) {
        return Err("При разделении области нагрузки изменилась её площадь".into());
    }
    Ok(output)
}
fn guid(key: &str) -> String {
    fn hash(s: &str, seed: u64) -> u64 {
        s.bytes()
            .fold(seed, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
    }
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&hash(key, 0xcbf29ce484222325).to_be_bytes());
    bytes[8..].copy_from_slice(&hash(key, 0x84222325cbf29ce4).to_be_bytes());
    bytes[6] = (bytes[6] & 15) | 0x80;
    bytes[8] = (bytes[8] & 63) | 0x80;
    let h = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}
fn named(c: &Contour) -> String {
    format!("{} [FEM {}]", c.display_name(), c.id)
}
fn same_polygon(a: &[[f64; 3]], b: &[[f64; 3]]) -> bool {
    a.len() == b.len()
        && (0..a.len()).any(|start| {
            [1isize, -1].into_iter().any(|dir| {
                a.iter().enumerate().all(|(i, p)| {
                    let q = b
                        [(start as isize + dir * i as isize).rem_euclid(b.len() as isize) as usize];
                    (0..3).all(|j| (p[j] - q[j]).abs() < 0.001)
                })
            })
        })
}
fn station(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    let d: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
    let l2 = d.iter().map(|v| v * v).sum::<f64>();
    if l2 < 1e-12 {
        return None;
    }
    let t = (0..3).map(|i| (p[i] - a[i]) * d[i]).sum::<f64>() / l2;
    ((-1e-9..=1. + 1e-9).contains(&t) && (0..3).all(|i| (p[i] - a[i] - t * d[i]).abs() < 0.001))
        .then(|| t.clamp(0., 1.))
}
fn bounds(points: &[[f64; 3]]) -> rstar::AABB<[f64; 3]> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in points {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i] - 0.001);
            hi[i] = hi[i].max(p[i] + 0.001);
        }
    }
    rstar::AABB::from_corners(lo, hi)
}
struct Surface {
    id: u64,
    name: String,
    points: Vec<[f64; 3]>,
}
struct Member {
    name: String,
    points: [[f64; 3]; 2],
}

fn prepare(app: &App) -> Result<Prepared, String> {
    let library = app.stiffnesses.for_variant(app.stiffness_variant);
    let mut book = Book {
        project: app.revit_identity.project_id().to_owned(),
        ..Default::default()
    };
    let title = app
        .project_path
        .as_ref()
        .and_then(|p| p.file_stem())
        .and_then(|p| p.to_str())
        .unwrap_or("Модель FEM")
        .trim_end_matches(".slab")
        .to_owned();
    book.info(
        "Project",
        vec![
            ("Name", title.clone()),
            (
                "Description",
                "RConcrete FEM: исходная физическая модель".into(),
            ),
            ("Id", book.guid("project")),
        ],
    );
    book.info("Model",vec![("Name",title.clone()),("Source application","RConcrete FEM".into()),("SAF Version","2.0.0".into()),("Global coordinate system","Z vertical".into()),("LCS of cross-section","ZYX".into()),("System of units","Metric".into()),("Description","Нагрузки расчётные, кН/м. Коэффициенты надёжности FEM — в дополнительных столбцах загружений. В САПФИР 2021 проверьте их вручную.".into()),("Id",book.guid("model"))]);
    let levels: Vec<_> = app.building.floors.iter().map(|f| f.elevation_mm).collect();
    let (floor_order, floor_compatibility) = storey_order(&levels);
    for index in floor_order {
        let f = &app.building.floors[index];
        book.row(
            "StructuralStorey",
            vec![
                ("Name", format!("{} [FEM {}]", f.name, f.id).into()),
                ("Height level [m]", (f.elevation_mm / 1000.).into()),
                ("Id", book.guid(&format!("floor:{}", f.id)).into()),
            ],
        );
    }
    let mut surfaces = Vec::new();
    let mut wall_names = BTreeMap::new();
    let mut members = Vec::new();
    let mut material_names: BTreeMap<String, String> = BTreeMap::new();
    let mut section_names: BTreeMap<String, String> = BTreeMap::new();
    let mut structures = 0;
    for c in app.contours.iter().filter(|c| {
        matches!(
            c.kind,
            Kind::Slab | Kind::Support | Kind::Column | Kind::Beam
        )
    }) {
        let entry = library
            .resolved_entry(c.id)
            .ok_or_else(|| format!("{}: не назначена жёсткость", named(c)))?;
        entry
            .material
            .validate()
            .map_err(|e| format!("{}: {e}", named(c)))?;
        let matkey = library
            .material_id(c.id)
            .map(|i| format!("material:{i}"))
            .unwrap_or_else(|| format!("section-material:{}", library.assignments[&c.id]));
        let material = if let Some(name) = material_names.get(&matkey) {
            name.clone()
        } else {
            let source = library
                .material_id(c.id)
                .and_then(|id| library.elastic.get(&id));
            let name = format!(
                "{} [{}]",
                source.map_or(entry.name.as_str(), |m| m.name.as_str()),
                matkey
            );
            let quality = source
                .and_then(|m| m.concrete)
                .map(|db| {
                    crate::plan_trace::reinforcement::CONCRETE[db
                        .class
                        .min(crate::plan_trace::reinforcement::CONCRETE.len() - 1)]
                    .0
                })
                .unwrap_or("");
            book.row(
                "StructuralMaterial",
                vec![
                    ("Name", name.clone().into()),
                    (
                        "Type",
                        if quality.is_empty() {
                            "Other"
                        } else {
                            "Concrete"
                        }
                        .into(),
                    ),
                    ("Quality", quality.into()),
                    (
                        "Unit mass [kg/m3]",
                        (entry
                            .material
                            .weight
                            .in_units(ForceUnits::TonForce, app.gravity)
                            * 1000.)
                            .into(),
                    ),
                    ("E modulus [MPa]", entry.material.e_mpa.into()),
                    (
                        "G modulus [MPa]",
                        (entry.material.e_mpa / (2. * (1. + entry.material.nu))).into(),
                    ),
                    ("Poisson coefficient", entry.material.nu.into()),
                    ("Id", book.guid(&matkey).into()),
                ],
            );
            material_names.insert(matkey.clone(), name.clone());
            name
        };
        if c.placement.rigid_yz_mm != [0.; 2]
            || c.placement.slab_rigid_z_mm != 0.
            || c.placement.wall_rigid_zones
        {
            book.warn(
                "Автоматические АЖТ и эксцентриситеты сечений требуют проверки в САПФИР",
                c.id,
            );
        }
        if !c.curves.is_empty() {
            book.warn("Криволинейные границы переданы отрезками", c.id);
        }
        let z = app.source_heights(c);
        match c.kind {
            Kind::Slab => {
                let path = c.mesh_boundary(app.mesh_size.max(1.))?;
                model::valid(&path)?;
                let points = path.iter().map(|p| [p[0], p[1], z[0]]).collect::<Vec<_>>();
                let name = named(c);
                book.surface(
                    &name,
                    "Plate",
                    &material,
                    entry.material.thickness_mm,
                    &points,
                    &format!("slab:{}", c.id),
                )?;
                surfaces.push(Surface {
                    id: c.id,
                    name,
                    points,
                });
                structures += 1;
            }
            Kind::Support => {
                if z.len() != 2 || z[1] <= z[0] {
                    return Err(format!("Стена {}: некорректная высота", c.id));
                }
                let p = c.mesh_boundary(app.mesh_size.max(1.))?;
                let count = if c.closed() {
                    p.len()
                } else {
                    p.len().saturating_sub(1)
                };
                for i in 0..count {
                    let [a, b] = [p[i], p[(i + 1) % p.len()]];
                    let points = [
                        [a[0], a[1], z[0]],
                        [b[0], b[1], z[0]],
                        [b[0], b[1], z[1]],
                        [a[0], a[1], z[1]],
                    ];
                    let name = format!("{} · {}", named(c), i + 1);
                    book.surface(
                        &name,
                        "Wall",
                        &material,
                        entry.material.thickness_mm,
                        &points,
                        &format!("wall:{}:{i}", c.id),
                    )?;
                    wall_names.insert((c.id, i), name);
                    structures += 1;
                }
            }
            Kind::Beam | Kind::Column => {
                if entry.width_mm <= 0. || !entry.width_mm.is_finite() {
                    return Err(format!("{}: некорректное сечение", named(c)));
                }
                let skey = format!("{}:{}", library.assignments[&c.id], matkey);
                let section = if let Some(name) = section_names.get(&skey) {
                    name.clone()
                } else {
                    let name = format!("{} [{}]", entry.name, skey);
                    book.row(
                        "StructuralCrossSection",
                        vec![
                            ("Name", name.clone().into()),
                            ("Material", material.into()),
                            ("Cross-section Type", "Parametric".into()),
                            ("Shape", "Rectangle".into()),
                            (
                                "Parameters [mm]",
                                format!("{};{}", entry.material.thickness_mm, entry.width_mm)
                                    .into(),
                            ),
                            ("Id", book.guid(&format!("section:{skey}")).into()),
                        ],
                    );
                    section_names.insert(skey, name.clone());
                    name
                };
                let path = if c.kind == Kind::Column {
                    if c.points.len() != 1 || z.len() != 2 || z[1] <= z[0] {
                        return Err(format!("Колонна {}: некорректная ось", c.id));
                    }
                    vec![
                        [c.points[0][0], c.points[0][1], z[0]],
                        [c.points[0][0], c.points[0][1], z[1]],
                    ]
                } else {
                    app.source_beam_path(c)
                };
                if path.len() < 2 {
                    return Err(format!("Балка {}: отсутствует ось", c.id));
                }
                for (i, p) in path.windows(2).enumerate() {
                    if p[0] == p[1] {
                        return Err(format!("Стержень {}: нулевой участок", c.id));
                    }
                    let name = format!("{} · {}", named(c), i + 1);
                    book.member(
                        &name,
                        if c.kind == Kind::Column {
                            "Column"
                        } else {
                            "Beam"
                        },
                        &section,
                        [p[0], p[1]],
                        c.column_angle,
                        &format!("member:{}:{i}", c.id),
                    )?;
                    if c.kind == Kind::Beam {
                        members.push(Member {
                            name,
                            points: [p[0], p[1]],
                        });
                    }
                    structures += 1;
                }
            }
            _ => unreachable!(),
        }
    }
    let mut openings = 0;
    for c in &app.contours {
        match c.kind {
            Kind::Hole if !c.placement.ignore_opening && c.placement.cut_source.is_none() => {
                if let Some(surface)=surfaces.iter().find(|s|Some(s.id)==c.parent) {
                    let path=c.mesh_boundary(app.mesh_size.max(1.))?;
                    let points=path.iter().map(|p|[p[0],p[1],surface.points[0][2]]).collect::<Vec<_>>();
                    book.hole(&named(c),&surface.name,&points,&format!("hole:{}",c.id))?;openings+=1;
                }else{book.warn("Не передано отверстие без экспортируемой родительской плиты",c.id);}
            }
            Kind::WallOpening => {
                let parent=app.contours.iter().find(|p|Some(p.id)==c.parent&&p.kind==Kind::Support).ok_or_else(||format!("Отверстие {}: нет родительской стены",c.id))?;
                if !parent.curves.is_empty(){book.warn("Не передано отверстие криволинейной стены",c.id);continue;}
                let z=app.source_heights(parent);
                let resolved=crate::plan_trace::wall_openings::resolve(c,parent,[z[0],z[1]])?;
                let name=wall_names.get(&(parent.id,resolved.segment_index)).ok_or("SAF: не найдена грань стены для отверстия")?;
                book.hole(&named(c),name,&resolved.rectangle_xyz,&format!("wall-hole:{}",c.id))?;openings+=1;
            }
            Kind::PointRestraint => {
                for (i,p) in c.points.iter().enumerate(){
                    let node=book.node([p[0],p[1],app.source_heights(c)[0]])?;
                    let mut fields=vec![("Name",format!("{} · {}",named(c),i+1).into()),("Type","Custom".into()),("Node",node.into())];
                    for (k,name) in ["ux","uy","uz","fix","fiy","fiz"].into_iter().enumerate(){fields.push((name,if c.restraint_mask&(1<<k)!=0{"Rigid"}else{"Free"}.into()));}
                    fields.push(("Id",book.guid(&format!("restraint:{}:{i}",c.id)).into()));book.row("StructuralPointSupport",fields);
                }
                book.warn("Точечные опоры записаны в SAF, но импортёр САПФИР 2021 их пропускает",c.id);
            }
            Kind::Restraint|Kind::RigidLink|Kind::Foundation => book.warn("Не переданы линейные опоры, АЖТ или параметры основания; задайте их в принимающей программе",c.id),
            _=>{},
        }
    }
    let cases = app
        .load_cases
        .iter()
        .map(|c| (c.id, format!("{} [FEM {}]", c.name, c.id)))
        .collect::<BTreeMap<_, _>>();
    for c in &app.load_cases {
        let permanent = matches!(c.kind, LoadType::Permanent | LoadType::SelfWeight);
        let group = format!("LG{}", c.id);
        book.row(
            "StructuralLoadGroup",
            vec![
                ("Name", group.clone().into()),
                (
                    "Load group type",
                    if permanent { "Permanent" } else { "Variable" }.into(),
                ),
                ("Relation", "Standard".into()),
                ("Id", book.guid(&format!("group:{}", c.id)).into()),
            ],
        );
        book.row(
            "StructuralLoadCase",
            vec![
                ("Name", cases[&c.id].clone().into()),
                (
                    "Description",
                    "Расчётные нагрузки FEM. Проверьте коэффициент надёжности в САПФИР.".into(),
                ),
                (
                    "Action type",
                    if permanent { "Permanent" } else { "Variable" }.into(),
                ),
                ("Load group", group.into()),
                (
                    "Load type",
                    if c.kind == LoadType::SelfWeight {
                        "Self weight"
                    } else if permanent {
                        "Others"
                    } else {
                        "Static"
                    }
                    .into(),
                ),
                (
                    "Duration",
                    if c.kind == LoadType::LongTerm {
                        "Long"
                    } else {
                        "Short"
                    }
                    .into(),
                ),
                ("FEM gamma_f", c.gamma_f.into()),
                ("FEM gamma_l", c.gamma_l.into()),
                ("Id", book.guid(&format!("case:{}", c.id)).into()),
            ],
        );
        if c.kind == LoadType::SelfWeight {
            book.warn("Собственный вес задан типом загружения SAF: проверьте g, коэффициенты и состав элементов в САПФИР",c.id);
        }
    }
    for c in &app.combinations {
        let weights = c.weights(
            &app.load_cases,
            crate::plan_trace::load_combinations::Variant::Design,
        )?;
        // SAF combination columns are dynamic; use owned names until row() consumes them.
        let mut row: Vec<(String, Cell)> = vec![
            (
                "Name".to_owned(),
                format!("{} [FEM {}]", c.display_name(), c.id).into(),
            ),
            ("Category".into(), "ULS (Ultimate Limit State)".into()),
            (
                "Id".into(),
                book.guid(&format!("combination:{}", c.id)).into(),
            ),
        ];
        for (i, (id, w)) in weights.into_iter().enumerate() {
            row.extend([
                (format!("Load Factor {}", i + 1), w.into()),
                (format!("Multiplier {}", i + 1), 1f64.into()),
                (
                    format!("Load Case name {}", i + 1),
                    cases[&id].clone().into(),
                ),
            ]);
        }
        book.row(
            "StructuralLoadCombination",
            row.iter().map(|(k, v)| (k.as_str(), v.clone())).collect(),
        );
    }
    let mut loads = 0;
    let mut free_loads = 0;
    let member_index = rstar::RTree::bulk_load(
        members
            .iter()
            .enumerate()
            .map(|(i, m)| {
                rstar::primitives::GeomWithData::new(
                    rstar::primitives::Line::new(m.points[0], m.points[1]),
                    i,
                )
            })
            .collect(),
    );
    let surface_index = rstar::RTree::bulk_load(
        surfaces
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let b = bounds(&s.points);
                rstar::primitives::GeomWithData::new(
                    rstar::primitives::Line::new(b.lower(), b.upper()),
                    i,
                )
            })
            .collect(),
    );
    let mut load_holes: BTreeMap<u64, Vec<&Contour>> = BTreeMap::new();
    for h in app.contours.iter().filter(|c| c.kind == Kind::LoadHole) {
        if let Some(id) = h.parent {
            load_holes.entry(id).or_default().push(h);
        }
    }
    for c in app
        .contours
        .iter()
        .filter(|c| matches!(c.kind, Kind::LoadPoint | Kind::LoadLine | Kind::LoadArea))
    {
        let data = c
            .load
            .as_ref()
            .ok_or_else(|| format!("Нагрузка {}: нет параметров", c.id))?;
        let case = cases
            .get(&data.case_id)
            .ok_or_else(|| format!("Нагрузка {}: нет загружения {}", c.id, data.case_id))?;
        let value = data.magnitude.in_units(ForceUnits::KiloNewton, app.gravity);
        if !value.is_finite() {
            return Err(format!("Нагрузка {}: некорректная величина", c.id));
        }
        let z = app.source_heights(c)[0];
        if data.moment && c.kind != Kind::LoadPoint {
            return Err(format!(
                "Нагрузка {}: поддерживается только сосредоточенный момент",
                c.id
            ));
        }
        match c.kind {
            Kind::LoadPoint => {
                if data.direction == Direction::NormalXoy {
                    return Err(format!(
                        "Нагрузка {}: n(XOY) доступно только для линии",
                        c.id
                    ));
                }
                for (i, p) in c.points.iter().enumerate() {
                    let node = book.node([p[0], p[1], z])?;
                    let magnitude = if data.moment {
                        value
                    } else {
                        data.direction.force(value)[data.direction.index()]
                    };
                    let mut row = vec![
                        ("Name", format!("{} · {}", named(c), i + 1).into()),
                        ("Type", "Standard".into()),
                        ("Direction", data.direction.label(data.moment).into()),
                        ("Force action", "In node".into()),
                        ("Reference node", node.into()),
                        ("Load case", case.clone().into()),
                        ("Coordinate system", "Global".into()),
                        ("Id", book.guid(&format!("load:{}:{i}", c.id)).into()),
                    ];
                    row.push((
                        if data.moment {
                            "Value [kNm]"
                        } else {
                            "Value [kN]"
                        },
                        magnitude.into(),
                    ));
                    book.row(
                        if data.moment {
                            "StructuralPointMoment"
                        } else {
                            "StructuralPointAction"
                        },
                        row,
                    );
                    loads += 1;
                }
            }
            Kind::LoadLine => {
                let path = c.mesh_boundary(app.mesh_size.max(1.))?;
                let count = if c.closed() {
                    path.len()
                } else {
                    path.len().saturating_sub(1)
                };
                for i in 0..count {
                    let [a, b] = [path[i], path[(i + 1) % path.len()]];
                    let xyz = [[a[0], a[1], z], [b[0], b[1], z]];
                    let force = data.direction.line_force(value, a, b);
                    let candidates = member_index
                        .locate_in_envelope_intersecting(&bounds(&xyz))
                        .filter_map(|item| {
                            let m = &members[item.data];
                            Some((
                                m,
                                station(xyz[0], m.points[0], m.points[1])?,
                                station(xyz[1], m.points[0], m.points[1])?,
                            ))
                        })
                        .collect::<Vec<_>>();
                    for (axis, v) in force.into_iter().enumerate().filter(|(_, v)| *v != 0.) {
                        let name = format!("{} · {} {}", named(c), i + 1, ["X", "Y", "Z"][axis]);
                        let mut row = vec![
                            ("Name", name.into()),
                            ("Type", "Standard".into()),
                            ("Distribution", "Uniform".into()),
                            ("Direction", ["X", "Y", "Z"][axis].into()),
                            ("Value 1 [kN/m]", v.into()),
                            ("Value 2 [kN/m]", v.into()),
                            ("Load case", case.clone().into()),
                            ("Coordinate system", "Global".into()),
                            ("Location", "Length".into()),
                            (
                                "Id",
                                book.guid(&format!("line-load:{}:{i}:{axis}", c.id)).into(),
                            ),
                        ];
                        if let Some((m, _, _)) = candidates.first().filter(|(_, t0, t1)| {
                            candidates.len() == 1 && t0.min(*t1) < 1e-9 && t0.max(*t1) > 1. - 1e-9
                        }) {
                            row.extend([
                                ("Force action", "On beam".into()),
                                ("Member", m.name.clone().into()),
                                ("Coordinate definition", "Relative".into()),
                                ("Origin", "From start".into()),
                                // 2021 calls CutLine with these optional offsets
                                // even for Full. Leave offsets absent for full loads.
                                ("Extent", "Full".into()),
                            ]);
                            book.row("StructuralCurveAction", row);
                        } else {
                            row.extend([
                                (
                                    "Coordinate X [m]",
                                    format!("{};{}", a[0] / 1000., b[0] / 1000.).into(),
                                ),
                                (
                                    "Coordinate Y [m]",
                                    format!("{};{}", a[1] / 1000., b[1] / 1000.).into(),
                                ),
                                (
                                    "Coordinate Z [m]",
                                    format!("{};{}", z / 1000., z / 1000.).into(),
                                ),
                                ("Segments", "Line".into()),
                            ]);
                            book.row("StructuralCurveActionFree", row);
                            free_loads += 1;
                            book.warn("Свободная линейная нагрузка: в установленном САПФИР 2021 R2.3 подтверждена ошибка импорта; полный перенос не гарантирован",c.id);
                        }
                        loads += 1;
                    }
                }
            }
            Kind::LoadArea => {
                if data.direction == Direction::NormalXoy || data.moment {
                    return Err(format!(
                        "Нагрузка {}: неподдерживаемое направление/тип",
                        c.id
                    ));
                }
                let direction = data.direction.label(false);
                let value = data.direction.force(value)[data.direction.index()];
                let path = c.mesh_boundary(app.mesh_size.max(1.))?;
                model::valid(&path)?;
                let xyz = path.iter().map(|p| [p[0], p[1], z]).collect::<Vec<_>>();
                let has_holes = load_holes.contains_key(&c.id);
                let candidates = surface_index
                    .locate_in_envelope_intersecting(&bounds(&xyz))
                    .map(|item| &surfaces[item.data])
                    .filter(|s| same_polygon(&s.points, &xyz))
                    .collect::<Vec<_>>();
                if let [s] = candidates.as_slice() {
                    if !has_holes {
                        book.row(
                            "StructuralSurfaceAction",
                            vec![
                                ("Name", named(c).into()),
                                ("Direction", direction.into()),
                                ("Type", "Standard".into()),
                                ("Force action", "On 2D member".into()),
                                ("Value [kN/m2]", value.into()),
                                ("2D Member", s.name.clone().into()),
                                ("Load case", case.clone().into()),
                                ("Coordinate system", "Global".into()),
                                ("Location", "Length".into()),
                                ("Id", book.guid(&format!("area-load:{}", c.id)).into()),
                            ],
                        );
                        loads += 1;
                        continue;
                    }
                }
                use mini_fem::geo::{BooleanOps, LineString, MultiPolygon, Polygon};
                let polygon = |path: &[Point]| {
                    Polygon::new(
                        LineString::from(
                            path.iter()
                                .chain(path.first())
                                .map(|p| (p[0], p[1]))
                                .collect::<Vec<_>>(),
                        ),
                        vec![],
                    )
                };
                let mut shape = MultiPolygon(vec![polygon(&path)]);
                for h in load_holes.get(&c.id).into_iter().flatten() {
                    let p = h.mesh_boundary(app.mesh_size.max(1.))?;
                    model::valid(&p)?;
                    shape = shape.difference(&polygon(&p));
                }
                let parts = polygonal_load_parts(shape)?;
                let count = parts.len();
                for (part, polygon) in parts.into_iter().enumerate() {
                    use mini_fem::geo::Area;
                    let mut p = polygon
                        .exterior()
                        .0
                        .iter()
                        .take(polygon.exterior().0.len().saturating_sub(1))
                        .map(|p| [p.x / 1000., p.y / 1000.])
                        .collect::<Vec<_>>();
                    if polygon.signed_area() < 0. {
                        p.reverse();
                    }
                    book.row(
                        "StructuralSurfaceActionFree",
                        vec![
                            (
                                "Name",
                                if count == 1 {
                                    named(c)
                                } else {
                                    format!("{} · {}", named(c), part + 1)
                                }
                                .into(),
                            ),
                            ("Direction", direction.into()),
                            ("Type", "Standard".into()),
                            ("Distribution", "Uniform".into()),
                            ("q [kN/m2]", value.into()),
                            ("Load case", case.clone().into()),
                            (
                                "Coordinate X [m]",
                                p.iter()
                                    .chain(p.first())
                                    .map(|v| v[0].to_string())
                                    .collect::<Vec<_>>()
                                    .join(";")
                                    .into(),
                            ),
                            (
                                "Coordinate Y [m]",
                                p.iter()
                                    .chain(p.first())
                                    .map(|v| v[1].to_string())
                                    .collect::<Vec<_>>()
                                    .join(";")
                                    .into(),
                            ),
                            (
                                "Coordinate Z [m]",
                                std::iter::repeat_n((z / 1000.).to_string(), p.len() + 1)
                                    .collect::<Vec<_>>()
                                    .join(";")
                                    .into(),
                            ),
                            ("Edges", lines(p.len()).into()),
                            ("Coordinate system", "Global".into()),
                            ("Location", "Length".into()),
                            (
                                "Id",
                                book.guid(&format!("free-area:{}:{part}", c.id)).into(),
                            ),
                        ],
                    );
                    loads += 1;
                    free_loads += 1;
                }
                book.warn("Свободная площадная нагрузка: в установленном САПФИР 2021 R2.3 подтверждена ошибка импорта; отверстия сохранены разбиением области",c.id);
            }
            _ => unreachable!(),
        }
    }
    if structures == 0 && loads == 0 {
        return Err("Нет элементов или нагрузок для экспорта SAF".into());
    }
    let mut warnings: Vec<String> = book
        .warnings
        .into_iter()
        .map(|(text, (count, ids))| {
            format!(
                "{text}. Объектов/участков: {count}; ID: {}",
                ids.iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .collect();
    if app.building.floors.len() > 1 && !floor_compatibility {
        warnings.push("САПФИР 2026: приёмник может неправильно создать этажи. Проверенный обход применим при нижней отметке 0 и высоте нижнего этажа 3 м; здесь исходные отметки сохранены без подмены. Проверьте распределение по этажам после импорта.".into());
    }
    if (app.gravity - 9.80665).abs() > 1e-6
        && app
            .contours
            .iter()
            .filter_map(|c| c.load.as_ref())
            .any(|load| load.magnitude.units == ForceUnits::TonForce)
    {
        warnings.push(format!("Пересчёт единиц: в этом проекте 1 тс = {} кН (g проекта). SAF сохраняет силу в кН; САПФИР показывает тс с коэффициентом около 9,80665 кН/тс, поэтому числа в тс могут отличаться. Для одинакового пересчёта задайте в FEM g=9,80665 перед расчётом и экспортом.", app.gravity));
    }
    Ok(Prepared{tables:book.sheets.into_values().collect(),warnings,summary:format!("Элементов: {structures} · отверстий: {openings} · материалов: {}\nЗагружений: {} · сочетаний: {} · записей нагрузок: {loads}\nСвободных нагрузок: {free_loads}",material_names.len(),app.load_cases.len(),app.combinations.len()),filename:format!("{title}.saf.xlsx")})
}

impl App {
    pub(super) fn saf_export_controls(&mut self, ui: &mut egui::Ui) {
        if ui.add_enabled(self.saf_export.job.is_none(),egui::Button::new("Экспорт SAF *.XLSX")).on_hover_text("Исходные элементы, материалы, загружения, сочетания и нагрузки. Триангуляция не требуется.").clicked(){
                match prepare(self){Ok(p)=>{self.saf_export.prepared=Some(p);},Err(e)=>self.status=format!("SAF: {e}")}
            }
        if self.saf_export.job.is_some() {
            ui.spinner();
            ui.label("Сохранение SAF…");
        }
    }
    pub(super) fn saf_export_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.saf_export.job {
            match rx.try_recv() {
                Ok(r) => {
                    self.status = r.unwrap_or_else(|e| format!("SAF: {e}"));
                    self.saf_export.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "SAF: задача экспорта прервана".into();
                    self.saf_export.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
            }
        }
        let Some(p) = &self.saf_export.prepared else {
            return;
        };
        let mut open = true;
        let mut save = false;
        egui::Window::new("Экспорт SAF 2.0").order(egui::Order::Foreground).open(&mut open).resizable(true).default_width(620.).show(ctx,|ui|{
            ui.label("Вся исходная модель, включая скрытые элементы. Единицы: м, мм, кН, кН·м, МПа, кг/м³.");ui.label(&p.summary);
            ui.separator();
            ui.label("САПФИР 2021: проверьте коэффициенты надёжности загружений. FEM передаёт расчётные нагрузки, а САПФИР может дополнительно умножить их на свои коэффициенты.");
            ui.label("Классы материалов, параметры конструирования и результаты расчёта автоматически не назначаются. Переданы упругие характеристики и плотность; класс записан справочно.");
            egui::ScrollArea::vertical().max_height(260.).show(ui,|ui|{for w in &p.warnings{ui.colored_label(egui::Color32::YELLOW,w);}});
            ui.separator();save=ui.button("Сохранить SAF").clicked();
        });
        if !open {
            self.saf_export.prepared = None;
            return;
        }
        if save {
            #[cfg(target_arch = "wasm32")]
            use crate::plan_trace::platform::dialog as rfd;
            let Some(path) = rfd::FileDialog::new()
                .add_filter("SAF", &["xlsx"])
                .set_file_name(&p.filename)
                .save_file()
            else {
                return;
            };
            let p = self.saf_export.prepared.take().unwrap();
            let (tx, rx) = mpsc::channel();
            self.saf_export.job = Some(rx);
            let ctx = ctx.clone();
            self.status = "Подготовка SAF…".into();
            crate::plan_trace::platform::spawn(move || {
                let result = xlsx::encode(&p.tables)
                    .and_then(|bytes| {
                        crate::plan_trace::platform::write(&path, bytes).map_err(|e| e.to_string())
                    })
                    .map(|_| {
                        format!(
                            "SAF сохранён: {}. Замечаний: {}",
                            path.display(),
                            p.warnings.len()
                        )
                    });
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    fn fixture() -> App {
        let mut app = App::default();
        app.gravity = 9.81;
        app.contours=serde_json::from_value(serde_json::json!([
            {"id":1,"kind":"Slab","points":[[0,0],[6000,0],[6000,4000],[0,4000]],"parent":null,"support_open":false,"load":null,"refinement":null,"curves":[]},
            {"id":2,"kind":"Support","points":[[0,0],[6000,0]],"parent":null,"support_open":true,"load":null,"refinement":null,"curves":[]},
            {"id":3,"kind":"Beam","points":[[0,4000],[6000,4000]],"parent":null,"support_open":true,"load":null,"refinement":null,"curves":[]},
            {"id":4,"kind":"Hole","points":[[1000,1000],[2000,1000],[2000,2000],[1000,2000]],"parent":1,"support_open":false,"load":null,"refinement":null,"curves":[]}
        ])).unwrap();
        app.next_id = 5;
        app.sync_building_objects();
        app.sync_stiffness_sources();
        app
    }
    fn add_load(app: &mut App, kind: Kind, direction: Direction, moment: bool, points: Vec<Point>) {
        let mut c = app.contours[0].clone();
        c.id = app.next_id;
        app.next_id += 1;
        c.kind = kind;
        c.parent = None;
        c.points = points;
        c.load = Some(crate::plan_trace::loads::LoadData {
            direction,
            moment,
            additive: false,
            name: "Проверка & <сила>".into(),
            mesh_constraint: false,
            case_id: app.load_cases[0].id,
            magnitude: crate::plan_trace::loads::Magnitude {
                value: 2.,
                units: ForceUnits::TonForce,
            },
            closed: kind == Kind::LoadArea,
        });
        app.contours.push(c);
    }
    fn table<'a>(p: &'a Prepared, name: &str) -> &'a Table {
        p.tables.iter().find(|t| t.name == name).unwrap()
    }
    fn number(t: &Table, row: usize, key: &str) -> f64 {
        let index = t.rows[0]
            .iter()
            .position(|c| *c == Cell::Text(key.into()))
            .unwrap();
        match t.rows[row][index] {
            Cell::Number(n) => n,
            _ => panic!("not numeric {key}"),
        }
    }
    #[test]
    fn saf_directional_forces_and_moments_preserve_units_signs_and_cases() {
        let mut app = fixture();
        for direction in [Direction::X, Direction::Y, Direction::Z] {
            add_load(
                &mut app,
                Kind::LoadPoint,
                direction,
                false,
                vec![[100., 100.]],
            );
            add_load(
                &mut app,
                Kind::LoadPoint,
                direction,
                true,
                vec![[200., 200.]],
            );
        }
        app.load_cases[0].name = "Полы & ветер".into();
        let out = prepare(&app).unwrap();
        let forces = table(&out, "StructuralPointAction");
        let moments = table(&out, "StructuralPointMoment");
        for i in 1..=3 {
            assert!(
                (number(forces, i, "Value [kN]") - if i == 3 { -19.62 } else { 19.62 }).abs()
                    < 1e-10
            );
            assert!((number(moments, i, "Value [kNm]") - 19.62).abs() < 1e-10);
        }
        assert_eq!(table(&out, "StructuralLoadCombination").rows.len(), 2);
        assert_eq!(table(&out, "StructuralSurfaceMemberOpening").rows.len(), 2);
        let bytes = xlsx::encode(&out.tables).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut text = String::new();
        zip.by_name("xl/sharedStrings.xml")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert!(text.contains("Полы &amp; ветер"));
        assert!(!text.contains("Полы & ветер"));
        text.clear();
        zip.by_name("xl/worksheets/sheet1.xml")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert!(text.contains("<dimension ref=\"A1:"));
        assert!(text.contains("t=\"s\""));
        for (part, required) in [
            ("xl/styles.xml", "<cellXfs count=\"1\">"),
            ("xl/_rels/workbook.xml.rels", "Target=\"styles.xml\""),
            ("[Content_Types].xml", "PartName=\"/xl/styles.xml\""),
        ] {
            text.clear();
            zip.by_name(part)
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            assert!(
                text.contains(required),
                "Missing default style declaration in {part}"
            );
        }
        if let Some(path) = std::env::var_os("MINI_FEM_SAF_TEST_OUTPUT") {
            std::fs::write(path, xlsx::encode(&out.tables).unwrap()).unwrap();
        }
    }
    #[test]
    fn saf_line_binding_and_normal_decomposition_do_not_change_resultants() {
        let mut app = fixture();
        add_load(
            &mut app,
            Kind::LoadLine,
            Direction::Z,
            false,
            vec![[0., 4000.], [6000., 4000.]],
        );
        add_load(
            &mut app,
            Kind::LoadLine,
            Direction::NormalXoy,
            false,
            vec![[1000., 1000.], [4000., 5000.]],
        );
        let out = prepare(&app).unwrap();
        assert_eq!(table(&out, "StructuralCurveAction").rows.len(), 2);
        assert!(
            (number(table(&out, "StructuralCurveAction"), 1, "Value 1 [kN/m]") + 19.62).abs()
                < 1e-10
        );
        let free = table(&out, "StructuralCurveActionFree");
        assert_eq!(free.rows.len(), 3);
        assert!((number(free, 1, "Value 1 [kN/m]") + 19.62 * 0.8).abs() < 1e-10);
        assert!((number(free, 2, "Value 1 [kN/m]") - 19.62 * 0.6).abs() < 1e-10);
        assert!(out
            .warnings
            .iter()
            .any(|w| w.contains("Свободная линейная")));
    }
    #[test]
    fn saf_area_holes_keep_net_area_and_centroid_and_report_legacy_limits() {
        let mut app = fixture();
        add_load(
            &mut app,
            Kind::LoadArea,
            Direction::Z,
            false,
            vec![[0., 0.], [4000., 0.], [4000., 4000.], [0., 4000.]],
        );
        let load = app.contours.last().unwrap().id;
        let mut hole = app.contours.iter().find(|c| c.id == 4).unwrap().clone();
        hole.id = app.next_id;
        hole.kind = Kind::LoadHole;
        hole.parent = Some(load);
        app.contours.push(hole);
        let out = prepare(&app).unwrap();
        let t = table(&out, "StructuralSurfaceActionFree");
        let idx = |name: &str| {
            t.rows[0]
                .iter()
                .position(|c| *c == Cell::Text(name.into()))
                .unwrap()
        };
        let parse = |row: &Vec<Cell>, name: &str| match &row[idx(name)] {
            Cell::Text(s) => s
                .split(';')
                .map(|v| v.parse::<f64>().unwrap())
                .collect::<Vec<_>>(),
            _ => panic!(),
        };
        let (mut area, mut mx, mut my) = (0., 0., 0.);
        for row in t.rows.iter().skip(1) {
            let x = parse(row, "Coordinate X [m]");
            let y = parse(row, "Coordinate Y [m]");
            let z = parse(row, "Coordinate Z [m]");
            assert!(x.len() >= 4);
            assert_eq!(x.len(), y.len());
            assert_eq!(x.len(), z.len());
            let last = x.len() - 1;
            assert_eq!((x[0], y[0], z[0]), (x[last], y[last], z[last]));
            assert_eq!(row[idx("Edges")], Cell::Text(lines(last)));
            for i in 0..last {
                let cross = x[i] * y[i + 1] - x[i + 1] * y[i];
                area += cross / 2.;
                mx += (x[i] + x[i + 1]) * cross / 6.;
                my += (y[i] + y[i + 1]) * cross / 6.;
            }
        }
        assert!((area - 15.).abs() < 1e-10);
        assert!((mx - 30.5).abs() < 1e-10);
        assert!((my - 30.5).abs() < 1e-10);
        assert_eq!(
            t.rows.len(),
            3,
            "A rectangular hole needs two polygonal zones, not triangles"
        );
        assert!(out
            .warnings
            .iter()
            .any(|s| s.contains("Свободная площадная")));
    }
    #[test]
    fn saf_simple_concave_zone_stays_one_polygon_and_preserves_force_units() {
        let mut app = fixture();
        app.gravity = 10.;
        add_load(
            &mut app,
            Kind::LoadArea,
            Direction::Z,
            false,
            vec![
                [500., 500.],
                [5500., 500.],
                [5500., 3500.],
                [3000., 2000.],
                [500., 3500.],
            ],
        );
        app.contours
            .last_mut()
            .unwrap()
            .load
            .as_mut()
            .unwrap()
            .magnitude
            .value = 0.24;
        let out = prepare(&app).unwrap();
        let table = table(&out, "StructuralSurfaceActionFree");
        assert_eq!(table.rows.len(), 2);
        assert!((number(table, 1, "q [kN/m2]") + 2.4).abs() < 1e-12);
        let idx = table.rows[0]
            .iter()
            .position(|c| *c == Cell::Text("Edges".into()))
            .unwrap();
        assert_eq!(table.rows[1][idx], Cell::Text(lines(5)));
        assert!(out.warnings.iter().any(|w| w.contains("9,80665")));
    }
    #[test]
    fn saf_ids_are_stable_and_invalid_numbers_are_rejected() {
        let app = fixture();
        let first = prepare(&app).unwrap();
        let second = prepare(&app).unwrap();
        assert_eq!(
            table(&first, "StructuralPointConnection").rows,
            table(&second, "StructuralPointConnection").rows
        );
        assert_ne!(guid("one"), guid("two"));
        assert_eq!(guid("one").len(), 36);
        assert!(xlsx::encode(&[Table {
            name: "Bad".into(),
            rows: vec![vec![Cell::Number(f64::NAN)]]
        }])
        .is_err());
    }
    #[test]
    fn saf_storey_order_uses_only_verified_receiver_workaround() {
        assert_eq!(
            storey_order(&[0., 3000., 6000., 9000.]),
            (vec![1, 2, 3, 0], true)
        );
        assert_eq!(storey_order(&[7000., 0., 3000.]), (vec![2, 0, 1], true));
        assert_eq!(storey_order(&[0., 2000., 6000.]), (vec![0, 1, 2], false));
        assert_eq!(storey_order(&[-3000., 0., 3000.]), (vec![0, 1, 2], false));
    }
    #[test]
    #[ignore = "requires MINI_FEM_SAF_INPUT"]
    fn opt_in_saf_actual_project() {
        let input = std::env::var_os("MINI_FEM_SAF_INPUT").expect("set MINI_FEM_SAF_INPUT");
        let mut app = App::default();
        app.load_project_path(input.into()).unwrap();
        let prepared = prepare(&app).unwrap();
        assert_eq!(
            table(&prepared, "StructuralStorey").rows.len(),
            app.building.floors.len() + 1
        );
        if let Some(output) = std::env::var_os("MINI_FEM_SAF_ACTUAL_OUTPUT") {
            std::fs::write(output, xlsx::encode(&prepared.tables).unwrap()).unwrap();
        }
        println!("{}\n{}", prepared.summary, prepared.warnings.join("\n"));
    }
}
