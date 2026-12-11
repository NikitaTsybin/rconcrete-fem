//! Native SAPFIR 2021 physical model export, identical on desktop and WASM.
use super::spf_writer as w;
use super::*;
use crate::plan_trace::loads::{Direction, ForceUnits, LoadType};
use mini_fem::geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
use std::collections::BTreeSet;

const G_STANDARD: f64 = 9.80665;
#[derive(Default)]
pub(super) struct State {
    prepared: Option<Prepared>,
    job: Option<mpsc::Receiver<Result<String, String>>>,
}
struct Prepared {
    scene: w::Scene,
    warnings: Vec<String>,
    summary: String,
    filename: String,
}
fn label(c: &Contour) -> String {
    format!("{} [FEM {}]", c.display_name(), c.id)
}
fn meters(p: [f64; 3]) -> [f64; 3] {
    p.map(|v| v / 1000.)
}
fn polygon(path: &[Point]) -> Result<Polygon<f64>, String> {
    model::valid(path)?;
    Ok(Polygon::new(
        LineString::from(
            path.iter()
                .chain(path.first())
                .map(|p| (p[0], p[1]))
                .collect::<Vec<_>>(),
        ),
        vec![],
    ))
}
// SAPFIR stores normative magnitudes. Its native SAF constructor uses minus
// the signed global component and a fixed negative Z reference vector.
fn native_load(value_kn: f64, axis: usize, gamma: f64) -> (f64, [f64; 3]) {
    let mut direction = [0.; 3];
    direction[axis] = if axis == 2 { -1. } else { 1. };
    (-value_kn / G_STANDARD / gamma, direction)
}
fn line_components(
    mut path: Vec<Point>,
    closed: bool,
    direction: Direction,
    value: f64,
) -> Vec<(usize, f64, Vec<Point>)> {
    if path.len() < 2 {
        return vec![];
    }
    if closed && path.last() != path.first() {
        path.push(path[0]);
    }
    if direction != Direction::NormalXoy {
        // A native free line load can carry a whole polyline. Keep the chain
        // recovered from LIR rather than creating another object per FE edge.
        return direction
            .force(value)
            .into_iter()
            .enumerate()
            .filter(|(_, v)| *v != 0.)
            .map(|(axis, v)| (axis, v, path.clone()))
            .collect();
    }
    // n(XOY) turns with each segment. A single constant global vector would
    // change the action at bends, so retain separate vector components here.
    path.windows(2)
        .flat_map(|p| {
            direction
                .line_force(value, p[0], p[1])
                .into_iter()
                .enumerate()
                .filter(|(_, v)| *v != 0.)
                .map(|(axis, v)| (axis, v, p.to_vec()))
        })
        .collect()
}
struct Zone {
    floor: u64,
    case: u32,
    axis: usize,
    z: f64,
    value: f64,
    gamma: f64,
    additive: bool,
    name: String,
    shape: MultiPolygon<f64>,
}
fn zones_to_loads(mut zones: Vec<Zone>) -> Result<Vec<w::Load>, String> {
    // FEM selects the largest signed source intensity for each direction;
    // additive zones are independent. Resolve overlaps before native export,
    // where every free load would otherwise be added a second time.
    zones.sort_by(|a, b| b.value.total_cmp(&a.value));
    let mut occupied: BTreeMap<(u64, u32, usize, i64), MultiPolygon<f64>> = BTreeMap::new();
    let mut loads = vec![];
    for zone in zones {
        let key = (
            zone.floor,
            zone.case,
            zone.axis,
            (zone.z * 1000.).round() as i64,
        );
        let shape = if zone.additive {
            zone.shape
        } else {
            let used = occupied.entry(key).or_insert_with(|| MultiPolygon(vec![]));
            let remaining = zone.shape.difference(used);
            *used = used.union(&zone.shape);
            remaining
        };
        // Zero zones also mask negative zones; omit them only after clipping.
        if zone.value == 0. {
            continue;
        }
        let signed = if zone.axis == 2 {
            -zone.value
        } else {
            zone.value
        };
        let (value, direction) = native_load(signed, zone.axis, zone.gamma);
        // Native SPF stores an outer ring and HoleCont rings in one area load.
        // Keep holes intact; the one-boundary SAF splitter is not needed here.
        for (i, p) in shape.0.into_iter().enumerate() {
            if p.unsigned_area() < 1e-8 {
                continue;
            }
            let ring = |r: &LineString<f64>| {
                r.0.iter()
                    .take(r.0.len().saturating_sub(1))
                    .map(|p| [p.x / 1000., p.y / 1000., zone.z / 1000.])
                    .collect()
            };
            let points = ring(p.exterior());
            let holes = p.interiors().iter().map(ring).collect();
            loads.push(w::Load {
                floor: zone.floor,
                name: format!("{} · {}", zone.name, i + 1),
                case: zone.case,
                shape: w::Shape::Area,
                points,
                holes,
                value,
                direction,
            });
        }
    }
    Ok(loads)
}
fn prepare(app: &mut App) -> Result<Prepared, String> {
    app.building.validate()?;
    if !app.gravity.is_finite() || app.gravity <= 0. {
        return Err("Некорректное g проекта".into());
    }
    app.sync_slab_cuts();
    let library = app.stiffnesses.for_variant(app.stiffness_variant);
    let title = app
        .project_path
        .as_ref()
        .and_then(|p| p.file_stem())
        .and_then(|p| p.to_str())
        .unwrap_or("Модель FEM")
        .trim_end_matches(".slab")
        .to_owned();
    let mut warnings = BTreeSet::new();
    let sw = app
        .load_cases
        .iter()
        .filter(|c| c.kind == LoadType::SelfWeight)
        .map(|c| c.gamma_f)
        .collect::<Vec<_>>();
    if sw.windows(2).any(|p| (p[0] - p[1]).abs() > 1e-12) {
        return Err("Загружения собственного веса имеют разные γf: одна плотность материала САПФИР не позволяет сохранить оба расчётных веса".into());
    }
    let sw_gamma = sw.first().copied().unwrap_or(1.);
    if !sw_gamma.is_finite() || sw_gamma <= 0. {
        return Err("Некорректный γf собственного веса".into());
    }
    let mut scene = w::Scene {
        name: title.clone(),
        floors: app
            .building
            .floors
            .iter()
            .map(|f| w::Floor {
                id: f.id,
                name: f.name.clone(),
                level: f.elevation_mm / 1000.,
                height: f.height_mm / 1000.,
            })
            .collect(),
        materials: vec![],
        elements: vec![],
        loads: vec![],
        cases: vec![],
        combinations: vec![],
    };
    scene.floors.sort_by(|a, b| a.level.total_cmp(&b.level));
    let mut case_ids = BTreeMap::new();
    for (i, c) in app.load_cases.iter().enumerate() {
        if !c.gamma_f.is_finite() || c.gamma_f <= 0. || !c.gamma_l.is_finite() || c.gamma_l < 0. {
            return Err(format!("{}: некорректные коэффициенты", c.name));
        }
        let id = u32::try_from(i + 1).map_err(|_| "Слишком много загружений")?;
        case_ids.insert(c.id, id);
        scene.cases.push(w::Case {
            id,
            name: c.name.clone(),
            action: match c.kind {
                LoadType::SelfWeight => 4,
                LoadType::Permanent => 6,
                LoadType::LongTerm => 0x100003,
                LoadType::Temporary => 0x200005,
            },
            gamma: c.gamma_f,
            long_factor: c.gamma_l,
        });
    }
    for c in &app.combinations {
        scene.combinations.push(w::Combination {
            name: c.display_name(),
            factors: c
                .weights(
                    &app.load_cases,
                    crate::plan_trace::load_combinations::Variant::Design,
                )?
                .into_iter()
                .map(|(_, v)| v)
                .collect(),
        });
    }
    let mut material_ids = BTreeMap::new();
    let mut walls = BTreeMap::new();
    let mut slabs = BTreeMap::new();
    for c in app.contours.iter().filter(|c| {
        matches!(
            c.kind,
            Kind::Slab | Kind::Support | Kind::Column | Kind::Beam
        )
    }) {
        let entry = library
            .resolved_entry(c.id)
            .ok_or_else(|| format!("{}: не назначена жёсткость", label(c)))?;
        entry
            .material
            .validate()
            .map_err(|e| format!("{}: {e}", label(c)))?;
        let source = library
            .material_id(c.id)
            .and_then(|id| library.elastic.get(&id));
        let key = (
            entry.material.e_mpa.to_bits(),
            entry.material.nu.to_bits(),
            entry
                .material
                .weight
                .in_units(ForceUnits::KiloNewton, app.gravity)
                .to_bits(),
            source
                .map(|s| s.name.clone())
                .unwrap_or_else(|| entry.name.clone()),
        );
        let material = *material_ids.entry(key.clone()).or_insert_with(|| {
            let i = scene.materials.len();
            let id = i as u64 + 100;
            scene.materials.push(w::Material {
                id,
                guid: w::guid(id),
                name: key.3.clone(),
                e_mpa: entry.material.e_mpa,
                nu: entry.material.nu,
                density: entry
                    .material
                    .weight
                    .in_units(ForceUnits::KiloNewton, app.gravity)
                    * 1000.
                    / G_STANDARD
                    / sw_gamma,
                alpha: 1e-5,
            });
            i
        });
        let floor = app.building.owner(c.id);
        let z = app.source_heights(c);
        if c.placement.rigid_yz_mm != [0.; 2]
            || c.placement.slab_rigid_z_mm != 0.
            || c.placement.wall_rigid_zones
        {
            warnings.insert(
                "АЖТ и эксцентриситеты не переданы; проверьте узлы сопряжений в САПФИР".into(),
            );
        }
        if !c.curves.is_empty() {
            warnings
                .insert("Криволинейные границы переданы отрезками с шагом сетки проекта".into());
        }
        match c.kind {
            Kind::Slab => {
                let p = c.mesh_boundary(c.mesh_step(app.mesh_size.max(1.)))?;
                model::valid(&p)?;
                slabs.insert(c.id, scene.elements.len());
                scene.elements.push(w::Element {
                    floor,
                    name: label(c),
                    material,
                    geometry: w::Geometry::Slab {
                        points: p.iter().map(|p| meters([p[0], p[1], z[0]])).collect(),
                        thickness: entry.material.thickness_mm / 1000.,
                        holes: vec![],
                    },
                });
            }
            Kind::Support => {
                if z.len() != 2 || z[1] <= z[0] {
                    return Err(format!("{}: неверная высота", label(c)));
                }
                let p = c.mesh_boundary(app.mesh_size.max(1.))?;
                let count = if c.closed() {
                    p.len()
                } else {
                    p.len().saturating_sub(1)
                };
                for i in 0..count {
                    let [a, b] = [p[i], p[(i + 1) % p.len()]];
                    walls.insert((c.id, i), scene.elements.len());
                    scene.elements.push(w::Element {
                        floor,
                        name: format!("{} · {}", label(c), i + 1),
                        material,
                        geometry: w::Geometry::Wall {
                            axis: [meters([a[0], a[1], z[0]]), meters([b[0], b[1], z[0]])],
                            top: z[1] / 1000.,
                            thickness: entry.material.thickness_mm / 1000.,
                            holes: vec![],
                        },
                    });
                }
            }
            Kind::Beam | Kind::Column => {
                let path = if c.kind == Kind::Column {
                    if c.points.len() != 1 || z.len() != 2 {
                        return Err(format!("{}: неверная ось", label(c)));
                    }
                    vec![
                        [c.points[0][0], c.points[0][1], z[0]],
                        [c.points[0][0], c.points[0][1], z[1]],
                    ]
                } else {
                    app.source_beam_path(c)
                };
                if path.len() < 2 {
                    return Err(format!("{}: нет оси", label(c)));
                }
                for (i, p) in path.windows(2).enumerate() {
                    scene.elements.push(w::Element {
                        floor,
                        name: format!("{} · {}", label(c), i + 1),
                        material,
                        geometry: w::Geometry::Bar {
                            axis: [meters(p[0]), meters(p[1])],
                            width: entry.width_mm / 1000.,
                            height: entry.material.thickness_mm / 1000.,
                            angle: c.column_angle,
                            column: c.kind == Kind::Column,
                        },
                    });
                }
            }
            _ => unreachable!(),
        }
    }
    for c in &app.contours {
        match c.kind {
            Kind::Hole if !c.placement.ignore_opening => {
                let index = c
                    .parent
                    .and_then(|id| slabs.get(&id))
                    .ok_or_else(|| format!("{}: нет родительской плиты", label(c)))?;
                if let w::Geometry::Slab { points, holes, .. } =
                    &mut scene.elements[*index].geometry
                {
                    let p = c.mesh_boundary(c.mesh_step(app.mesh_size.max(1.)))?;
                    model::valid(&p)?;
                    holes.push(
                        p.iter()
                            .map(|q| [q[0] / 1000., q[1] / 1000., points[0][2]])
                            .collect(),
                    );
                }
            }
            Kind::WallOpening => {
                let parent = app
                    .contours
                    .iter()
                    .find(|p| Some(p.id) == c.parent && p.kind == Kind::Support)
                    .ok_or("У проёма нет стены")?;
                if !parent.curves.is_empty() {
                    return Err("Проёмы в криволинейных стенах пока не передаются в SPF".into());
                }
                let z = app.source_heights(parent);
                let r = crate::plan_trace::wall_openings::resolve(c, parent, [z[0], z[1]])?;
                let index = *walls
                    .get(&(parent.id, r.segment_index))
                    .ok_or("Не найдена грань стены для проёма")?;
                if let w::Geometry::Wall { holes, .. } = &mut scene.elements[index].geometry {
                    holes.push(r.rectangle_xyz.into_iter().map(meters).collect());
                }
            }
            Kind::PointRestraint | Kind::Restraint | Kind::RigidLink | Kind::Foundation => {
                warnings.insert("Опоры, АЖТ и параметры основания пока не передаются в SPF".into());
            }
            _ => {}
        }
    }
    let mut zones = vec![];
    for c in app
        .contours
        .iter()
        .filter(|c| matches!(c.kind, Kind::LoadPoint | Kind::LoadLine | Kind::LoadArea))
    {
        let data = c.load.as_ref().ok_or("У нагрузки нет параметров")?;
        let case = *case_ids
            .get(&data.case_id)
            .ok_or("У нагрузки нет загружения")?;
        let gamma = scene.cases.iter().find(|v| v.id == case).unwrap().gamma;
        let value = data.magnitude.in_units(ForceUnits::KiloNewton, app.gravity);
        if !value.is_finite() {
            return Err(format!("{}: неверная интенсивность", label(c)));
        }
        let floor = app.building.owner(c.id);
        let z = app.source_heights(c)[0];
        match c.kind {
            Kind::LoadPoint => {
                if data.direction == Direction::NormalXoy {
                    return Err("n(XOY) возможно только у линейной нагрузки".into());
                }
                let axis = data.direction.index();
                let signed = if data.moment {
                    value
                } else {
                    data.direction.force(value)[axis]
                };
                let (raw, direction) = native_load(signed, axis, gamma);
                for (i, p) in c.points.iter().enumerate() {
                    scene.loads.push(w::Load {
                        floor,
                        name: format!("{} · {}", label(c), i + 1),
                        case,
                        shape: if data.moment {
                            w::Shape::Moment
                        } else {
                            w::Shape::Point
                        },
                        points: vec![meters([p[0], p[1], z])],
                        holes: vec![],
                        value: raw,
                        direction,
                    });
                }
            }
            Kind::LoadLine => {
                if data.moment {
                    return Err("Распределённый момент не поддержан".into());
                }
                let path = c.mesh_boundary(app.mesh_size.max(1.))?;
                for (i, (axis, v, path)) in line_components(path, c.closed(), data.direction, value)
                    .into_iter()
                    .enumerate()
                {
                    let (raw, direction) = native_load(v, axis, gamma);
                    scene.loads.push(w::Load {
                        floor,
                        name: format!("{} · {} {}", label(c), i + 1, ["X", "Y", "Z"][axis]),
                        case,
                        shape: w::Shape::Line,
                        points: path.iter().map(|p| meters([p[0], p[1], z])).collect(),
                        holes: vec![],
                        value: raw,
                        direction,
                    });
                }
            }
            Kind::LoadArea => {
                if data.moment || data.direction == Direction::NormalXoy {
                    return Err("Некорректный тип площадной нагрузки".into());
                }
                let path = c.mesh_boundary(app.mesh_size.max(1.))?;
                let mut shape = MultiPolygon(vec![polygon(&path)?]);
                for h in app
                    .contours
                    .iter()
                    .filter(|h| h.kind == Kind::LoadHole && h.parent == Some(c.id))
                {
                    shape = shape.difference(&polygon(&h.mesh_boundary(app.mesh_size.max(1.))?)?);
                }
                zones.push(Zone {
                    floor,
                    case,
                    axis: data.direction.index(),
                    z,
                    value,
                    gamma,
                    additive: data.additive,
                    name: label(c),
                    shape,
                });
            }
            _ => unreachable!(),
        }
    }
    scene.loads.extend(zones_to_loads(zones)?);
    warnings.insert("Переданы упругие характеристики материалов. Классы прочности, армирование, расчётная сетка и результаты не передаются".into());
    if (app.gravity - G_STANDARD).abs() > 1e-6 {
        warnings.insert(format!("Силы сохранены физически в кН. В САПФИР пересчёт в тс использует 9,80665 кН/тс, в FEM g={}; числа в тс могут различаться",app.gravity));
    }
    let openings: usize = scene
        .elements
        .iter()
        .map(|e| match &e.geometry {
            w::Geometry::Slab { holes, .. } | w::Geometry::Wall { holes, .. } => holes.len(),
            _ => 0,
        })
        .sum();
    let summary=format!("Этажей: {} · элементов: {} · отверстий: {}\nМатериалов: {} · загружений: {} · сочетаний: {} · записей нагрузок: {}",scene.floors.len(),scene.elements.len(),openings,scene.materials.len(),scene.cases.len(),scene.combinations.len(),scene.loads.len());
    Ok(Prepared {
        scene,
        warnings: warnings.into_iter().collect(),
        summary,
        filename: format!("{title}.spf"),
    })
}
impl App {
    pub(super) fn spf_export_controls(&mut self, ui: &mut egui::Ui) {
        if ui.add_enabled(self.spf_export.job.is_none(),egui::Button::new("Экспорт САПФИР *.SPF")).on_hover_text("Экспериментальный прямой файл САПФИР 2021. Исходная модель с этажами и свободными нагрузками; без подключения к САПФИР.").clicked() {match prepare(self){Ok(p)=>self.spf_export.prepared=Some(p),Err(e)=>self.status=format!("SPF: {e}")}}
        if self.spf_export.job.is_some() {
            ui.spinner();
            ui.label("Сохранение SPF…");
        }
    }
    pub(super) fn spf_export_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.spf_export.job {
            match rx.try_recv() {
                Ok(result) => {
                    self.status = result.unwrap_or_else(|e| format!("SPF: {e}"));
                    self.spf_export.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "SPF: задача экспорта прервана".into();
                    self.spf_export.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
            }
        }
        let Some(p) = &self.spf_export.prepared else {
            return;
        };
        let mut open = true;
        let mut save = false;
        egui::Window::new("Экспорт САПФИР 2021 · SPF").order(egui::Order::Foreground).open(&mut open).resizable(true).default_width(640.).show(ctx,|ui|{
            ui.label("Экспериментальный формат SPF 2021. Вся исходная модель, включая скрытые элементы.");ui.label(&p.summary);ui.separator();
            ui.label("Нагрузки записаны нормативными, с γf загружений. Расчётные значения и коэффициенты сочетаний сохраняются.");
            egui::ScrollArea::vertical().max_height(260.).show(ui,|ui|{for warning in &p.warnings{ui.colored_label(egui::Color32::YELLOW,warning);}});
            ui.separator();save=ui.button("Сохранить SPF").clicked();
        });
        if !open {
            self.spf_export.prepared = None;
            return;
        }
        if save {
            #[cfg(target_arch = "wasm32")]
            use crate::plan_trace::platform::dialog as rfd;
            let Some(path) = rfd::FileDialog::new()
                .add_filter("САПФИР 2021", &["spf"])
                .set_file_name(&p.filename)
                .save_file()
            else {
                return;
            };
            let p = self.spf_export.prepared.take().unwrap();
            let (tx, rx) = mpsc::channel();
            self.spf_export.job = Some(rx);
            let ctx = ctx.clone();
            crate::plan_trace::platform::spawn(move || {
                let result = w::encode(&p.scene)
                    .and_then(|bytes| {
                        crate::plan_trace::platform::write(&path, bytes).map_err(|e| e.to_string())
                    })
                    .map(|_| {
                        format!(
                            "SPF сохранён: {}. Замечаний: {}",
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
    fn line_resultant(components: &[(usize, f64, Vec<Point>)]) -> ([f64; 3], [f64; 3]) {
        let mut force = [0.; 3];
        let mut moment = [0.; 3];
        for (axis, value, path) in components {
            for p in path.windows(2) {
                let length = (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]) / 1000.;
                let r = [(p[0][0] + p[1][0]) / 2000., (p[0][1] + p[1][1]) / 2000., 0.];
                let mut f = [0.; 3];
                f[*axis] = value * length;
                for j in 0..3 {
                    force[j] += f[j];
                    moment[j] += r[(j + 1) % 3] * f[(j + 2) % 3] - r[(j + 2) % 3] * f[(j + 1) % 3];
                }
            }
        }
        (force, moment)
    }
    #[test]
    fn bent_global_line_stays_one_polyline_and_keeps_force_and_moment() {
        let path = vec![[0., 0.], [3000., 0.], [3000., 4000.]];
        for (axis, force, moment) in [
            (Direction::X, [14., 0., 0.], [0., 0., -16.]),
            (Direction::Y, [0., 14., 0.], [0., 0., 33.]),
            (Direction::Z, [0., 0., -14.], [-16., 33., 0.]),
        ] {
            let parts = line_components(path.clone(), false, axis, 2.);
            assert_eq!(parts.len(), 1);
            assert_eq!(parts[0].2, path);
            assert_eq!(line_resultant(&parts), (force, moment));
        }
    }
    #[test]
    fn closed_line_retains_closing_segment_and_normal_load_turns_at_bends() {
        let square = vec![[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]];
        let parts = line_components(square, true, Direction::Z, 3.);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].2.len(), 5);
        assert_eq!(parts[0].2.first(), parts[0].2.last());
        assert_eq!(line_resultant(&parts), ([0., 0., -12.], [-6., 6., 0.]));
        let parts = line_components(
            vec![[0., 0.], [3000., 0.], [3000., 4000.]],
            false,
            Direction::NormalXoy,
            2.,
        );
        assert_eq!(parts.len(), 2);
        assert_eq!(line_resultant(&parts), ([-8., 6., 0.], [0., 0., 25.]));
    }
    #[test]
    fn spf_units_preserve_design_values_for_each_axis() {
        for axis in 0..3 {
            for force in [-20., 20.] {
                let (raw, dir) = native_load(force, axis, 1.3);
                assert!((raw * 1.3 * G_STANDARD + force).abs() < 1e-12);
                assert_eq!(dir[axis], if axis == 2 { -1. } else { 1. });
            }
        }
    }
    #[test]
    fn spf_writes_slab_subtraction_as_a_host_opening_at_the_same_level() {
        let mut app = App::new_project();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Верхний".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let slab = |id, points| -> Contour {
            serde_json::from_value(serde_json::json!({
                "id": id, "kind": "Slab", "points": points, "curves": [], "support_open": false
            }))
            .unwrap()
        };
        let outer = vec![[0., 0.], [4000., 0.], [4000., 4000.], [0., 4000.]];
        let mut cutter = slab(
            2,
            vec![
                [1100., 1500.],
                [1500., 1900.],
                [1900., 1500.],
                [1500., 1100.],
            ],
        );
        cutter.curves = vec![
            model::Curve::Arc([[1100., 1500.], [1500., 1900.], [1900., 1500.]]),
            model::Curve::Arc([[1900., 1500.], [1500., 1100.], [1100., 1500.]]),
        ];
        cutter.rebuild().unwrap();
        cutter.mesh_size_mm = 100.;
        cutter.placement.cut_other_slabs = true;
        app.contours = vec![slab(1, outer.clone()), cutter, slab(3, outer)];
        app.next_id = 4;
        app.building.contour_floors = BTreeMap::from([(1, 1), (2, 1), (3, 2)]);
        let stiffness = app.stiffnesses.add_default_section(true);
        app.stiffnesses.assignments = [1, 2, 3].map(|id| (id, stiffness)).into();

        let prepared = prepare(&mut app).unwrap();
        let decoded = spf_reader::decode(&w::encode(&prepared.scene).unwrap()).unwrap();
        assert_eq!(decoded.elements.len(), 3);
        let geometry = |id| {
            &decoded
                .elements
                .iter()
                .find(|element| element.name.ends_with(&format!("[FEM {id}]")))
                .unwrap()
                .geometry
        };
        let spf_reader::Geometry::Slab { holes, .. } = geometry(1) else {
            panic!()
        };
        let spf_reader::Geometry::Slab {
            outer,
            holes: cutter_holes,
            ..
        } = geometry(2)
        else {
            panic!()
        };
        let spf_reader::Geometry::Slab {
            holes: upper_holes, ..
        } = geometry(3)
        else {
            panic!()
        };
        assert_eq!(holes.len(), 1);
        assert!(cutter_holes.is_empty() && upper_holes.is_empty());
        assert!(outer.len() > 8);
        let footprint = |points: &[spf_reader::Point3]| {
            polygon(&points.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>()).unwrap()
        };
        let hole = footprint(&holes[0]);
        let insert = footprint(outer);
        assert!(hole.xor(&insert).unsigned_area() < 1e-9);
    }
    #[test]
    fn spf_overlap_envelope_and_additive_zones_preserve_resultant() {
        let rect = |x: f64| {
            MultiPolygon(vec![polygon(&[
                [x, 0.],
                [x + 2000., 0.],
                [x + 2000., 2000.],
                [x, 2000.],
            ])
            .unwrap()])
        };
        let zone = |name: &str, value, additive, shape| Zone {
            floor: 1,
            case: 1,
            axis: 2,
            z: 0.,
            value,
            gamma: 1.,
            additive,
            name: name.into(),
            shape,
        };
        let output = zones_to_loads(vec![
            zone("A", 2., false, rect(0.)),
            zone("B", 3., false, rect(1000.)),
            zone("C", 1., true, rect(0.)),
        ])
        .unwrap();
        let force: f64 = output
            .iter()
            .map(|l| {
                let points: Vec<_> = l.points.iter().map(|p| [p[0], p[1]]).collect();
                polygon(&points).unwrap().unsigned_area() * l.value * G_STANDARD
            })
            .sum();
        assert!((force - 20.).abs() < 1e-10); // 2*2 + 3*4 + 1*4
    }
    #[test]
    fn perforated_area_is_one_native_load_without_saf_partitioning() {
        let outer = polygon(&[[0., 0.], [6000., 0.], [6000., 4000.], [0., 4000.]]).unwrap();
        let hole = polygon(&[
            [1000., 1000.],
            [2000., 1000.],
            [2000., 2000.],
            [1000., 2000.],
        ])
        .unwrap();
        let shape = MultiPolygon(vec![outer]).difference(&hole);
        let loads = zones_to_loads(vec![Zone {
            floor: 1,
            case: 1,
            axis: 2,
            z: 6600.,
            value: 2.,
            gamma: 1.3,
            additive: false,
            name: "Hole".into(),
            shape,
        }])
        .unwrap();
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0].holes.len(), 1);
        let area = polygon(
            &loads[0]
                .points
                .iter()
                .map(|p| [p[0], p[1]])
                .collect::<Vec<_>>(),
        )
        .unwrap()
        .unsigned_area()
            - polygon(
                &loads[0].holes[0]
                    .iter()
                    .map(|p| [p[0], p[1]])
                    .collect::<Vec<_>>(),
            )
            .unwrap()
            .unsigned_area();
        assert!((area - 23.).abs() < 1e-10);
        assert!((area * loads[0].value * 1.3 * G_STANDARD - 46.).abs() < 1e-10);
    }
    #[test]
    fn opt_in_spf_actual_project() {
        let Some(input) = std::env::var_os("MINI_FEM_SPF_INPUT") else {
            return;
        };
        let mut app = App::default();
        let input = PathBuf::from(input);
        let is_lir = input
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("lir"));
        if is_lir {
            let recovered = lir_import::recover_for_export_check(&input, app.gravity).unwrap();
            println!("LIR import notes:\n{}", recovered.source.notes.join("\n"));
            app.accept_lir(recovered);
            app.project_path = Some(input.with_extension("slab.zip"));
            // The LIR reader does not recover original RSN. Do not export the
            // UI's automatic sum of all cases as if it were a LIRA combination.
            app.combinations.clear();
        } else {
            app.load_project_path(input).unwrap();
        }
        if let (Some(source), Some(output)) = (
            app.lir_source.as_ref().filter(|_| is_lir),
            std::env::var_os("MINI_FEM_SPF_OUTPUT"),
        ) {
            let output = PathBuf::from(output);
            std::fs::write(
                output.with_extension("lir-import.json"),
                serde_json::to_vec_pretty(source).unwrap(),
            )
            .unwrap();
            app.write_soil_project(&output.with_extension("slab.zip"))
                .unwrap();
            println!(
                "LIR: imported {} floors, {} source objects, {} cases",
                app.building.floors.len(),
                app.contours.len(),
                app.load_cases.len()
            );
        }
        let p = prepare(&mut app).unwrap();
        let bytes = w::encode(&p.scene).unwrap();
        let decoded = spf_reader::decode(&bytes).unwrap();
        assert_eq!(decoded.storeys.len(), app.building.floors.len());
        assert_eq!(decoded.counts.decoded_elements, p.scene.elements.len());
        if let Some(output) = std::env::var_os("MINI_FEM_SPF_OUTPUT") {
            let output = std::path::PathBuf::from(output);
            std::fs::write(&output, bytes).unwrap();
            let elements:Vec<_>=p.scene.elements.iter().map(|e|{
                let geometry=match &e.geometry {
                    w::Geometry::Slab{points,thickness,holes}=>serde_json::json!({"type":11,"points":points,"thickness":thickness,"holes":holes}),
                    w::Geometry::Wall{axis,top,thickness,holes}=>serde_json::json!({"type":10,"points":axis,"top":top,"thickness":thickness,"holes":holes}),
                    w::Geometry::Bar{axis,width,height,angle,column}=>serde_json::json!({"type":if *column{12}else{13},"points":axis,"width":width,"height":height,"angle":angle}),
                };
                serde_json::json!({"name":e.name,"floor":e.floor,"material":e.material,"geometry":geometry})
            }).collect();
            let expected = serde_json::json!({
                "floors":p.scene.floors.iter().map(|f|serde_json::json!({"id":f.id,"name":f.name,"level":f.level,"height":f.height})).collect::<Vec<_>>(),
                "elements":elements,
                "materials":p.scene.materials.iter().map(|m|serde_json::json!({"guid":m.guid,"name":m.name,"e":m.e_mpa,"nu":m.nu,"density":m.density})).collect::<Vec<_>>(),
                "cases":p.scene.cases.iter().map(|c|serde_json::json!({"id":c.id,"name":c.name,"gamma":c.gamma,"long_factor":c.long_factor,"action":c.action})).collect::<Vec<_>>(),
                "combinations":p.scene.combinations.iter().map(|c|serde_json::json!({"name":c.name,"factors":c.factors})).collect::<Vec<_>>(),
                "loads":p.scene.loads.iter().map(|l|serde_json::json!({"name":l.name,"floor":l.floor,"case":l.case,"shape":format!("{:?}",l.shape),"points":l.points,"holes":l.holes,"value":l.value,"direction":l.direction})).collect::<Vec<_>>()
            });
            std::fs::write(
                output.with_extension("expected.json"),
                serde_json::to_vec_pretty(&expected).unwrap(),
            )
            .unwrap();
        }
        println!("{}\n{}", p.summary, p.warnings.join("\n"));
    }
}
