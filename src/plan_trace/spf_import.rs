//! Import editable physical objects; parsing never replaces the live project.
use super::spf_reader as reader;
use super::*;
use crate::plan_trace::{
    loads::{Direction, ForceUnits, LoadCase, LoadData, LoadType, Magnitude},
    model::{LevelAnchor, LevelRef},
    stiffness::{self, Family},
};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Unresolved {
    section: u64,
    width_mm: f64,
    material: crate::plan_trace::fem::element::Material,
    dimensions_unknown: bool,
    material_unknown: bool,
    material_id: Option<u64>,
}
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Source {
    pub name: String,
    pub version: String,
    pub summary: String,
    pub warnings: Vec<String>,
    pub warning_groups: BTreeMap<String, usize>,
    pub omitted_warning_count: usize,
    pub original_ids: BTreeMap<u64, u64>,
    pub case_ids: BTreeMap<u64, u32>,
    pub source_density_kg_m3: BTreeMap<String, f64>,
    pub source_floor_analytical_elevations_mm: BTreeMap<u64, f64>,
    pub self_weight_gamma: f64,
    needs_review: bool,
    unresolved: BTreeMap<u64, Unresolved>,
}
impl Source {
    fn warn(&mut self, text: impl Into<String>) {
        let text = text.into();
        let group = text
            .rsplit_once(": ")
            .map_or(text.as_str(), |(_, tail)| tail)
            .to_owned();
        *self.warning_groups.entry(group).or_default() += 1;
        if self.warnings.len() < 300 {
            self.warnings.push(text);
        } else {
            self.omitted_warning_count += 1;
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
struct Options {
    units: ForceUnits,
}
struct Recovered {
    contours: Vec<Contour>,
    building: building::Building,
    library: stiffness::Library,
    cases: Vec<LoadCase>,
    combinations: Vec<crate::plan_trace::load_combinations::Combination>,
    source: Source,
}
enum Event {
    Parsed(Result<Arc<reader::Project>, String>),
    Prepared(Result<Recovered, String>),
}
pub(super) struct Dialog {
    name: String,
    raw: Option<Arc<reader::Project>>,
    prepared: Option<Recovered>,
    job: Option<mpsc::Receiver<Event>>,
    units: Option<ForceUnits>,
    prepared_options: Option<Options>,
    error: String,
    replace: bool,
}

fn contour(id: u64, kind: Kind, points: Vec<Point>, parent: Option<u64>) -> Contour {
    Contour {
        auxiliary_style: None,
        id,
        kind,
        points,
        parent,
        name: String::new(),
        placement: Default::default(),
        mesh_size_mm: 0.,
        column_angle: 0.,
        calculate_effective_length: false,
        restraint_mask: 4,
        use_foundation: false,
        foundation: None,
        grid: None,
        support_open: matches!(kind, Kind::Support | Kind::Beam),
        load: None,
        refinement: None,
        curves: vec![],
    }
}
fn xy(p: &reader::Point3) -> Point {
    [p.x * 1000., p.y * 1000.]
}
fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn ring(points: &[reader::Point3]) -> Vec<Point> {
    let mut out = points.iter().map(xy).collect::<Vec<_>>();
    if out.len() > 1 && distance(out[0], *out.last().unwrap()) < 1e-6 {
        out.pop();
    }
    out
}
fn flat_z(points: &[reader::Point3]) -> Result<f64, String> {
    let z = points.first().ok_or("Не заданы вершины")?.z;
    if !z.is_finite()
        || points
            .iter()
            .any(|p| !p.x.is_finite() || !p.y.is_finite() || (p.z - z).abs() > 1e-7)
    {
        return Err("Наклонная или некорректная плоскость пока не поддержана".into());
    }
    Ok(z * 1000.)
}
fn level(z_mm: f64, base_mm: f64) -> LevelRef {
    LevelRef {
        anchor: LevelAnchor::Bottom,
        offset_mm: z_mm - base_mm,
    }
}
fn next_id(next: &mut u64) -> Result<u64, String> {
    let id = *next;
    *next = next.checked_add(1).ok_or("Переполнение ID SPF")?;
    Ok(id)
}
/// A centred rectangle may be rotated; irregular profiles must stay unresolved.
fn rectangle(section: &reader::Section) -> Option<(f64, f64, f64)> {
    let mut p = section.outer_m.clone();
    if p.len() == 5 && distance(p[0], p[4]) < 1e-9 {
        p.pop();
    }
    if p.len() != 4 || p.iter().flatten().any(|v| !v.is_finite()) {
        return None;
    }
    let a = [p[1][0] - p[0][0], p[1][1] - p[0][1]];
    let b = [p[2][0] - p[1][0], p[2][1] - p[1][1]];
    let w = a[0].hypot(a[1]);
    let h = b[0].hypot(b[1]);
    let centre = [
        p.iter().map(|q| q[0]).sum::<f64>() / 4.,
        p.iter().map(|q| q[1]).sum::<f64>() / 4.,
    ];
    let eps = 1e-7 * w.max(h).max(1.);
    if !(1. ..=10000.).contains(&(w * 1000.))
        || !(1. ..=10000.).contains(&(h * 1000.))
        || (a[0] * b[0] + a[1] * b[1]).abs() > eps * w.max(h)
        || centre[0].hypot(centre[1]) > eps
        || (p[3][0] - (p[0][0] + b[0])).hypot(p[3][1] - (p[0][1] + b[1])) > eps
    {
        return None;
    }
    Some((w * 1000., h * 1000., a[1].atan2(a[0])))
}
fn material_key(guid: &str) -> String {
    guid.trim_matches(|c| c == '{' || c == '}').to_lowercase()
}

fn recover(raw: &reader::Project, name: &str, options: Options) -> Result<Recovered, String> {
    let mut source = Source {
        name: name.into(),
        version: raw.format_version.clone(),
        source_floor_analytical_elevations_mm: raw
            .storeys
            .iter()
            .map(|f| (f.id, f.elevation_m * 1000.))
            .collect(),
        ..Default::default()
    };
    if raw
        .storeys
        .iter()
        .any(|f| (f.elevation_m - f.base_elevation_m).abs() > 1e-9)
    {
        source.warn("Использованы физические базовые отметки этажей. Аналитические отметки сохранены справочно и повторно к геометрии не прибавляются.");
    }
    source.warn(format!("Нагрузки интерпретированы в {}. Интенсивности умножены на γf; удельный вес — на γf собственного веса. Для сопоставления РСН выбирайте расчётный вариант.",options.units.label()));
    for w in &raw.warnings {
        source.warn(format!(
            "{}{}",
            w.object_id
                .map(|id| format!("ID {id}: "))
                .unwrap_or_default(),
            w.message
        ));
    }
    let mut building = building::Building {
        enabled: true,
        floors: raw
            .storeys
            .iter()
            .filter(|f| {
                let duplicate = f.source_object_count == 0
                    && raw.storeys.iter().any(|g| {
                        g.id != f.id
                            && (g.base_elevation_m - f.base_elevation_m).abs() < 1e-7
                            && (g.source_object_count > 0 || g.id < f.id)
                    });
                if duplicate {
                    source.warn(format!(
                        "Пустой служебный этаж «{}» дублирует отметку {} м и пропущен",
                        f.name, f.base_elevation_m
                    ));
                }
                !duplicate
            })
            .map(|f| building::Floor {
                id: f.id,
                name: f.name.clone(),
                elevation_mm: f.base_elevation_m * 1000.,
                height_mm: f.height_m * 1000.,
            })
            .collect(),
        ..Default::default()
    };
    building
        .floors
        .sort_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm));
    building.active = building.floors.first().ok_or("В SPF нет этажей")?.id;
    building
        .validate()
        .map_err(|e| format!("Этажи САПФИР: {e}. Импорт не применён."))?;
    let floors = building
        .floors
        .iter()
        .map(|f| (f.id, f.elevation_mm))
        .collect::<BTreeMap<_, _>>();
    let mut case_map = BTreeMap::new();
    let mut cases = vec![];
    for (i, c) in raw.load_cases.iter().enumerate() {
        let id = i as u64 + 1;
        if case_map.insert(c.id, id).is_some() {
            return Err("SPF содержит повторные ID загружений".into());
        }
        if !c.safety_factor.is_finite() || c.safety_factor <= 0. {
            return Err(format!("{}: недопустимый γf", c.name));
        }
        let kind = if c.action_type_raw == 4 {
            LoadType::SelfWeight
        } else {
            match (c.action_type_raw >> 20) & 15 {
                0 => LoadType::Permanent,
                1 => LoadType::LongTerm,
                _ => LoadType::Temporary,
            }
        };
        cases.push(LoadCase {
            id,
            name: c.name.clone(),
            kind,
            gamma_f: c.safety_factor,
            gamma_l: 1.,
        });
        source.case_ids.insert(id, c.id);
    }
    if cases.is_empty() {
        cases.push(LoadCase {
            id: 1,
            name: "Загружение 1".into(),
            kind: LoadType::Permanent,
            gamma_f: 1.,
            gamma_l: 1.,
        });
    }
    let own = cases
        .iter()
        .filter(|c| c.kind == LoadType::SelfWeight)
        .map(|c| c.gamma_f)
        .collect::<Vec<_>>();
    let weight_gamma = own.first().copied().unwrap_or(1.);
    if own.iter().any(|v| (v - weight_gamma).abs() > 1e-9) {
        return Err("В SPF несколько загружений собственного веса с разными γf. Их независимый перенос пока не поддержан.".into());
    }
    source.self_weight_gamma = weight_gamma;
    let mut library = stiffness::Library::default();
    let mut materials = BTreeMap::new();
    for m in &raw.materials {
        let elastic = stiffness::ElasticMaterial {
            e_mpa: m.e_mpa,
            nu: m.poisson,
            rho: Magnitude {
                value: m.density_kg_m3 / 1000. * weight_gamma,
                units: ForceUnits::TonForce,
            },
        };
        let check = crate::plan_trace::fem::element::Material {
            e_mpa: elastic.e_mpa,
            nu: elastic.nu,
            weight: elastic.rho,
            ..Default::default()
        };
        if check.validate().is_err() {
            source.warn(format!(
                "Материал «{}»: недопустимые параметры, требуется назначение",
                m.name
            ));
            continue;
        }
        let id = library.elastic.keys().next_back().copied().unwrap_or(0) + 1;
        library.elastic.insert(
            id,
            stiffness::NamedMaterial {
                name: m.name.clone(),
                primary: elastic,
                alternative: elastic,
                concrete: None,
            },
        );
        materials.insert(material_key(&m.guid), (id, elastic));
        source
            .source_density_kg_m3
            .insert(m.guid.clone(), m.density_kg_m3);
    }
    let mut ids = BTreeSet::new();
    for id in raw
        .elements
        .iter()
        .map(|e| e.id)
        .chain(raw.loads.iter().map(|l| l.id))
    {
        if id == 0 || id == u64::MAX || !ids.insert(id) {
            return Err(format!("Некорректный или повторный ID SPF: {id}"));
        }
    }
    let mut next = ids
        .last()
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("Переполнение ID")?;
    let mut contours = vec![];
    let mut imported_elements = 0;
    let mut imported_loads = 0;
    let mut sections = BTreeMap::<String, u64>::new();
    for element in &raw.elements {
        let Some(&base) = floors.get(&element.storey_id) else {
            source.warn(format!("ID {}: неизвестный этаж", element.id));
            continue;
        };
        let decoded=(||->Result<(Contour,Family,f64,Option<(f64,f64,f64)>,Vec<Vec<reader::Point3>>,bool),String>{
            use reader::Geometry::*;
            match &element.geometry {
                Slab{outer,holes,thickness_m}=>{let z=flat_z(outer)?;let mut c=contour(element.id,Kind::Slab,ring(outer),None);c.placement.slab=level(z,base);Ok((c,Family::Slab,thickness_m*1000.,None,holes.clone(),false))},
                Wall{axis,bottom_m,top_m,thickness_m,openings}=>{if top_m<=bottom_m{return Err("Неположительная высота стены".into());}let mut c=contour(element.id,Kind::Support,axis.iter().map(xy).collect(),None);c.placement.bottom=level(bottom_m*1000.,base);c.placement.top=level(top_m*1000.,base);Ok((c,Family::Wall,thickness_m*1000.,None,openings.clone(),true))},
                Beam{axis,section}=>{let mut c=contour(element.id,Kind::Beam,axis.iter().map(xy).collect(),None);c.placement.beam_z_mm=Some(axis.iter().map(|p|p.z*1000.).collect());let sec=section.as_ref().and_then(rectangle);Ok((c,Family::Beam,sec.map_or(200.,|s|s.1),sec,vec![],false))},
                Column{axis,section}=>{if (axis[0].x-axis[1].x).hypot(axis[0].y-axis[1].y)>1e-7{return Err("Наклонная колонна пока не поддержана".into());}let lo=axis[0].z.min(axis[1].z)*1000.;let hi=axis[0].z.max(axis[1].z)*1000.;if hi-lo<1e-6{return Err("Нулевая высота колонны".into());}let mut c=contour(element.id,Kind::Column,vec![xy(&axis[0])],None);c.placement.bottom=level(lo,base);c.placement.top=level(hi,base);let sec=section.as_ref().and_then(rectangle);Ok((c,Family::Column,sec.map_or(200.,|s|s.1),sec,vec![],false))},
            }
        })();
        let (mut c, family, thickness, section, holes, wall) = match decoded {
            Ok(v) => v,
            Err(e) => {
                source.warn(format!("ID {} «{}»: {e}", element.id, element.name));
                continue;
            }
        };
        c.name = element.name.clone();
        if let Some((_, _, angle)) = section {
            c.column_angle = angle;
        }
        if c.kind == Kind::Support {
            let extent = building.extent(element.storey_id);
            let supported = [extent, [0., extent[1] - extent[0]]]
                .into_iter()
                .all(|floor| {
                    let z = c.placement.wall(floor);
                    z[1] - z[0] >= 100.
                });
            if !supported {
                source.warn(format!(
                    "ID {} «{}»: высота стены менее поддерживаемых 100 мм; элемент пропущен",
                    element.id, element.name
                ));
                continue;
            }
        }
        if let Err(e) = model::validate_candidate(&[], &c).and_then(|_| c.placement.validate()) {
            source.warn(format!("ID {}: {e}", element.id));
            continue;
        }
        let mat = element
            .material_guid
            .as_ref()
            .and_then(|g| materials.get(&material_key(g)))
            .copied();
        let unresolved = mat.is_none()
            || !thickness.is_finite()
            || thickness <= 0.
            || (matches!(family, Family::Beam | Family::Column) && section.is_none());
        let material = crate::plan_trace::fem::element::Material {
            thickness_mm: if thickness.is_finite() && thickness > 0. {
                thickness
            } else {
                200.
            },
            ..mat
                .map(|(_, m)| crate::plan_trace::fem::element::Material {
                    e_mpa: m.e_mpa,
                    nu: m.nu,
                    weight: m.rho,
                    ..Default::default()
                })
                .unwrap_or_default()
        };
        let width = section.map_or(200., |s| s.0);
        let key = format!(
            "{family:?}/{:?}/{width:?}/{material:?}/{unresolved}",
            mat.map(|m| m.0)
        );
        let entry = *sections.entry(key).or_insert_with(|| {
            let id = library.add(family, material);
            let e = library.entries.get_mut(&id).unwrap();
            e.width_mm = width;
            e.name = if unresolved {
                format!("SPF: назначьте сечение/материал {id}")
            } else {
                format!("{} SPF {}×{}", family.label(), width, material.thickness_mm)
            };
            if let Some((mid, _)) = mat {
                library.elastic_assignments.insert(id, mid);
            }
            id
        });
        library.assignments.insert(c.id, entry);
        if let Some((mid, _)) = mat {
            library.contour_materials.insert(c.id, mid);
        }
        if unresolved {
            source.unresolved.insert(
                c.id,
                Unresolved {
                    section: entry,
                    width_mm: width,
                    material,
                    dimensions_unknown: !thickness.is_finite()
                        || thickness <= 0.
                        || (matches!(family, Family::Beam | Family::Column) && section.is_none()),
                    material_unknown: mat.is_none(),
                    material_id: mat.map(|m| m.0),
                },
            );
            source.warn(format!("ID {} «{}»: назначьте подтверждённое сечение/материал; триангуляция заблокирована до назначения",c.id,c.name));
        }
        building.contour_floors.insert(c.id, element.storey_id);
        source.original_ids.insert(c.id, element.id);
        imported_elements += 1;
        let parent = c.clone();
        contours.push(c);
        for pts in holes {
            let id = next_id(&mut next)?;
            let hole = (|| -> Result<Contour, String> {
                if wall {
                    if pts.len() != 4
                        && !(pts.len() == 5
                            && (pts[0].x - pts[4].x)
                                .hypot(pts[0].y - pts[4].y)
                                .hypot(pts[0].z - pts[4].z)
                                < 1e-8)
                    {
                        return Err("Непрямоугольный проём стены пока не поддержан".into());
                    }
                    let pts = &pts[..4];
                    let lo = pts.iter().map(|p| p.z).fold(f64::INFINITY, f64::min) * 1000.;
                    let hi = pts.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max) * 1000.;
                    let ends = pts
                        .iter()
                        .filter(|p| (p.z * 1000. - lo).abs() < 1e-4)
                        .map(xy)
                        .collect::<Vec<_>>();
                    let top = pts
                        .iter()
                        .filter(|p| (p.z * 1000. - hi).abs() < 1e-4)
                        .map(xy)
                        .collect::<Vec<_>>();
                    if ends.len() != 2
                        || top.len() != 2
                        || top
                            .iter()
                            .any(|p| !ends.iter().any(|q| distance(*p, *q) < 1e-4))
                    {
                        return Err("Проём стены не является вертикальным прямоугольником".into());
                    }
                    let mut h = contour(id, Kind::WallOpening, ends, Some(parent.id));
                    h.placement.wall_opening_bottom_mm = lo
                        - parent
                            .placement
                            .bottom
                            .z(building.extent(element.storey_id));
                    h.placement.wall_opening_height_mm = hi - lo;
                    model::validate_candidate(std::slice::from_ref(&parent), &h)?;
                    crate::plan_trace::wall_openings::resolve(
                        &h,
                        &parent,
                        parent.placement.wall(building.extent(element.storey_id)),
                    )?;
                    Ok(h)
                } else {
                    let z = flat_z(&pts)?;
                    if (z - parent.placement.slab.z(building.extent(element.storey_id))).abs()
                        > 1e-4
                    {
                        return Err("Отверстие вне плоскости плиты".into());
                    }
                    let h = contour(id, Kind::Hole, ring(&pts), Some(parent.id));
                    model::validate_candidate(std::slice::from_ref(&parent), &h)?;
                    Ok(h)
                }
            })();
            match hole {
                Ok(mut h) => {
                    h.name = format!("Отверстие · {}", element.name);
                    building.contour_floors.insert(id, element.storey_id);
                    source.original_ids.insert(id, element.id);
                    contours.push(h);
                }
                Err(e) => {
                    source.needs_review = true;
                    source.warn(format!("ID {}: отверстие пропущено: {e}", element.id));
                }
            }
        }
    }
    if imported_elements == 0 {
        return Err("Не удалось восстановить ни одного физического элемента SPF. Текущая модель не изменена.".into());
    }
    for load in &raw.loads {
        source.needs_review |=
            load.additional_scalar_3_raw != 0. || load.additional_scalar_4_raw != 0.;
        let result = (|| -> Result<usize, String> {
            if load.moment {
                return Err("Знаки моментов TM22 ещё не подтверждены; момент пропущен".into());
            }
            if load.raw_flags & 0x0100_0000 != 0 {
                return Err("Способ задания специального штампа (интенсивность или суммарная сила) пока не подтверждён".into());
            }
            let &base = floors
                .get(&load.storey_id)
                .ok_or("Неизвестный этаж нагрузки")?;
            let &case = case_map
                .get(&load.case_id)
                .ok_or("Неизвестное загружение")?;
            let gamma = cases.iter().find(|c| c.id == case).unwrap().gamma_f;
            let norm = load.direction.iter().map(|v| v * v).sum::<f64>().sqrt();
            if !norm.is_finite() || (norm - 1.).abs() > 1e-6 {
                return Err("Не подтверждён единичный вектор направления нагрузки".into());
            }
            let z = flat_z(&load.points_m)?;
            let kind = match load.shape {
                reader::LoadShape::Point => Kind::LoadPoint,
                reader::LoadShape::Line => Kind::LoadLine,
                reader::LoadShape::Area => Kind::LoadArea,
            };
            if matches!(kind, Kind::LoadLine | Kind::LoadArea)
                && (load.intensity_1_tf - load.intensity_2_tf).abs()
                    > 1e-9 * load.intensity_1_tf.abs().max(1.)
            {
                return Err("Переменная интенсивность нагрузки пока не поддержана".into());
            }
            let mut added = 0;
            let mut staged = vec![];
            for axis in 0..3 {
                let value = load.intensity_1_tf
                    * load.direction[axis]
                    * gamma
                    * if axis == 2 { -1. } else { 1. };
                if !value.is_finite() {
                    return Err("Неконечная интенсивность".into());
                }
                if value == 0. {
                    continue;
                }
                let id = if added == 0 {
                    load.id
                } else {
                    next_id(&mut next)?
                };
                let mut c = contour(
                    id,
                    kind,
                    if kind == Kind::LoadArea {
                        ring(&load.points_m)
                    } else {
                        load.points_m.iter().map(xy).collect()
                    },
                    None,
                );
                let closed = kind == Kind::LoadArea
                    || (kind == Kind::LoadLine
                        && c.points.len() > 2
                        && distance(c.points[0], *c.points.last().unwrap()) < 1e-6);
                if closed && kind == Kind::LoadLine {
                    c.points.pop();
                }
                c.load = Some(LoadData {
                    direction: [Direction::X, Direction::Y, Direction::Z][axis],
                    moment: false,
                    additive: true,
                    name: load.name.clone(),
                    mesh_constraint: false,
                    case_id: case,
                    magnitude: Magnitude {
                        value,
                        units: options.units,
                    },
                    closed,
                });
                c.name = format!("{} · {}", load.name, ["X", "Y", "Z"][axis]);
                c.placement.slab = level(z, base);
                model::validate_candidate(&[], &c)?;
                let mut children = vec![];
                for pts in &load.holes_m {
                    if (flat_z(pts)? - z).abs() > 1e-4 {
                        return Err("Отверстие нагрузки вне её плоскости".into());
                    }
                    let mut h = contour(next_id(&mut next)?, Kind::LoadHole, ring(pts), Some(id));
                    h.load = c.load.clone();
                    model::validate_candidate(std::slice::from_ref(&c), &h)?;
                    children.push(h);
                }
                staged.push(c);
                staged.extend(children);
                added += 1;
            }
            for c in staged {
                building.contour_floors.insert(c.id, load.storey_id);
                source.original_ids.insert(c.id, load.id);
                contours.push(c);
            }
            Ok(added)
        })();
        match result {
            Ok(n) => imported_loads += usize::from(n > 0),
            Err(e) => source.warn(format!("Нагрузка ID {} «{}»: {e}", load.id, load.name)),
        }
    }
    let mut combinations = vec![];
    for combination in &raw.combinations {
        if matches!(combination.kind, reader::CombinationKind::Rsu) {
            source.warn(format!(
                "РСУ «{}» не является линейным сочетанием и не перенесено как РСН",
                combination.name
            ));
            continue;
        }
        let mut factors = cases.iter().map(|c| (c.id, 0.)).collect::<BTreeMap<_, _>>();
        for &(id, k) in &combination.factors {
            if !k.is_finite() {
                return Err("Неконечный коэффициент РСН".into());
            }
            let target = case_map.get(&id).ok_or("Неизвестное загружение в РСН")?;
            factors.insert(*target, k);
        }
        combinations.push(crate::plan_trace::load_combinations::Combination {
            id: combinations.len() as u64 + 1,
            name: combination.name.clone(),
            coefficients: factors,
            fixed_variant: None,
        });
    }
    if combinations.is_empty() {
        combinations.push(crate::plan_trace::load_combinations::Combination::new(
            1,
            cases.iter().map(|c| c.id),
        ));
    }
    source.needs_review |= imported_elements < raw.counts.recognized_elements
        || imported_loads < raw.counts.recognized_loads
        || raw.counts.skipped_openings > 0;
    source.summary=format!("Этажей: {}. Элементов: {imported_elements}/{}. Нагрузок: {imported_loads}/{}. Загружений: {}. РСН: {}. Требуют назначения жёсткости: {}.",building.floors.len(),raw.counts.recognized_elements,raw.counts.recognized_loads,cases.len(),combinations.len(),source.unresolved.len());
    source.summary.push_str(&format!(
        "\nПлиты: {} · стены: {} · балки: {} · колонны: {} · отверстия: {}.",
        contours.iter().filter(|c| c.kind == Kind::Slab).count(),
        contours.iter().filter(|c| c.kind == Kind::Support).count(),
        contours.iter().filter(|c| c.kind == Kind::Beam).count(),
        contours.iter().filter(|c| c.kind == Kind::Column).count(),
        contours
            .iter()
            .filter(|c| matches!(c.kind, Kind::Hole | Kind::WallOpening))
            .count()
    ));
    source.warn("Опоры, АЖТ, расчётная сетка, результаты и параметры подбора арматуры SPF не переносятся. Проверьте закрепления перед расчётом.");
    library.validate(&contours)?;
    building.validate()?;
    Ok(Recovered {
        contours,
        building,
        library,
        cases,
        combinations,
        source,
    })
}

impl App {
    pub(super) fn load_spf_path(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.spf_dialog.is_some() {
            return;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        crate::plan_trace::platform::spawn(move || {
            let result = crate::plan_trace::platform::read(path)
                .map_err(|e| e.to_string())
                .and_then(|bytes| reader::decode(&bytes))
                .map(Arc::new);
            let _ = tx.send(Event::Parsed(result));
            repaint.request_repaint();
        });
        self.spf_dialog = Some(Dialog {
            name,
            raw: None,
            prepared: None,
            job: Some(rx),
            units: None,
            prepared_options: None,
            error: String::new(),
            replace: false,
        });
    }
    pub(super) fn spf_import_button(&mut self, ui: &mut egui::Ui) {
        if ui.add_enabled(self.spf_dialog.is_none()&&self.lir_dialog.is_none()&&self.mesh_job.is_none()&&self.analysis_job.is_none()&&self.alternative_job.is_none()&&!self.pdf_busy(),egui::Button::new("Импорт САПФИР")).on_hover_text("Открыть SPF САПФИР 2021: этажи, элементы, материалы, загружения и распознанные нагрузки. Перед применением — отчёт импорта.").clicked() {
            if let Some(path)=rfd::FileDialog::new().add_filter("САПФИР", &["spf"]).pick_file(){self.load_spf_path(path,ui.ctx());}
        }
    }
    fn accept_spf(&mut self, recovered: Recovered, options: Options) {
        let mut next = App::default();
        next.saved_project_state = Some(vec![]);
        next.gravity = 9.80665;
        next.load_units = options.units;
        next.contours = recovered.contours;
        next.building = recovered.building;
        next.stiffnesses = recovered.library;
        next.load_cases = recovered.cases;
        next.active_load = next.load_cases[0].id;
        next.next_load = next.load_cases.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        next.combinations = recovered.combinations;
        next.active_combination = next.combinations[0].id;
        next.next_combination = next.combinations.len() as u64 + 1;
        next.next_id = next.contours.iter().map(|c| c.id).max().unwrap_or(0) + 1;
        next.spf_source = Some(recovered.source);
        next.support_height.enabled = true;
        next.support_height.automatic_building_bottom = false;
        next.support_height.automatic_building_top = false;
        next.spatial.enabled = true;
        next.show_results = false;
        next.show_result_values = false;
        next.show_loads = false;
        next.show_load_values = false;
        next.fit = true;
        next.sync_stiffness_sources();
        if let Some(source) = &mut next.spf_source {
            for (&id, record) in &mut source.unresolved {
                record.material_id = next.stiffnesses.material_id(id);
            }
            next.status = format!(
                "САПФИР: {} Показ нагрузок выключен. Откройте отчёт импорта.",
                source.summary
            );
        }
        self.invalidate_scene_buffers();
        next.mesh_generation = self.mesh_generation.wrapping_add(1);
        next.result_generation = self.result_generation.wrapping_add(1);
        next.started = self.started;
        next.perf = std::mem::take(&mut self.perf);
        *self = next;
    }
    pub(super) fn spf_import_window(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.spf_dialog.take() else {
            return;
        };
        if let Some(rx) = &dialog.job {
            match rx.try_recv() {
                Ok(event) => {
                    dialog.job = None;
                    match event {
                        Event::Parsed(Ok(raw)) => {
                            dialog.units = match raw.force_unit {
                                reader::ForceUnit::TonForce => Some(ForceUnits::TonForce),
                                reader::ForceUnit::KiloNewton => Some(ForceUnits::KiloNewton),
                                reader::ForceUnit::Unknown => None,
                            };
                            dialog.raw = Some(raw);
                        }
                        Event::Prepared(Ok(p)) => {
                            dialog.error.clear();
                            dialog.prepared = Some(p);
                        }
                        Event::Parsed(Err(e)) | Event::Prepared(Err(e)) => dialog.error = e,
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    dialog.job = None;
                    dialog.error = "Обработчик SPF завершился без результата".into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut open = true;
        let mut apply = false;
        egui::Window::new("Импорт САПФИР · SPF").id(egui::Id::unique("spf_import")).open(&mut open).resizable(true).default_width(650.).default_height(500.).show(ctx,|ui|{
            ui.label(&dialog.name);
            if dialog.job.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label("Чтение и подготовка SPF…");});}
            if let Some(raw)=&dialog.raw {
                ui.add(egui::Label::new(format!("САПФИР {} · этажей {} · конструкций распознано {}/{} · нагрузок {}/{}",raw.format_version,raw.storeys.len(),raw.counts.decoded_elements,raw.counts.recognized_elements,raw.counts.decoded_loads,raw.counts.recognized_loads)).wrap());
                let before=dialog.units;
                ui.add_enabled_ui(dialog.job.is_none(),|ui|{egui::ComboBox::from_label("Единицы нагрузок в исходном SPF").selected_text(dialog.units.map_or("Выберите единицы",ForceUnits::label)).show_ui(ui,|ui|{ui.selectable_value(&mut dialog.units,Some(ForceUnits::TonForce),"тс, тс/м, тс/м²");ui.selectable_value(&mut dialog.units,Some(ForceUnits::KiloNewton),"кН, кН/м, кН/м²");});});
                if before!=dialog.units{dialog.prepared=None;dialog.prepared_options=None;dialog.error.clear();}
                if dialog.units.is_none(){ui.colored_label(Color32::YELLOW,"Единицы нагрузок не удалось подтвердить по SPF. Укажите их перед импортом.");}
                ui.add(egui::Label::new("Исходные интенсивности × γf → расчётные нагрузки FEM. Объёмный вес × γf собственного веса. Моменты с неподтверждённым знаком не переносятся.").wrap());
            }
            if let Some(p)=&dialog.prepared {
                ui.separator();ui.add(egui::Label::new(&p.source.summary).wrap());
                if p.source.needs_review{ui.colored_label(Color32::YELLOW,"Есть пропуски или неоднозначные поля. После открытия проверьте отчёт импорта; до подтверждения проверки триангуляция недоступна.");}
                egui::ScrollArea::vertical().id_salt("spf_preview_notes").max_height(ui.available_height().max(130.)-90.).show(ui,|ui|{for note in &p.source.warnings {ui.add(egui::Label::new(note).wrap());}if p.source.omitted_warning_count>0{ui.label(format!("Других замечаний: {}",p.source.omitted_warning_count));}});
            }
            if !dialog.error.is_empty(){ui.colored_label(Color32::LIGHT_RED,&dialog.error);if dialog.raw.is_some()&&dialog.job.is_none()&&ui.button("Подготовить повторно").clicked(){dialog.prepared_options=None;dialog.error.clear();}}
            let nonempty=!self.contours.is_empty()||!self.underlays.is_empty()||self.drawing.is_some();
            if nonempty {ui.checkbox(&mut dialog.replace,"Заменить текущую модель результатом импорта");ui.small("Сохраните текущий проект, если он нужен. До применения он остаётся без изменений.");}
            if ui.add_enabled(dialog.prepared.is_some()&&dialog.job.is_none()&&self.mesh_job.is_none()&&self.analysis_job.is_none()&&self.alternative_job.is_none()&&!self.pdf_busy()&&(!nonempty||dialog.replace),egui::Button::new("Импортировать распознанные данные")).clicked(){apply=true;}
        });
        if apply {
            if let (Some(p), Some(units)) = (dialog.prepared.take(), dialog.units) {
                self.accept_spf(p, Options { units });
                return;
            }
        }
        if !open {
            return;
        }
        if dialog.job.is_none() {
            if let (Some(raw), Some(units)) = (&dialog.raw, dialog.units) {
                let options = Options { units };
                if dialog.prepared_options != Some(options) {
                    dialog.prepared_options = Some(options);
                    let raw = Arc::clone(raw);
                    let name = dialog.name.clone();
                    let (tx, rx) = mpsc::channel();
                    let repaint = ctx.clone();
                    crate::plan_trace::platform::spawn(move || {
                        let _ = tx.send(Event::Prepared(recover(&raw, &name, options)));
                        repaint.request_repaint();
                    });
                    dialog.job = Some(rx);
                }
            }
        }
        if dialog.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.spf_dialog = Some(dialog);
    }
    pub(super) fn spf_stiffness_check(&self) -> Result<(), String> {
        let Some(source) = &self.spf_source else {
            return Ok(());
        };
        if source.needs_review {
            return Err(
                "САПФИР: проверьте пропуски и подтвердите проверку в отчёте импорта левой панели"
                    .into(),
            );
        }
        let mut blocked = vec![];
        let mut by_section = BTreeMap::<u64, Vec<&Unresolved>>::new();
        for r in source.unresolved.values() {
            by_section.entry(r.section).or_default().push(r);
        }
        for c in &self.contours {
            let records = if matches!(c.kind, Kind::Slab | Kind::Support) {
                let Some(record) = source.unresolved.get(&c.id) else {
                    continue;
                };
                vec![record]
            } else {
                let Some(records) = self
                    .stiffnesses
                    .assignments
                    .get(&c.id)
                    .and_then(|s| by_section.get(s))
                else {
                    continue;
                };
                records.clone()
            };
            let invalid_variant =
                (0..=usize::from(self.stiffnesses.alternative_enabled)).any(|variant| {
                    let Some(entry) = self.stiffnesses.resolved_entry_for(c.id, variant) else {
                        return true;
                    };
                    records.iter().any(|r| {
                        (r.dimensions_unknown
                            && (entry.family.is_plate() || entry.width_mm == r.width_mm)
                            && entry.material.thickness_mm == r.material.thickness_mm)
                            || (r.material_unknown
                                && entry.material.e_mpa == r.material.e_mpa
                                && entry.material.nu == r.material.nu
                                && entry.material.weight == r.material.weight
                                && self.stiffnesses.material_id(c.id) == r.material_id)
                    })
                });
            if invalid_variant {
                blocked.push(c.id);
            }
        }
        if blocked.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "САПФИР: назначьте подтверждённые сечения/материалы объектам {}{}",
                blocked
                    .iter()
                    .take(12)
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                if blocked.len() > 12 {
                    format!(" и ещё {}", blocked.len() - 12)
                } else {
                    String::new()
                }
            ))
        }
    }
    pub(super) fn spf_source_controls(&mut self, ui: &mut egui::Ui) {
        let Some(source) = &mut self.spf_source else {
            return;
        };
        egui::CollapsingHeader::new("САПФИР · отчёт импорта").show(ui,|ui|{
            ui.add(egui::Label::new(&source.name).wrap());ui.add(egui::Label::new(&source.summary).wrap());
            egui::ScrollArea::vertical().id_salt("spf_import_report").max_height(220.).show(ui,|ui|{for note in &source.warnings{ui.add(egui::Label::new(note).wrap());}if source.omitted_warning_count>0{ui.label(format!("Ещё замечаний: {}",source.omitted_warning_count));}});
            egui::CollapsingHeader::new("Замечания по причинам").show(ui,|ui|{for (reason,count) in &source.warning_groups {ui.add(egui::Label::new(format!("{count}: {reason}")).wrap());}});
            if source.needs_review&&ui.button("Подтвердить проверку импорта").on_hover_text("Подтверждайте после сверки и исправления схемы. Нераспознанные сечения требуют отдельного назначения.").clicked(){source.needs_review=false;}
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(x: f64, y: f64, z: f64) -> reader::Point3 {
        reader::Point3 { x, y, z }
    }
    fn profile(w: f64, h: f64) -> reader::Section {
        reader::Section {
            outer_m: vec![
                [-w / 2., -h / 2.],
                [w / 2., -h / 2.],
                [w / 2., h / 2.],
                [-w / 2., h / 2.],
            ],
        }
    }
    fn fixture() -> reader::Project {
        let make = |id, name: &str, geometry| reader::Element {
            id,
            storey_id: 7,
            name: name.into(),
            material_guid: Some("concrete".into()),
            geometry,
            source_offset: 0,
        };
        reader::Project {
            format_version: "11.1.3.103".into(),
            force_unit: reader::ForceUnit::TonForce,
            storeys: vec![
                reader::Storey {
                    id: 7,
                    name: "Подвал".into(),
                    base_elevation_m: -3.,
                    elevation_m: -3.,
                    height_m: 3.,
                    source_object_count: 4,
                },
                reader::Storey {
                    id: 8,
                    name: "Первый этаж".into(),
                    base_elevation_m: 0.,
                    elevation_m: 0.,
                    height_m: 3.,
                    source_object_count: 0,
                },
            ],
            materials: vec![reader::Material {
                id: 1,
                guid: "concrete".into(),
                name: "Бетон".into(),
                e_mpa: 30000.,
                poisson: 0.2,
                density_kg_m3: 2500.,
                thermal_expansion_per_k: 1.5e-5,
            }],
            elements: vec![
                make(
                    10,
                    "Плита",
                    reader::Geometry::Slab {
                        outer: vec![
                            p(0., 0., -3.),
                            p(6., 0., -3.),
                            p(6., 4., -3.),
                            p(0., 4., -3.),
                        ],
                        holes: vec![vec![
                            p(2., 1., -3.),
                            p(3., 1., -3.),
                            p(3., 2., -3.),
                            p(2., 2., -3.),
                        ]],
                        thickness_m: 0.2,
                    },
                ),
                make(
                    11,
                    "Стена",
                    reader::Geometry::Wall {
                        axis: vec![p(0., 0., -3.), p(6., 0., -3.)],
                        bottom_m: -3.,
                        top_m: 0.,
                        thickness_m: 0.18,
                        openings: vec![vec![
                            p(1., 0., -2.),
                            p(2., 0., -2.),
                            p(2., 0., -1.),
                            p(1., 0., -1.),
                        ]],
                    },
                ),
                make(
                    12,
                    "Колонна",
                    reader::Geometry::Column {
                        axis: [p(6., 0., -3.), p(6., 0., 0.)],
                        section: Some(profile(0.4, 0.6)),
                    },
                ),
                make(
                    13,
                    "Наклонная балка",
                    reader::Geometry::Beam {
                        axis: vec![p(0., 4., -3.), p(6., 4., -2.)],
                        section: Some(profile(0.2, 0.4)),
                    },
                ),
            ],
            load_cases: vec![
                reader::LoadCase {
                    id: 1,
                    name: "Собственный вес".into(),
                    safety_factor: 1.2,
                    action_type_raw: 4,
                },
                reader::LoadCase {
                    id: 68,
                    name: "Полезная".into(),
                    safety_factor: 1.5,
                    action_type_raw: 0x200000,
                },
            ],
            combinations: vec![reader::Combination {
                name: "Рабочее сочетание".into(),
                kind: reader::CombinationKind::Rsn,
                factors: vec![(68, 1.3)],
            }],
            loads: vec![],
            warnings: vec![],
            counts: reader::Counts {
                recognized_elements: 4,
                decoded_elements: 4,
                recognized_openings: 2,
                decoded_openings: 2,
                ..Default::default()
            },
        }
    }
    fn load(
        id: u64,
        shape: reader::LoadShape,
        points: Vec<reader::Point3>,
        q: f64,
        dir: [f64; 3],
    ) -> reader::Load {
        reader::Load {
            id,
            storey_id: 7,
            owner_id: None,
            name: format!("Нагрузка {id}"),
            case_id: 68,
            shape,
            moment: false,
            intensity_1_tf: q,
            intensity_2_tf: q,
            direction: dir,
            points_m: points,
            holes_m: vec![],
            raw_flags: 0,
            additional_scalar_3_raw: 0.,
            additional_scalar_4_raw: 0.,
        }
    }
    #[test]
    fn physical_geometry_holes_levels_sections_and_case_mapping_are_preserved() {
        let r = recover(
            &fixture(),
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        assert_eq!(r.building.floors.len(), 2);
        assert_eq!(r.contours.len(), 6);
        assert_eq!(r.building.floors[0].name, "Подвал");
        let find = |id| r.contours.iter().find(|c| c.id == id).unwrap();
        assert_eq!(find(13).placement.beam_z_mm, Some(vec![-3000., -2000.]));
        assert_eq!(find(12).placement.top.z(r.building.extent(7)), 0.);
        let hole = r.contours.iter().find(|c| c.kind == Kind::Hole).unwrap();
        assert_eq!(hole.parent, Some(10));
        let opening = r
            .contours
            .iter()
            .find(|c| c.kind == Kind::WallOpening)
            .unwrap();
        assert_eq!(opening.placement.wall_opening_bottom_mm, 1000.);
        assert_eq!(opening.placement.wall_opening_height_mm, 1000.);
        let column = r.library.resolved_entry(12).unwrap();
        assert_eq!(column.width_mm, 400.);
        assert_eq!(column.material.thickness_mm, 600.);
        assert_eq!(r.combinations[0].coefficients[&1], 0.);
        assert_eq!(r.combinations[0].coefficients[&2], 1.3);
        assert!(r.source.unresolved.is_empty());
        assert!(!r.source.needs_review);
    }
    #[test]
    fn characteristic_vectors_and_automatic_weight_recover_both_design_and_normative_values() {
        let mut raw = fixture();
        raw.loads.push(load(
            20,
            reader::LoadShape::Point,
            vec![p(1., 1., -3.)],
            10.,
            [0.6, 0., -0.8],
        ));
        raw.counts.recognized_loads = 1;
        let r = recover(
            &raw,
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        let forces = r
            .contours
            .iter()
            .filter_map(|c| c.load.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(forces.len(), 2);
        assert_eq!(
            forces
                .iter()
                .find(|l| l.direction == Direction::X)
                .unwrap()
                .magnitude
                .value,
            9.
        );
        assert_eq!(
            forces
                .iter()
                .find(|l| l.direction == Direction::Z)
                .unwrap()
                .magnitude
                .value,
            12.
        );
        let normalized = crate::plan_trace::load_combinations::Variant::Normative
            .weight(&r.cases[1], 1.)
            .unwrap();
        assert_eq!(forces[0].magnitude.value * normalized, 6.);
        let density = r.library.resolved_entry(10).unwrap().material.weight.value;
        assert!((density - 3.).abs() < 1e-12);
        let own_normal = crate::plan_trace::load_combinations::Variant::Normative
            .weight(&r.cases[0], 1.)
            .unwrap();
        assert!((density * own_normal - 2.5).abs() < 1e-12);
        let ids = r.contours.iter().map(|c| c.id).collect::<BTreeSet<_>>();
        assert_eq!(ids.len(), r.contours.len());
        assert!(
            r.source
                .original_ids
                .values()
                .filter(|id| **id == 20)
                .count()
                == 2
        );
    }
    #[test]
    fn varying_lines_moments_and_trapezoid_openings_are_reported_without_fabrication() {
        let mut raw = fixture();
        let mut line = load(
            20,
            reader::LoadShape::Line,
            vec![p(0., 0., -3.), p(6., 0., -3.)],
            2.,
            [0., 0., -1.],
        );
        line.intensity_2_tf = 3.;
        raw.loads.push(line);
        let mut moment = load(
            21,
            reader::LoadShape::Point,
            vec![p(1., 1., -3.)],
            1.,
            [1., 0., 0.],
        );
        moment.moment = true;
        raw.loads.push(moment);
        let mut stamp = load(
            22,
            reader::LoadShape::Area,
            vec![
                p(0., 0., -3.),
                p(2., 0., -3.),
                p(2., 2., -3.),
                p(0., 2., -3.),
            ],
            2.,
            [0., 0., -1.],
        );
        stamp.raw_flags = 0x0100_0000;
        raw.loads.push(stamp.clone());
        stamp.id = 23;
        stamp.raw_flags = 0;
        stamp.intensity_2_tf = 3.;
        raw.loads.push(stamp);
        raw.counts.recognized_loads = 4;
        if let reader::Geometry::Wall { openings, .. } = &mut raw.elements[1].geometry {
            openings[0][2].x += 0.5;
        }
        let r = recover(
            &raw,
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        assert!(!r
            .contours
            .iter()
            .any(|c| c.kind.is_load() || c.kind == Kind::WallOpening));
        assert!(r.source.needs_review);
        assert!(r.source.warnings.iter().any(|n| n.contains("Переменная")));
        assert!(r.source.warnings.iter().any(|n| n.contains("TM22")));
        assert!(r.source.warnings.iter().any(|n| n.contains("штампа")));
        assert!(r
            .source
            .warnings
            .iter()
            .any(|n| n.contains("прямоугольником")));
    }
    #[test]
    fn unresolved_section_cannot_be_bypassed_by_copying_or_archive_roundtrip() {
        let mut raw = fixture();
        if let reader::Geometry::Column { section, .. } = &mut raw.elements[2].geometry {
            *section = None;
        }
        let r = recover(
            &raw,
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        let mut app = App::default();
        app.accept_spf(
            r,
            Options {
                units: ForceUnits::TonForce,
            },
        );
        assert!(app.spf_stiffness_check().is_err());
        let mut copy = app.contours.iter().find(|c| c.id == 12).unwrap().clone();
        copy.id = 999;
        app.contours.retain(|c| c.id != 12);
        app.contours.push(copy);
        let section = app.stiffnesses.assignments.remove(&12).unwrap();
        app.stiffnesses.assignments.insert(999, section);
        app.building.contour_floors.remove(&12);
        app.building.contour_floors.insert(999, 7);
        app.next_id = 1000;
        app.sync_stiffness_sources();
        assert!(app.spf_stiffness_check().is_err());
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let project: project_ui::Project = serde_json::from_slice(&bytes).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(project, PathBuf::from("test.slab.zip"))
            .unwrap();
        assert!(restored.spf_stiffness_check().is_err());
        restored.stiffnesses.assignments.insert(999, 4);
        restored.sync_stiffness_sources();
        assert!(restored.spf_stiffness_check().is_ok());
    }
    #[test]
    fn duplicate_floor_levels_fail_without_replacing_the_live_app() {
        let mut raw = fixture();
        raw.storeys[1].elevation_m = -3.;
        raw.storeys[1].base_elevation_m = -3.;
        raw.storeys[1].source_object_count = 1;
        assert!(recover(
            &raw,
            "bad.spf",
            Options {
                units: ForceUnits::TonForce
            }
        )
        .is_err());
        let mut other = fixture();
        other.load_cases.push(reader::LoadCase {
            id: 69,
            name: "Другой собственный вес".into(),
            safety_factor: 1.1,
            action_type_raw: 4,
        });
        assert!(recover(
            &other,
            "bad.spf",
            Options {
                units: ForceUnits::TonForce
            }
        )
        .err()
        .unwrap()
        .contains("разными γf"));
    }
    #[test]
    fn only_an_empty_coincident_native_placeholder_is_removed() {
        let mut raw = fixture();
        raw.storeys.push(reader::Storey {
            id: 100,
            name: "Служебный пустой".into(),
            base_elevation_m: -3.,
            elevation_m: -3.,
            height_m: 3.,
            source_object_count: 0,
        });
        let r = recover(
            &raw,
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        assert_eq!(r.building.floors.len(), 2);
        assert!(r.building.floors.iter().all(|f| f.id != 100));
        assert!(r
            .source
            .warnings
            .iter()
            .any(|w| w.contains("Служебный пустой")));
        assert!(r.building.floors.iter().any(|f| f.id == 8));
    }
    #[test]
    fn opening_outside_parent_height_is_reported_before_applying_import() {
        let mut raw = fixture();
        if let reader::Geometry::Wall { openings, .. } = &mut raw.elements[1].geometry {
            for p in &mut openings[0] {
                p.z += 20.;
            }
        }
        let recovered = recover(
            &raw,
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        assert!(!recovered
            .contours
            .iter()
            .any(|c| c.kind == Kind::WallOpening));
        assert!(recovered
            .source
            .warnings
            .iter()
            .any(|w| w.contains("полностью вне высоты")));
        let mut app = App::default();
        app.accept_spf(
            recovered,
            Options {
                units: ForceUnits::TonForce,
            },
        );
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&bytes).unwrap(),
                PathBuf::from("test.slab.zip"),
            )
            .unwrap();
    }
    #[test]
    fn unsupported_short_wall_cannot_break_the_whole_spatial_scene() {
        let mut raw = fixture();
        if let reader::Geometry::Wall {
            bottom_m, top_m, ..
        } = &mut raw.elements[1].geometry
        {
            *top_m = *bottom_m + 0.05;
        }
        let recovered = recover(
            &raw,
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        assert!(!recovered
            .contours
            .iter()
            .any(|c| matches!(c.kind, Kind::Support | Kind::WallOpening)));
        assert!(recovered
            .source
            .warnings
            .iter()
            .any(|w| w.contains("100 мм")));
        let mut app = App::default();
        app.accept_spf(
            recovered,
            Options {
                units: ForceUnits::TonForce,
            },
        );
        let scene =
            spatial_ui::building_source_scene(&app.contours, &app.support_height, &app.building)
                .unwrap();
        assert!(!scene.surfaces.is_empty());
    }
    #[test]
    fn analytical_storey_metadata_does_not_translate_physical_geometry_or_loads() {
        let mut raw = fixture();
        raw.loads.push(load(
            20,
            reader::LoadShape::Point,
            vec![p(1., 1., -3.)],
            2.,
            [0., 0., -1.],
        ));
        raw.counts.recognized_loads = 1;
        let baseline = recover(
            &raw,
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        raw.storeys[0].elevation_m += 0.75;
        let shifted = recover(
            &raw,
            "test.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        assert_eq!(shifted.building.floors[0].elevation_mm, -3000.);
        assert_eq!(
            serde_json::to_value(&baseline.contours).unwrap(),
            serde_json::to_value(&shifted.contours).unwrap()
        );
        assert_eq!(
            shifted.source.source_floor_analytical_elevations_mm[&7],
            -2250.
        );
    }
    #[test]
    #[ignore = "requires MINI_FEM_SPF_FIXTURE"]
    fn opt_in_spf_application_import_uses_no_external_reader() {
        let path = std::env::var("MINI_FEM_SPF_FIXTURE").expect("set MINI_FEM_SPF_FIXTURE");
        let bytes = std::fs::read(path).unwrap();
        let raw = reader::decode(&bytes).unwrap();
        let r = recover(
            &raw,
            "actual.spf",
            Options {
                units: ForceUnits::TonForce,
            },
        )
        .unwrap();
        assert!(!r.contours.is_empty());
        eprintln!("{}", r.source.summary);
        for (reason, count) in &r.source.warning_groups {
            eprintln!("{count}: {reason}");
        }
        assert!(raw
            .storeys
            .iter()
            .filter(|f| f.source_object_count > 0)
            .all(|f| r.building.floors.iter().any(|g| g.id == f.id)));
        let mut app = App::default();
        app.accept_spf(
            r,
            Options {
                units: ForceUnits::TonForce,
            },
        );
        assert!(app.spatial.enabled);
        assert!(!app.show_loads && !app.show_load_values);
        assert!(app.spf_source.is_some());
        let scene =
            spatial_ui::building_source_scene(&app.contours, &app.support_height, &app.building)
                .unwrap();
        assert!(!scene.surfaces.is_empty());
        if let Ok(path) = std::env::var("MINI_FEM_SPF_OUTPUT") {
            app.write_soil_project(std::path::Path::new(&path)).unwrap();
            let mut restored = App::default();
            restored.load_project_path(path.into()).unwrap();
            assert_eq!(restored.contours.len(), app.contours.len());
        }
        let data = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let project: project_ui::Project = serde_json::from_slice(&data).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(project, PathBuf::from("actual.slab.zip"))
            .unwrap();
        assert_eq!(restored.contours.len(), app.contours.len());
    }
}
