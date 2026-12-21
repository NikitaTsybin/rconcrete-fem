use super::*;
#[cfg(test)]
#[path = "editing_view_copy_tests.rs"]
mod editing_view_copy_tests;
use crate::plan_trace::fem::element::Material;
use crate::plan_trace::stiffness::{Design, Entry, NamedMaterial};
use rstar::{primitives::GeomWithData, RTree, AABB};
use std::collections::{BTreeMap, BTreeSet};
const PREFIX: &str = "mini-fem-slab-objects-v1\n";

#[cfg(test)]
mod space_type_copy_tests {
    use super::*;
    #[test]
    fn space_copy_imports_shared_types_maps_cases_and_undo_does_not_leave_copies() {
        let mut source = App::new_project();
        source.building.enabled = true;
        source.load_cases[0].name = "Нагрузка помещений".into();
        let type_id = source.spaces.data.add("Офис".into());
        source
            .spaces
            .data
            .types
            .get_mut(&type_id)
            .unwrap()
            .loads
            .push(spaces::AreaLoad {
                id: 1,
                case: Some(source.load_cases[0].id),
                magnitude: crate::plan_trace::loads::Magnitude {
                    value: 0.24,
                    units: crate::plan_trace::loads::ForceUnits::TonForce,
                },
            });
        source.begin(Kind::Space);
        source.choose_tool(Tool::Rectangle);
        source.sketch_click([0., 0.], false);
        source.sketch_click([4000., 3000.], false);
        source.cancel();
        source.contours[0].placement.space_type_id = Some(type_id);
        source.select_only(Some(source.contours[0].id));
        let bundle = source.copy_bundle().unwrap();
        let mut target = App::new_project();
        target.building.enabled = true;
        target.spaces.data.add("Другой тип".into());
        target.load_cases[0].name = "Другое загружение".into();
        let mut case = crate::plan_trace::loads::LoadCase::new(7);
        case.name = "Нагрузка помещений".into();
        target.load_cases.push(case);
        target.start_paste(bundle.clone(), None).unwrap();
        target.commit_paste([10000., 0.]).unwrap();
        target.sync_space_loads().unwrap();
        let assigned = target
            .contours
            .iter()
            .find(|c| c.kind == Kind::Space)
            .unwrap()
            .placement
            .space_type_id
            .unwrap();
        assert_ne!(assigned, type_id);
        assert_eq!(target.spaces.data.types[&assigned].loads[0].case, Some(7));
        target.start_paste(bundle, None).unwrap();
        target.commit_paste([20000., 0.]).unwrap();
        target.sync_space_loads().unwrap();
        assert_eq!(target.spaces.data.types.len(), 2);
        assert_eq!(
            target
                .contours
                .iter()
                .filter(|c| c.kind == Kind::Space)
                .count(),
            2
        );
        target.undo();
        target.sync_space_loads().unwrap();
        assert_eq!(
            target
                .contours
                .iter()
                .filter(|c| c.kind == Kind::Space)
                .count(),
            1
        );
        target.undo();
        target.sync_space_loads().unwrap();
        assert!(target.contours.is_empty());
        assert_eq!(target.spaces.data.types.len(), 1);
    }
}

#[cfg(test)]
mod common_axis_copy_tests {
    use super::*;
    #[test]
    fn axis_copy_is_global_and_duplicate_detection_ignores_active_floor() {
        let mut app = App::default();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.begin(Kind::Axis);
        app.sketch_click([0., 0.], false);
        app.sketch_click([4000., 0.], false);
        app.cancel();
        app.sync_building_objects();
        app.select_only(Some(app.contours[0].id));
        let bundle = app.copy_bundle().unwrap();
        assert!(bundle.source_floor.is_none());
        let base = bundle.base;
        app.change_floor(2);
        app.start_paste(bundle.clone(), None).unwrap();
        app.commit_paste(base).unwrap();
        assert_eq!(app.contours.len(), 1);
        app.start_paste(bundle, None).unwrap();
        app.commit_paste([base[0] + 1000., base[1] + 500.]).unwrap();
        app.sync_building_objects();
        assert_eq!(app.contours.len(), 2);
        assert!(app.building.contour_floors.is_empty());
        assert!(app
            .contours
            .iter()
            .all(|c| app.source_heights(c) == vec![3000.]));
        app.undo();
        assert_eq!(app.contours.len(), 1);
    }
}
const PASTE_TOLERANCE_MM: f64 = crate::plan_trace::building_mesh::WELD_TOLERANCE_MM;

#[cfg(test)]
mod wall_opening_copy_tests {
    use super::*;
    fn fixture() -> App {
        let mut app = App::default();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let wall:Contour=serde_json::from_value(serde_json::json!({"id":1,"kind":"Support",
            "points":[[10.,20.],[3010.,4020.]],"parent":null,"support_open":true,"load":null,"refinement":null,"curves":[]})).unwrap();
        let mut hole = wall.clone();
        hole.id = 2;
        hole.kind = Kind::WallOpening;
        hole.parent = Some(1);
        hole.points = vec![[610., 820.], [1210., 1620.]];
        hole.placement.wall_opening_bottom_mm = 500.;
        hole.placement.wall_opening_height_mm = 1000.;
        app.contours = vec![wall, hole];
        app.next_id = 3;
        app.sync_building_objects();
        app.sync_stiffness_sources();
        app
    }
    #[test]
    fn wall_opening_copies_with_wall_and_rebinds_alone_on_target_storey() {
        let mut app = fixture();
        app.select_only(Some(1));
        let before = app.contours.clone();
        let bundle = app.copy_bundle().unwrap();
        assert_eq!(bundle.contours.len(), 2);
        let decoded = Bundle::read(&bundle.text().unwrap()).unwrap().unwrap();
        app.building.active = 2;
        app.paste_bundle(decoded, None).unwrap();
        assert_eq!(app.contours.len(), 4);
        assert_eq!(app.contours[3].parent, Some(app.contours[2].id));
        assert_eq!(app.building.owner(app.contours[3].id), 2);
        app.undo();
        assert_eq!(app.contours, before);
        let mut target = app.contours[0].clone();
        target.id = 3;
        app.contours.push(target);
        app.building.contour_floors.insert(3, 2);
        app.next_id = 4;
        app.building.active = 1;
        app.select_only(Some(2));
        let bundle = app.copy_bundle().unwrap();
        assert_eq!(bundle.contours.len(), 1);
        let bundle = Bundle::read(&bundle.text().unwrap()).unwrap().unwrap();
        app.building.active = 2;
        let before = app.contours.clone();
        app.paste_bundle(bundle, Some(3)).unwrap();
        assert_eq!(app.contours.len(), 4);
        assert_eq!(app.contours[3].parent, Some(3));
        model::validate_candidate(&app.contours, &app.contours[3]).unwrap();
        app.undo();
        assert_eq!(app.contours, before);
    }

    #[test]
    fn wall_opening_clipboard_ghost_uses_preview_host_and_target_storey_heights() {
        let mut app = fixture();
        app.contours[0].placement.bottom.offset_mm = 200.;
        app.contours[0].placement.top.offset_mm = -100.;
        app.select_only(Some(1));
        let bundle = app.copy_bundle().unwrap();
        let preview = bundle
            .moved([bundle.base[0] + 500., bundle.base[1] - 250.])
            .unwrap();
        app.building.active = 2;
        let face = app
            .clipboard_wall_opening_face(&preview[1], Some(&preview[0]), None)
            .unwrap();
        assert_eq!(face[0], [1110., 570., 3700.]);
        assert_eq!(face[2], [1710., 1370., 4700.]);
        let mut target = preview[0].clone();
        target.id = 3;
        target.placement.bottom.offset_mm = 700.;
        app.contours.push(target);
        app.building.contour_floors.insert(3, 2);
        let face = app
            .clipboard_wall_opening_face(&preview[1], None, Some(3))
            .unwrap();
        assert_eq!(face[0], [1110., 570., 4200.]);
        assert_eq!(face[2], [1710., 1370., 5200.]);
        assert_eq!(app.source_heights(&app.contours[0]), vec![200., 2900.]);
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct CopiedMaterial {
    material: NamedMaterial,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<[u8; 3]>,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Bundle {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    world_heights: BTreeMap<u64, Vec<f64>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    world_floors: BTreeMap<u64, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view_base: Option<[f64; 3]>,
    #[serde(default)]
    space_types: BTreeMap<u64, spaces::SpaceType>,
    #[serde(default)]
    space_cases: BTreeMap<u64, String>,
    #[serde(default)]
    source_floor: Option<u64>,
    #[serde(default)]
    preserve_load_cases: bool,
    contours: Vec<Contour>,
    materials: BTreeMap<u64, Material>,
    #[serde(default)]
    properties: BTreeMap<u64, Entry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    named_materials: BTreeMap<u64, CopiedMaterial>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    named_designs: BTreeMap<u64, Design>,
    base: Point,
}
#[derive(Clone)]
pub(super) struct Pending {
    repeat: bool,
    bundle: Bundle,
    parent: Option<u64>,
}
pub(super) enum Operation {
    Base(Pending),
    Place(Pending),
}
struct PastePlan {
    owners: BTreeMap<u64, u64>,
    space_types: Option<spaces::Data>,
    contours: Vec<Contour>,
    map: BTreeMap<u64, u64>,
    duplicates: BTreeMap<u64, u64>,
    floor: u64,
    next_id: u64,
}
impl Bundle {
    fn column_outline(&self, c: &Contour) -> Option<[Point; 4]> {
        if c.kind != Kind::Column {
            return None;
        }
        let entry = self.properties.get(&c.id)?;
        let section = crate::plan_trace::fem::beam::Section {
            material: entry.material,
            width_mm: entry.width_mm,
        };
        Some(crate::plan_trace::columns::section_corners(c, &section))
    }
    fn text(&self) -> Result<String, String> {
        if self.contours.len() > 10000 {
            return Err("Слишком много объектов для буфера".into());
        }
        serde_json::to_string(self)
            .map_err(|e| e.to_string())
            .and_then(|s| {
                if s.len() > 8 * 1024 * 1024 {
                    Err("Слишком большой буфер объектов".into())
                } else {
                    Ok(format!("{PREFIX}{s}"))
                }
            })
    }
    fn read(text: &str) -> Result<Option<Self>, String> {
        let Some(json) = text.strip_prefix(PREFIX) else {
            return Ok(None);
        };
        if json.len() > 8 * 1024 * 1024 {
            return Err("Слишком большой буфер объектов".into());
        }
        let mut data: Self =
            serde_json::from_str(json).map_err(|e| format!("Буфер объектов: {e}"))?;
        if data
            .view_base
            .is_some_and(|p| p.iter().any(|v| !v.is_finite() || v.abs() > 1e12))
            || data.world_heights.iter().any(|(id, z)| {
                !data.contours.iter().any(|c| c.id == *id)
                    || z.is_empty()
                    || z.len() > 2
                    || z.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
            })
        {
            return Err("Некорректные пространственные отметки буфера".into());
        }
        if data.contours.is_empty()
            || data.contours.len() > 10000
            || data.base.iter().any(|v| !v.is_finite())
        {
            return Err("Некорректный буфер объектов".into());
        }
        let mut ids = BTreeSet::new();
        for c in &mut data.contours {
            if c.id == 0
                || c.id == u64::MAX
                || !ids.insert(c.id)
                || c.points.len() > 4096
                || c.curves.len() > 4096
                || c.points.iter().flatten().any(|v| !v.is_finite())
                || c.curves
                    .iter()
                    .any(|curve| matches!(curve,Curve::Spline{controls,..} if controls.len()>512))
                || c.kind.is_load() != c.load.is_some()
                || (matches!(c.kind, Kind::MeshRegion | Kind::Punching) && c.refinement.is_none())
                || (!matches!(c.kind, Kind::MeshRegion | Kind::Punching | Kind::Auxiliary)
                    && c.refinement.is_some())
                || (!matches!(
                    c.kind,
                    Kind::Hole
                        | Kind::WallOpening
                        | Kind::MeshRegion
                        | Kind::LoadHole
                        | Kind::Punching
                ) && c.parent.is_some())
            {
                return Err("Некорректная геометрия в буфере".into());
            }
            if !c.column_angle.is_finite() {
                return Err("Некорректный угол колонны в буфере".into());
            }
            c.rebuild()?;
        }
        for (id, m) in &data.materials {
            if !data
                .contours
                .iter()
                .any(|c| c.id == *id && c.kind == Kind::Slab)
            {
                return Err("Материал без плиты в буфере".into());
            }
            m.validate()?;
        }
        for (id, e) in &data.properties {
            if !data.contours.iter().any(|c| {
                c.id == *id
                    && matches!(
                        c.kind,
                        Kind::Slab | Kind::Support | Kind::Beam | Kind::Column
                    )
            }) || e.name.trim().is_empty()
                || e.name.len() > 1024
            {
                return Err("Некорректная жёсткость в буфере".into());
            }
            e.material.validate()?;
            e.reinforcement.validate_source()?;
        }
        for (id, copied) in &data.named_materials {
            let m = &copied.material;
            if !data.properties.contains_key(id)
                || m.concrete.is_some_and(|c| {
                    ![c.factor, c.alternative_factor]
                        .into_iter()
                        .all(|value| value.is_finite() && value > 0.)
                })
            {
                return Err("Некорректный именованный материал в буфере".into());
            }
            for elastic in [m.primary, m.alternative] {
                Material {
                    e_mpa: elastic.e_mpa,
                    nu: elastic.nu,
                    weight: elastic.rho,
                    ..Default::default()
                }
                .validate()?;
            }
        }
        if !data.named_designs.is_empty() {
            let kinds = data
                .contours
                .iter()
                .map(|c| (c.id, c.kind))
                .collect::<BTreeMap<_, _>>();
            for (id, design) in &data.named_designs {
                let compatible = kinds.get(id).is_some_and(|kind| match kind {
                    Kind::Slab | Kind::Support => !design.bar,
                    Kind::Beam | Kind::Column => design.bar,
                    _ => false,
                });
                if !compatible || !data.properties.contains_key(id) {
                    return Err("Некорректное конструирование в буфере".into());
                }
                design.settings.validate_source()?;
            }
        }
        for c in &data.contours {
            if c.parent.is_some_and(|id| {
                data.contours.iter().any(|p| {
                    p.id == id
                        && p.kind
                            != if c.kind == Kind::LoadHole {
                                Kind::LoadArea
                            } else if c.kind == Kind::WallOpening {
                                Kind::Support
                            } else {
                                Kind::Slab
                            }
                })
            }) {
                return Err("Некорректная связь вложенного объекта".into());
            }
            if c.kind == Kind::WallOpening {
                if c.parent.is_none_or(|id| id == 0 || id == u64::MAX)
                    || c.points.len() != 2
                    || !c.curves.is_empty()
                {
                    return Err(
                        "Отверстие стены в буфере должно иметь родителя и две точки ширины".into(),
                    );
                }
                if (c.points[0][0] - c.points[1][0]).hypot(c.points[0][1] - c.points[1][1])
                    <= PASTE_TOLERANCE_MM
                {
                    return Err("Отверстие стены: ширина должна быть положительной".into());
                }
                if data.contours.iter().any(|p| Some(p.id) == c.parent) {
                    model::validate_candidate(&data.contours, c)?;
                }
            } else if matches!(c.kind, Kind::Hole | Kind::MeshRegion | Kind::LoadHole) {
                if c.parent.is_none_or(|id| id == 0 || id == u64::MAX) {
                    return Err("Не задана плита вложенного объекта".into());
                }
                model::valid(&c.points)?;
                if c.refinement
                    .as_ref()
                    .is_some_and(|r| !r.size.is_finite() || r.size < 100.)
                {
                    return Err("Некорректный размер КЭ в буфере".into());
                }
            } else {
                model::validate_candidate(&data.contours, c)?;
            }
        }
        Ok(Some(data))
    }
    fn moved(&self, target: Point) -> Result<Vec<Contour>, String> {
        if target.iter().any(|v| !v.is_finite()) {
            return Err("Некорректная точка вставки".into());
        }
        let delta = [target[0] - self.base[0], target[1] - self.base[1]];
        if delta.iter().any(|v| !v.is_finite()) {
            return Err("Слишком большое смещение".into());
        }
        self.contours
            .iter()
            .map(|c| {
                let mut c = c.clone();
                c.translate(delta)?;
                if c.points.iter().flatten().any(|v| !v.is_finite()) {
                    return Err("Слишком большие координаты".into());
                }
                Ok(c)
            })
            .collect()
    }

    fn matches_existing_properties(&self, source: u64, app: &App, existing: u64) -> bool {
        let entry = app.stiffnesses.resolved_entry_for(existing, 0);
        let material = self.named_materials.get(&source);
        let design = self.named_designs.get(&source);
        if let Some(property) = self.properties.get(&source) {
            if !entry.as_ref().is_some_and(|e| {
                e.family.section_family() == property.family.section_family()
                    && e.material.thickness_mm == property.material.thickness_mm
                    && (material.is_some() || e.material == property.material)
                    && e.width_mm == property.width_mm
                    && (design.is_some() || e.reinforcement == property.reinforcement)
            }) {
                return false;
            }
        } else if let Some(material) = self.materials.get(&source) {
            if entry
                .map(|e| e.material)
                .or_else(|| app.materials.get(&existing).copied())
                != Some(*material)
            {
                return false;
            }
        }
        material.is_none_or(|copied| {
            app.stiffnesses
                .material_id(existing)
                .and_then(|id| app.stiffnesses.elastic.get(&id))
                == Some(&copied.material)
        }) && design.is_none_or(|copied| {
            app.stiffnesses
                .design_id(existing)
                .and_then(|id| app.stiffnesses.designs.get(&id))
                == Some(copied)
        })
    }

    fn matches_staged_properties(&self, a: u64, b: u64) -> bool {
        self.materials.get(&a) == self.materials.get(&b)
            && self.properties.get(&a) == self.properties.get(&b)
            && self.named_materials.get(&a).map(|m| &m.material)
                == self.named_materials.get(&b).map(|m| &m.material)
            && self.named_designs.get(&a) == self.named_designs.get(&b)
    }
}

fn paste_index_point(c: &Contour) -> [f64; 3] {
    let [x, y] = c.points.iter().fold([f64::INFINITY; 2], |min, p| {
        [min[0].min(p[0]), min[1].min(p[1])]
    });
    [x, y, f64::from(c.kind as u8)]
}

fn same_paste_contour(a: &Contour, b: &Contour) -> bool {
    let mut a_placement = a.placement.clone();
    let mut b_placement = b.placement.clone();
    a_placement.floor_group = None;
    b_placement.floor_group = None;
    if a.kind != b.kind
        || a.parent != b.parent
        || !a_placement.same_except_movement_lock(&b_placement)
        || a.closed() != b.closed()
        || a.points.len() != b.points.len()
        || a.curves != b.curves
        || a.grid != b.grid
        || a.foundation != b.foundation
        || a.mesh_size_mm != b.mesh_size_mm
        || a.column_angle != b.column_angle
        || a.calculate_effective_length != b.calculate_effective_length
        || a.restraint_mask != b.restraint_mask
        || a.use_foundation != b.use_foundation
        || a.load.as_ref().map(|l| {
            (
                l.case_id,
                l.magnitude,
                l.additive,
                l.mesh_constraint,
                l.direction,
                l.moment,
            )
        }) != b.load.as_ref().map(|l| {
            (
                l.case_id,
                l.magnitude,
                l.additive,
                l.mesh_constraint,
                l.direction,
                l.moment,
            )
        })
        || a.refinement.as_ref().map(|r| (r.size, &r.inactive_edges))
            != b.refinement.as_ref().map(|r| (r.size, &r.inactive_edges))
    {
        return false;
    }

    let same_point = |p: &Point, q: &Point| {
        (p[0] - q[0]).abs() <= PASTE_TOLERANCE_MM && (p[1] - q[1]).abs() <= PASTE_TOLERANCE_MM
    };
    if a.points
        .iter()
        .zip(&b.points)
        .all(|(p, q)| same_point(p, q))
    {
        return true;
    }
    // Wall and beam order defines local axes. C1 values and inactive edges
    // are indexed by vertex or edge. Keep those contours in their stored order.
    if matches!(
        a.kind,
        Kind::Support | Kind::Beam | Kind::Foundation | Kind::RigidLink
    ) || !a.curves.is_empty()
        || a.refinement
            .as_ref()
            .is_some_and(|r| !r.inactive_edges.is_empty())
    {
        return false;
    }
    if !a.closed() {
        return a
            .points
            .iter()
            .zip(b.points.iter().rev())
            .all(|(p, q)| same_point(p, q));
    }
    let n = a.points.len();
    b.points.iter().enumerate().any(|(start, p)| {
        same_point(&a.points[0], p)
            && ((1..n).all(|i| same_point(&a.points[i], &b.points[(start + i) % n]))
                || (1..n).all(|i| same_point(&a.points[i], &b.points[(start + n - i) % n])))
    })
}
impl App {
    fn copy_bundle(&mut self) -> Option<Bundle> {
        self.sync_stiffness_sources();
        self.prune_selection();
        let mut ids = self.selection_ids.clone();
        ids.extend(self.selected);
        self.copy_contour_bundle(ids)
    }
    fn copy_contour_bundle(&self, mut ids: BTreeSet<u64>) -> Option<Bundle> {
        if ids.is_empty() {
            return None;
        }
        let slabs = self
            .contours
            .iter()
            .filter(|c| {
                ids.contains(&c.id) && matches!(c.kind, Kind::Slab | Kind::LoadArea | Kind::Support)
            })
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        // Hosts retain their actual openings and local meshing regions.
        ids.extend(
            self.contours
                .iter()
                .filter(|c| c.parent.is_some_and(|id| slabs.contains(&id)))
                .map(|c| c.id),
        );
        let bound_links = self
            .contours
            .iter()
            .filter_map(|c| {
                c.placement
                    .rigid_link_targets
                    .filter(|targets| targets.iter().all(|id| ids.contains(id)))
                    .map(|_| c.id)
            })
            .collect::<BTreeSet<_>>();
        let contours = self
            .contours
            .iter()
            .filter(|c| {
                if c.placement.rigid_link_targets.is_some() {
                    bound_links.contains(&c.id)
                } else {
                    ids.contains(&c.id)
                }
            })
            .cloned()
            .collect::<Vec<_>>();
        if contours.is_empty() {
            return None;
        }
        let bounds = contours.iter().flat_map(|c| &c.points).fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, p| {
                [
                    b[0].min(p[0]),
                    b[1].min(p[1]),
                    b[2].max(p[0]),
                    b[3].max(p[1]),
                ]
            },
        );
        let properties = contours
            .iter()
            .filter_map(|c| {
                if matches!(c.kind, Kind::Slab | Kind::Support) {
                    let mut value = self.stiffnesses.resolved_entry_for(c.id, 0)?;
                    value.family = super::object_properties::family(c.kind)?;
                    return Some((c.id, value));
                }
                let id = self.stiffnesses.assignments.get(&c.id)?;
                let mut entry = self.stiffnesses.entries.get(id)?.clone();
                // Keep the section's legacy data separate from contour overrides.
                entry.material = self.stiffnesses.resolved_entry_for(c.id, 0)?.material;
                Some((c.id, entry))
            })
            .collect::<BTreeMap<_, _>>();
        let named_materials = contours
            .iter()
            .filter_map(|c| {
                let id = self.stiffnesses.material_id(c.id)?;
                let material = self.stiffnesses.elastic.get(&id)?.clone();
                let color = self.stiffnesses.material_colors.get(&id).copied();
                Some((c.id, CopiedMaterial { material, color }))
            })
            .collect();
        let named_designs = contours
            .iter()
            .filter(|c| properties.contains_key(&c.id))
            .filter_map(|c| {
                let design = self.stiffnesses.design_id(c.id)?;
                self.stiffnesses
                    .designs
                    .get(&design)
                    .filter(|design| match c.kind {
                        Kind::Slab | Kind::Support => !design.bar,
                        Kind::Beam | Kind::Column => design.bar,
                        _ => false,
                    })
                    .map(|design| (c.id, design.clone()))
            })
            .collect();
        let source_floor = if self.building.enabled && contours.iter().all(|c| c.kind != Kind::Axis)
        {
            let floors = contours
                .iter()
                .map(|c| self.building.owner(c.id))
                .collect::<BTreeSet<_>>();
            (floors.len() == 1).then(|| *floors.first().unwrap())
        } else {
            None
        };
        Some(Bundle {
            world_floors: contours
                .iter()
                .map(|c| (c.id, self.building.owner(c.id)))
                .collect(),
            world_heights: contours
                .iter()
                .map(|c| {
                    let mut heights = self.source_heights(c);
                    if c.kind == Kind::Space {
                        heights.extend(
                            c.placement
                                .space_top
                                .map(|top| top.z(self.space_floor_extent(c.id))),
                        );
                    }
                    (c.id, heights)
                })
                .collect(),
            view_base: Some([
                bounds[0] + (bounds[2] - bounds[0]) * 0.5,
                bounds[1] + (bounds[3] - bounds[1]) * 0.5,
                self.source_heights(&contours[0])[0],
            ]),
            space_types: contours
                .iter()
                .filter_map(|c| c.placement.space_type_id)
                .filter_map(|id| self.spaces.data.types.get(&id).cloned().map(|t| (id, t)))
                .collect(),
            space_cases: self
                .load_cases
                .iter()
                .map(|c| (c.id, c.name.clone()))
                .collect(),
            preserve_load_cases: self.result_by_combinations,
            source_floor,
            properties,
            named_materials,
            named_designs,
            contours,
            base: [
                bounds[0] + (bounds[2] - bounds[0]) * 0.5,
                bounds[1] + (bounds[3] - bounds[1]) * 0.5,
            ],
            materials: slabs
                .into_iter()
                .filter(|id| {
                    self.contours
                        .iter()
                        .any(|c| c.id == *id && c.kind == Kind::Slab)
                })
                .map(|id| (id, self.materials.get(&id).copied().unwrap_or_default()))
                .collect(),
        })
    }
    pub(super) fn clipboard_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        for event in ctx.input(|i| i.events.clone()) {
            match event {
                egui::Event::Copy => {
                    if let Some(data) = self.copy_bundle() {
                        match data.text() {
                            Ok(text) => {
                                ctx.copy_text(text);
                                self.status =
                                    format!("Скопировано объектов: {}", data.contours.len());
                            }
                            Err(e) => self.status = e,
                        }
                    }
                }
                egui::Event::Paste(text) => match Bundle::read(&text) {
                    Ok(Some(data)) => {
                        let parent = self.clipboard_target_parent();
                        let result = self.paste_bundle(data, parent);

                        if let Err(e) = result {
                            self.status = e;
                        }
                        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Paste(_))));
                    }
                    Err(e) => self.status = e,
                    _ => {}
                },
                _ => {}
            }
        }
    }
    pub(super) fn copy_base_command(&mut self) {
        let Some(bundle) = self.copy_bundle() else {
            self.status = "Выберите объекты исходной модели для копирования".into();
            return;
        };
        let parent = self.clipboard_target_parent();
        let ids = self.selection_ids.clone();
        let selected = self.selected;
        self.cancel();
        self.selection_ids = ids;
        self.selected = selected;
        self.clipboard_op = Some(Operation::Base(Pending {
            bundle,
            parent,
            repeat: true,
        }));
        self.status = "Укажите базовую точку копирования. Esc — отменить".into();
        self.note_command(command_line::Command::Copy);
    }

    pub(super) fn command_copy_base(&self) -> Option<Option<Point>> {
        match self.clipboard_op.as_ref()? {
            Operation::Base(_) => Some(None),
            Operation::Place(p) if p.repeat => Some(Some(
                self.editing_view_frame()
                    .zip(p.bundle.view_base)
                    .map_or(p.bundle.base, |(view, point)| view.coords(point)),
            )),
            Operation::Place(_) => None,
        }
    }

    pub(super) fn accept_typed_copy_point(&mut self, ctx: &egui::Context, point: Point) {
        let view_point = self.editing_view_frame().map(|view| {
            if let Some(Operation::Place(p)) = &self.clipboard_op {
                if let Some(base) = p.bundle.view_base {
                    let uv = view.coords(base);
                    let shift = view.vector([point[0] - uv[0], point[1] - uv[1]]);
                    self.editing_views.copy_delta = Some(shift);
                    return std::array::from_fn(|i| base[i] + shift[i]);
                }
            }
            view.point(point)
        });
        let target = view_point.map_or(point, |p| [p[0], p[1]]);
        self.accept_copy_point(ctx, target, view_point);
    }

    fn accept_copy_point(
        &mut self,
        ctx: &egui::Context,
        target: Point,
        view_point: Option<[f64; 3]>,
    ) {
        let position = self
            .editing_view_frame()
            .zip(view_point)
            .map_or(target, |(view, point)| view.coords(point));
        if matches!(self.clipboard_op, Some(Operation::Base(_))) {
            let Some(Operation::Base(mut pending)) = self.clipboard_op.take() else {
                return;
            };
            pending.bundle.base = target;
            if view_point.is_some() {
                pending.bundle.view_base = view_point;
            }
            if let Ok(text) = pending.bundle.text() {
                ctx.copy_text(text);
            }
            match self.start_paste(pending.bundle, pending.parent) {
                Ok(()) => {
                    if let Some(Operation::Place(p)) = &mut self.clipboard_op {
                        p.repeat = true;
                    }
                    self.command_point_log("Базовая точка", position);
                }
                Err(error) => {
                    self.command_log(&error);
                    self.status = error;
                }
            }
            return;
        }
        let log = self.command_copy_base().is_some();
        match self.commit_paste(target) {
            Ok(()) if log => {
                self.command_point_log("Точка вставки", position);
                self.command_log(self.status.clone());
            }
            Err(error) => {
                if log {
                    self.command_log(&error);
                }
                self.status = error;
            }
            _ => {}
        }
    }
    fn paste_bundle(&mut self, data: Bundle, parent: Option<u64>) -> Result<(), String> {
        let same_xy = self.editing_views.active.is_none()
            && self.building.enabled
            && data
                .source_floor
                .is_some_and(|id| id != self.building.active);
        let target = data.base;
        self.start_paste(data, parent)?;
        if same_xy {
            self.commit_paste(target)
        } else {
            Ok(())
        }
    }
    fn clipboard_target_parent(&self) -> Option<u64> {
        self.selected
            .filter(|id| {
                self.contours.iter().any(|c| {
                    c.id == *id && matches!(c.kind, Kind::Slab | Kind::LoadArea | Kind::Support)
                })
            })
            .or_else(|| self.selected_load_area())
            .or_else(|| self.selected_slab())
    }
    fn start_paste(&mut self, bundle: Bundle, parent: Option<u64>) -> Result<(), String> {
        self.editing_views.copy_delta = None;
        if bundle.contours.iter().any(|c| self.is_kind_locked(c.kind)) {
            return Err("Вставка заблокирована. Снимите блокировку соответствующих типов объектов или исходных данных".into());
        }
        self.cancel();
        self.clipboard_op = Some(Operation::Place(Pending {
            bundle,
            parent,
            repeat: false,
        }));
        self.status = "Укажите точку вставки. Esc — отменить".into();
        Ok(())
    }
    fn prepare_paste(
        &self,
        bundle: &Bundle,
        target_parent: Option<u64>,
        target: Point,
        floor: u64,
        next_id: u64,
    ) -> Result<PastePlan, String> {
        if bundle.contours.iter().any(|c| self.is_kind_locked(c.kind)) {
            return Err("Вставка заблокирована".into());
        }
        let start = next_id.max(
            self.contours
                .iter()
                .map(|c| c.id)
                .max()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or("Исчерпаны ID")?,
        );
        let end = start
            .checked_add(bundle.contours.len() as u64)
            .ok_or("Исчерпаны ID")?;
        let map = bundle
            .contours
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, start + i as u64))
            .collect::<BTreeMap<_, _>>();
        let mut candidates = bundle.moved(target)?;
        let mut space_catalog = self.spaces.data.clone();
        let mut space_map = BTreeMap::new();
        for (&id, source) in &bundle.space_types {
            let mut definition = source.clone();
            for load in &mut definition.loads {
                load.case = load
                    .case
                    .and_then(|key| {
                        bundle.space_cases.get(&key).and_then(|name| {
                            self.load_cases
                                .iter()
                                .find(|c| c.id == key && &c.name == name)
                                .or_else(|| self.load_cases.iter().find(|c| &c.name == name))
                        })
                    })
                    .map(|c| c.id);
            }
            let mapped = space_catalog
                .types
                .iter()
                .find(|(_, t)| **t == definition)
                .map(|(&id, _)| id)
                .unwrap_or_else(|| {
                    let id = space_catalog.add(definition.name.clone());
                    space_catalog.types.insert(id, definition);
                    id
                });
            space_map.insert(id, mapped);
        }
        for c in &mut candidates {
            if let Some(id) = c.placement.space_type_id {
                c.placement.space_type_id = Some(
                    *space_map
                        .get(&id)
                        .ok_or("В буфере отсутствует тип пространства")?,
                );
            }
        }
        space_catalog.validate(&self.load_cases)?;
        let preserve_load_cases = bundle.preserve_load_cases;
        if preserve_load_cases {
            if candidates
                .iter()
                .filter_map(|c| c.load.as_ref())
                .any(|l| !self.load_cases.iter().any(|case| case.id == l.case_id))
            {
                return Err("В проекте отсутствует исходное загружение копируемой нагрузки".into());
            }
        } else if candidates.iter().any(|c| c.kind.is_load())
            && !self.load_cases.iter().any(|c| c.id == self.active_load)
        {
            return Err("Не найдено активное загружение".into());
        }
        for c in &mut candidates {
            c.placement.floor_group = None;
            c.id = map[&c.id];
            if let Some(source) = c.placement.cut_source {
                c.placement.cut_source = Some(map.get(&source).copied().unwrap_or(source));
            }
            if let Some([column, wall]) = c.placement.rigid_link_targets {
                c.placement.rigid_link_targets = Some([
                    *map.get(&column)
                        .ok_or("Для вставки АЖТ нужна связанная колонна")?,
                    *map.get(&wall)
                        .ok_or("Для вставки АЖТ нужна связанная стена")?,
                ]);
            }
            if !preserve_load_cases {
                if let Some(load) = &mut c.load {
                    load.case_id = self.active_load;
                }
            }
            if let Some(region) = &mut c.refinement {
                region.name.push_str(" (копия)");
            }
            if let Some(parent) = c.parent {
                if let Some(&new) = map.get(&parent) {
                    c.parent = Some(new);
                } else {
                    let parents = target_parent
                        .filter(|id| !self.building.enabled || self.building.owner(*id) == floor)
                        .into_iter()
                        .chain(
                            self.contours
                                .iter()
                                .filter(|p| {
                                    (!self.building.enabled || self.building.owner(p.id) == floor)
                                        && p.kind
                                            == if c.kind == Kind::LoadHole {
                                                Kind::LoadArea
                                            } else if c.kind == Kind::WallOpening {
                                                Kind::Support
                                            } else {
                                                Kind::Slab
                                            }
                                })
                                .map(|p| p.id),
                        );
                    let parent = parents
                        .into_iter()
                        .find(|&id| {
                            let mut probe = c.clone();
                            probe.parent = Some(id);
                            if c.kind == Kind::LoadHole {
                                probe.load.as_mut().unwrap().case_id = self
                                    .contours
                                    .iter()
                                    .find(|p| p.id == id)
                                    .and_then(|p| p.load.as_ref())
                                    .map_or(0, |l| l.case_id);
                            }
                            model::validate_candidate(&self.contours, &probe).is_ok()
                        })
                        .ok_or(if c.kind == Kind::WallOpening {
                            "Для отверстия нужна стена на целевом этаже, совпадающая с его осью"
                        } else {
                            "Вложенный объект нужно вставить внутрь плиты"
                        })?;
                    c.parent = Some(parent);
                    if c.kind == Kind::LoadHole {
                        c.load.as_mut().unwrap().case_id = self
                            .contours
                            .iter()
                            .find(|p| p.id == parent)
                            .and_then(|p| p.load.as_ref())
                            .unwrap()
                            .case_id;
                    }
                }
            }
        }
        let mut owners = BTreeMap::new();
        if let Some(delta) = self
            .editing_views
            .copy_delta
            .filter(|_| self.editing_views.active.is_some())
        {
            for source in &bundle.contours {
                let owner = bundle
                    .world_floors
                    .get(&source.id)
                    .copied()
                    .filter(|id| self.building.floors.iter().any(|f| f.id == *id))
                    .unwrap_or(floor);
                let extent = self.building.extent(owner);
                owners.insert(map[&source.id], owner);
                let candidate = candidates
                    .iter_mut()
                    .find(|c| c.id == map[&source.id])
                    .unwrap();
                let z = bundle
                    .world_heights
                    .get(&source.id)
                    .filter(|z| !z.is_empty())
                    .ok_or("Для вставки в вид скопируйте элементы заново")?;
                let level = |old: model::LevelRef, value: f64| model::LevelRef {
                    anchor: old.anchor,
                    offset_mm: value
                        - extent[if old.anchor == model::LevelAnchor::Bottom {
                            0
                        } else {
                            1
                        }],
                };
                if let Some(parent) = candidate.parent {
                    if map.values().any(|id| *id == parent) {
                        continue;
                    }
                    let host = self
                        .contours
                        .iter()
                        .find(|c| c.id == parent)
                        .ok_or("Не найден родитель вставляемого элемента")?;
                    let host_z = self.source_heights(host)[0];
                    if candidate.kind == Kind::WallOpening {
                        candidate.placement.wall_opening_bottom_mm = z[0] + delta[2] - host_z;
                    } else if (host_z - z[0] - delta[2]).abs() > 1e-6 {
                        return Err("Высота вложенного элемента определяется родителем".into());
                    }
                    continue;
                }
                if candidate.kind == Kind::Axis {
                    if delta[2].abs() > 1e-9 {
                        return Err("Высота общих осей определяется текущим этажом".into());
                    }
                } else if matches!(
                    candidate.kind,
                    Kind::Column | Kind::Support | Kind::RigidLink
                ) {
                    candidate.placement.bottom = level(candidate.placement.bottom, z[0] + delta[2]);
                    candidate.placement.top =
                        level(candidate.placement.top, *z.last().unwrap() + delta[2]);
                } else if let Some(zs) = &mut candidate.placement.beam_z_mm {
                    for z in zs {
                        *z += delta[2];
                    }
                } else {
                    candidate.placement.slab = level(candidate.placement.slab, z[0] + delta[2]);
                    if let (Some(top), Some(&world_top)) =
                        (&mut candidate.placement.space_top, z.get(1))
                    {
                        *top = level(*top, world_top + delta[2]);
                    }
                }
            }
        }
        let existing_count = self.contours.len();
        let mut index = RTree::bulk_load(
            self.contours
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    (c.kind == Kind::Axis
                        || !self.building.enabled
                        || self.building.owner(c.id) == floor
                        || owners.values().any(|f| *f == self.building.owner(c.id)))
                        && !c.points.is_empty()
                })
                .map(|(i, c)| GeomWithData::new(paste_index_point(c), i))
                .collect(),
        );
        let mut order: Vec<_> = (0..candidates.len()).collect();
        // Resolve reused parent and target IDs before comparing dependent contours.
        order.sort_by_key(|&i| {
            let c = &candidates[i];
            c.parent.is_some() || c.placement.rigid_link_targets.is_some()
        });
        let mut duplicates = BTreeMap::new();
        for i in order {
            let c = &mut candidates[i];
            let resolved = |id| duplicates.get(&id).copied().unwrap_or(id);
            c.parent = c.parent.map(resolved);
            c.placement.cut_source = c.placement.cut_source.map(resolved);
            c.placement.rigid_link_targets =
                c.placement.rigid_link_targets.map(|ids| ids.map(resolved));
            let c = &candidates[i];
            let [x, y, kind] = paste_index_point(c);
            let eps = PASTE_TOLERANCE_MM;
            let area = AABB::from_corners([x - eps, y - eps, kind], [x + eps, y + eps, kind]);
            let source = bundle.contours[i].id;
            let duplicate = index
                .locate_in_envelope_intersecting(&area)
                .map(|item| item.data)
                .filter(|&j| {
                    if j < existing_count {
                        let existing = &self.contours[j];
                        (c.kind == Kind::Axis
                            || !self.building.enabled
                            || self.building.owner(existing.id)
                                == owners.get(&c.id).copied().unwrap_or(floor))
                            && same_paste_contour(c, existing)
                            && bundle.matches_existing_properties(source, self, existing.id)
                    } else {
                        let j = j - existing_count;
                        (c.kind == Kind::Axis
                            || owners.get(&c.id).copied().unwrap_or(floor)
                                == owners.get(&candidates[j].id).copied().unwrap_or(floor))
                            && same_paste_contour(c, &candidates[j])
                            && bundle.matches_staged_properties(source, bundle.contours[j].id)
                    }
                })
                .min();
            if let Some(j) = duplicate {
                let id = if j < existing_count {
                    self.contours[j].id
                } else {
                    candidates[j - existing_count].id
                };
                duplicates.insert(c.id, id);
            } else {
                index.insert(GeomWithData::new([x, y, kind], existing_count + i));
            }
        }
        candidates.retain(|c| !duplicates.contains_key(&c.id));
        if !candidates.is_empty() {
            let mut combined = self.contours.clone();
            combined.extend(candidates.iter().cloned());
            for c in &candidates {
                model::validate_candidate(&combined, c)?;
                if c.kind == Kind::WallOpening {
                    let parent = combined
                        .iter()
                        .find(|p| Some(p.id) == c.parent)
                        .ok_or("Не найдена стена отверстия")?;
                    crate::plan_trace::wall_openings::resolve(
                        c,
                        parent,
                        parent.placement.wall(self.building.extent(
                            owners.get(&parent.id).copied().unwrap_or_else(|| {
                                if self.editing_views.active.is_some() {
                                    self.building.owner(parent.id)
                                } else {
                                    floor
                                }
                            }),
                        )),
                    )?;
                }
            }
        }
        Ok(PastePlan {
            owners,
            space_types: (!bundle.space_types.is_empty()).then_some(space_catalog),
            contours: candidates,
            map,
            duplicates,
            floor,
            next_id: end,
        })
    }

    fn apply_paste_plan(&mut self, plan: PastePlan, bundle: &Bundle) {
        let PastePlan {
            owners,
            space_types,
            contours,
            map,
            duplicates,
            floor,
            next_id,
        } = plan;
        if let Some(data) = space_types {
            self.spaces.data = data;
        }
        let materials = bundle
            .materials
            .iter()
            .filter(|(id, _)| !duplicates.contains_key(&map[id]))
            .map(|(id, m)| (map[id], *m))
            .collect::<Vec<_>>();
        let ids = contours
            .iter()
            .filter(|c| c.kind != Kind::Axis)
            .map(|c| c.id)
            .collect::<Vec<_>>();
        for &id in &ids {
            self.building
                .contour_floors
                .insert(id, owners.get(&id).copied().unwrap_or(floor));
        }
        self.contours.extend(contours);
        self.materials.extend(materials);
        for (old, property) in &bundle.properties {
            let new = map[old];
            if duplicates.contains_key(&new) {
                continue;
            }
            let named = bundle.named_materials.get(old);
            if property.family.is_plate() {
                let lib = &mut self.stiffnesses;
                lib.plate_thickness_mm
                    .insert(new, property.material.thickness_mm);
                let material = match named {
                    Some(named) => lib.import_named_material(named.material.clone(), named.color),
                    None => lib.plate_material(property.material),
                };
                lib.contour_materials.insert(new, material);
                continue;
            }
            let has_design = bundle.named_designs.contains_key(old);
            let found = self
                .stiffnesses
                .entries
                .iter()
                .find(|(_, e)| {
                    if named.is_none() {
                        *e == property
                    } else {
                        e.name == property.name
                            && e.family == property.family
                            && e.material.thickness_mm == property.material.thickness_mm
                            && e.width_mm == property.width_mm
                            && (has_design || e.reinforcement == property.reinforcement)
                    }
                })
                .map(|(&id, _)| id);
            let id = found.unwrap_or_else(|| {
                let id = self.stiffnesses.add(property.family, property.material);
                let mut e = property.clone();
                let mut n = 1;
                while self
                    .stiffnesses
                    .entries
                    .iter()
                    .any(|(&other, entry)| other != id && entry.name == e.name)
                {
                    e.name = format!("{} ({n})", property.name);
                    n += 1;
                }
                self.stiffnesses.entries.insert(id, e);
                id
            });
            self.stiffnesses.assignments.insert(new, id);
            if let Some(named) = named {
                let material = self
                    .stiffnesses
                    .import_named_material(named.material.clone(), named.color);
                self.stiffnesses.contour_materials.insert(new, material);
            }
        }
        for (old, design) in &bundle.named_designs {
            let new = map[old];
            if duplicates.contains_key(&new) {
                continue;
            }
            let library = &mut self.stiffnesses;
            let id = if let Some((&id, _)) = library.designs.iter().find(|(_, d)| *d == design) {
                id
            } else {
                let id = library
                    .designs
                    .keys()
                    .next_back()
                    .and_then(|id| id.checked_add(1))
                    .unwrap_or_else(|| (1..).find(|id| !library.designs.contains_key(id)).unwrap());
                library.designs.insert(id, design.clone());
                id
            };
            library.contour_designs.insert(new, id);
        }
        self.next_id = next_id;
    }

    fn commit_paste(&mut self, target: Point) -> Result<(), String> {
        let Some(Operation::Place(pending)) = &self.clipboard_op else {
            return Ok(());
        };
        let plan = self.prepare_paste(
            &pending.bundle,
            pending.parent,
            target,
            self.building.active,
            self.next_id,
        )?;
        let repeat = pending.repeat.then(|| pending.clone());
        let skipped = plan.duplicates.len();
        let suffix = if repeat.is_some() {
            "Укажите следующую точку вставки. Esc — завершить"
        } else {
            "Ctrl+Z — отменить"
        };
        if plan.contours.is_empty() {
            self.clipboard_op = repeat.map(Operation::Place);
            self.status = format!("Пропущено совпадающих объектов: {skipped}");
            if self.clipboard_op.is_some() {
                self.status.push_str(". ");
                self.status.push_str(suffix);
            }
            return Ok(());
        }
        let ids = plan.contours.iter().map(|c| c.id).collect::<Vec<_>>();
        let count = ids.len();
        let geometry = plan.contours.iter().any(|c| c.is_mesh_input());
        let calculation = plan.contours.iter().any(|c| c.kind.affects_calculation());
        let Some(Operation::Place(pending)) = self.clipboard_op.take() else {
            return Ok(());
        };
        if pending.bundle.space_types.is_empty()
            && pending.bundle.named_designs.is_empty()
            && !plan
                .contours
                .iter()
                .any(|c| c.placement.rigid_link_targets.is_some())
        {
            self.history.push(self.contours.clone());
        } else {
            self.push_contour_property_undo();
        }
        self.apply_paste_plan(plan, &pending.bundle);
        self.sync_stiffness_sources();
        self.clipboard_op = repeat.map(Operation::Place);
        self.select_ids(ids, egui::Modifiers::NONE);
        self.prune_selection();
        if geometry {
            self.fe_mesh = None;
            self.discard_mesh_job();
            self.slab_cache = None;
        }
        if calculation {
            self.analysis = None;
            self.analysis_input = None;
            self.analysis_job = None;
            self.combination_cache = None;
        }
        self.status = if skipped == 0 {
            format!("Копии вставлены. {suffix}")
        } else {
            format!(
                "Вставлено объектов: {}. Пропущено совпадающих: {skipped}. {suffix}",
                count
            )
        };
        Ok(())
    }

    pub(super) fn create_floor_copies(
        &mut self,
        ids: &[u64],
        floors: &BTreeSet<u64>,
    ) -> Result<usize, String> {
        if !self.building.enabled || ids.is_empty() || floors.is_empty() {
            return Err("Выберите элементы и этажи для тиражирования".into());
        }
        if self.input_locked
            || self.mesh_job.is_some()
            || self.analysis_job.is_some()
            || self.alternative_job.is_some()
        {
            return Err("Исходные данные заблокированы".into());
        }
        if floors
            .iter()
            .any(|id| !self.building.floors.iter().any(|floor| floor.id == *id))
        {
            return Err("Выбранный этаж удалён".into());
        }
        if ids.iter().any(|id| {
            self.contours.iter().find(|c| c.id == *id).is_none_or(|c| {
                c.kind == Kind::Axis || !self.selectable(c) || self.is_kind_locked(c.kind)
            })
        }) {
            return Err("Элемент скрыт, отфильтрован или заблокирован".into());
        }
        self.sync_stiffness_sources();
        let mut bundle = self
            .copy_contour_bundle(ids.iter().copied().collect())
            .ok_or("Нет элементов для тиражирования")?;
        if ids
            .iter()
            .any(|id| !bundle.contours.iter().any(|c| c.id == *id))
        {
            return Err(
                "Для тиражирования закреплённого АЖТ выберите оба связанных элемента".into(),
            );
        }
        bundle.preserve_load_cases = true;
        let mut links = bundle
            .contours
            .iter()
            .map(|c| (c.id, c.placement.floor_group.unwrap_or(c.id)))
            .collect::<Vec<_>>();
        let mut plans = Vec::new();
        let mut next_id = self.next_id;
        let mut count = 0;
        for &floor in floors {
            let mut floor_bundle = bundle.clone();
            for contour in &mut floor_bundle.contours {
                let source_z = self
                    .building
                    .floor(self.building.owner(contour.id))
                    .elevation_mm;
                let delta_z = self.building.floor(floor).elevation_mm - source_z;
                if let Some(zs) = &mut contour.placement.beam_z_mm {
                    for z in zs {
                        *z += delta_z;
                    }
                }
            }
            let mut plan = self.prepare_paste(&floor_bundle, None, bundle.base, floor, next_id)?;
            for source in &bundle.contours {
                let group = source.placement.floor_group.unwrap_or(source.id);
                let mapped = plan.map[&source.id];
                let target = plan.duplicates.get(&mapped).copied().unwrap_or(mapped);
                if let Some(existing) = self.contours.iter().find(|c| c.id == target) {
                    if existing.placement.floor_group.is_some_and(|g| g != group) {
                        return Err("Совпадающий элемент уже связан с другой группой этажей".into());
                    }
                }
                if let Some(c) = plan.contours.iter_mut().find(|c| c.id == target) {
                    c.placement.floor_group = Some(group);
                    if let (Some(target), Some(original)) = (&mut c.refinement, &source.refinement)
                    {
                        target.name.clone_from(&original.name);
                    }
                }
                links.push((target, group));
            }
            if !plan.contours.is_empty() {
                count += plan.contours.len();
                if self.contours.len() + count > 100_000 {
                    return Err("Слишком много элементов в проекте".into());
                }
                next_id = plan.next_id;
                plans.push(plan);
            }
        }
        let link_change = links.iter().any(|&(id, group)| {
            self.contours
                .iter()
                .find(|c| c.id == id)
                .is_some_and(|c| c.placement.floor_group != Some(group))
        });
        if count == 0 && !link_change {
            return Ok(0);
        }
        let geometry = plans
            .iter()
            .flat_map(|p| &p.contours)
            .any(|c| c.is_mesh_input());
        let calculation = plans
            .iter()
            .flat_map(|p| &p.contours)
            .any(|c| c.kind.affects_calculation());
        self.push_contour_property_undo();
        for plan in plans {
            self.apply_paste_plan(plan, &bundle);
        }
        for (id, group) in links {
            if let Some(c) = self.contours.iter_mut().find(|c| c.id == id) {
                c.placement.floor_group = Some(group);
            }
        }
        self.sync_stiffness_sources();
        self.prune_selection();
        if geometry {
            self.fe_mesh = None;
            self.discard_mesh_job();
            self.slab_cache = None;
        }
        if calculation {
            self.analysis = None;
            self.analysis_input = None;
            self.analysis_job = None;
            self.combination_cache = None;
        }
        Ok(count)
    }
    pub(super) fn clipboard_canvas(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        hovered: Option<Pos2>,
    ) {
        let Some(op) = &self.clipboard_op else {
            return;
        };
        let Some(pointer) = hovered else {
            return;
        };
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        let raw = self.camera.world(pointer, rect);
        let target = self.snap(raw, None).map_or(raw, |s| s.point);
        let picking = matches!(op, Operation::Base(_));
        let painter = ui.painter().with_clip_rect(rect);
        if let Operation::Place(pending) = op {
            let alpha = if (ui.input(|i| i.time) * 3.).floor() as i64 % 2 == 0 {
                0.85
            } else {
                0.35
            };
            // Move only the preview camera: keep analytic geometry and its
            // sampled display cache unchanged while following the pointer.
            let mut preview = self.camera;
            for axis in 0..2 {
                preview.center[axis] -= target[axis] - pending.bundle.base[axis];
            }
            if preview.center.iter().all(|v| v.is_finite()) {
                for c in &pending.bundle.contours {
                    let color = self.object_ink(c.id, c.kind).gamma_multiply(alpha);
                    if let Some(outline) = pending.bundle.column_outline(c) {
                        draw_path(
                            &painter,
                            &outline,
                            true,
                            preview,
                            rect,
                            Stroke::new(2.5_f32, color),
                        );
                        painter.circle_filled(preview.screen(c.points[0], rect), 3., color);
                    } else if c.kind == Kind::LoadPoint {
                        let p = preview.screen(c.points[0], rect);
                        if !rect.contains(p) {
                            continue;
                        }
                        painter.circle_stroke(p, 7., Stroke::new(2_f32, color));
                        for d in [egui::vec2(5., 5.), egui::vec2(5., -5.)] {
                            painter.line_segment([p - d, p + d], Stroke::new(1.5_f32, color));
                        }
                    } else {
                        draw_path(
                            &painter,
                            &c.points,
                            c.closed(),
                            preview,
                            rect,
                            Stroke::new(2.5_f32, color),
                        );
                    }
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
        let p = self.camera.screen(target, rect);
        painter.circle_stroke(p, 5., Stroke::new(1.5_f32, Color32::LIGHT_BLUE));
        if picking {
            painter.text(
                pointer + egui::vec2(14., 14.),
                egui::Align2::LEFT_TOP,
                "Базовая точка",
                egui::FontId::proportional(13.),
                Color32::LIGHT_BLUE,
            );
        }
        if response.clicked_by(egui::PointerButton::Primary) {
            self.accept_copy_point(ui.ctx(), target, None);
        }
    }
    pub(super) fn editing_view_clipboard(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
    ) {
        let (Some(frame), Some(op), Some(pointer)) = (
            self.editing_view_frame(),
            self.clipboard_op.as_ref(),
            response.hover_pos(),
        ) else {
            return;
        };
        let (pending, picking) = match op {
            Operation::Base(p) => (p, true),
            Operation::Place(p) => (p, false),
        };
        let Some(base) = pending.bundle.view_base else {
            self.status = "Для вставки в вид скопируйте элементы заново".into();
            return;
        };
        let snap = self
            .spatial_vertex_snap(pointer, project, projected, rect, None)
            .map(|s| s.1);
        let target = if picking {
            snap.or_else(|| frame.at(project, base, pointer, rect))
        } else {
            snap.map(|p| frame.constrain(base, p))
                .or_else(|| frame.at(project, base, pointer, rect))
        };
        let Some(target) = target else {
            return;
        };
        let delta: [f64; 3] = std::array::from_fn(|i| target[i] - base[i]);
        self.editing_views.copy_delta = Some(delta);
        let painter = ui.painter().with_clip_rect(rect);
        let ink = Color32::from_rgb(90, 210, 255);
        painter.circle_stroke(project(target).0, 5., Stroke::new(1.5_f32, ink));
        painter.text(
            pointer + egui::vec2(14., 14.),
            egui::Align2::LEFT_TOP,
            if picking {
                "Базовая точка копирования"
            } else {
                "Точка вставки · плоскость вида"
            },
            egui::FontId::proportional(13.),
            ink,
        );
        if !picking {
            for c in &pending.bundle.contours {
                let Some(z) = pending
                    .bundle
                    .world_heights
                    .get(&c.id)
                    .filter(|z| !z.is_empty())
                else {
                    continue;
                };
                let q =
                    |p: Point, z: f64| project([p[0] + delta[0], p[1] + delta[1], z + delta[2]]).0;
                if c.is_free_beam() {
                    for e in c.beam_path([z[0], *z.last().unwrap()]).windows(2) {
                        painter.line_segment(
                            [
                                q([e[0][0], e[0][1]], e[0][2]),
                                q([e[1][0], e[1][1]], e[1][2]),
                            ],
                            Stroke::new(2_f32, ink),
                        );
                    }
                } else {
                    let outline = pending.bundle.column_outline(c);
                    let points = outline
                        .as_ref()
                        .map_or(c.points.as_slice(), |p| p.as_slice());
                    let n = if outline.is_some() || c.closed() {
                        points.len()
                    } else {
                        points.len().saturating_sub(1)
                    };
                    for &height in z {
                        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)).take(n) {
                            painter.line_segment(
                                [q(*a, height), q(*b, height)],
                                Stroke::new(2_f32, ink),
                            );
                        }
                    }
                    if z.len() > 1 {
                        for p in points {
                            painter.line_segment(
                                [q(*p, z[0]), q(*p, *z.last().unwrap())],
                                Stroke::new(2_f32, ink),
                            );
                        }
                    }
                    if points.len() == 1 && z.len() == 1 {
                        painter.circle_stroke(q(points[0], z[0]), 5., Stroke::new(2_f32, ink));
                    }
                }
            }
        }
        if response.clicked_by(egui::PointerButton::Primary) {
            self.accept_copy_point(ui.ctx(), [target[0], target[1]], Some(target));
        }
    }
    pub(super) fn spatial_clipboard(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        target: Point,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        z: f64,
        snapped: Option<[f64; 3]>,
    ) {
        let Some(op) = &self.clipboard_op else {
            return;
        };
        let (pending, base) = match op {
            Operation::Base(p) => (p, true),
            Operation::Place(p) => (p, false),
        };
        let ink = Color32::from_rgb(90, 210, 255);
        let blink = (ui.input(|i| i.time) * 4.).floor() as i64 % 2 == 0;
        if blink && !base {
            if let Ok(contours) = pending.bundle.moved(target) {
                let walls = contours
                    .iter()
                    .filter(|c| c.kind == Kind::Support)
                    .map(|c| (c.id, c))
                    .collect::<BTreeMap<_, _>>();
                for c in &contours {
                    if let Some(outline) = pending.bundle.column_outline(c) {
                        for height in self.clipboard_wall_heights(c) {
                            for (&a, &b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
                                ui.painter().line_segment(
                                    [
                                        project([a[0], a[1], height]).0,
                                        project([b[0], b[1], height]).0,
                                    ],
                                    Stroke::new(2., ink),
                                );
                                ui.painter().line_segment(
                                    [
                                        project([c.points[0][0], c.points[0][1], height]).0,
                                        project([a[0], a[1], height]).0,
                                    ],
                                    Stroke::new(1., ink),
                                );
                            }
                        }
                        continue;
                    }
                    if c.kind == Kind::WallOpening {
                        if let Some(face) = self.clipboard_wall_opening_face(
                            c,
                            c.parent.and_then(|id| walls.get(&id).copied()),
                            pending.parent,
                        ) {
                            for edge in 0..4 {
                                ui.painter().line_segment(
                                    [project(face[edge]).0, project(face[(edge + 1) % 4]).0],
                                    Stroke::new(2.0_f32, ink),
                                );
                            }
                        }
                        continue;
                    }
                    let support = c.kind == Kind::Support;
                    let closed = c.closed();
                    let points = &c.points;
                    let edges = || {
                        points.windows(2).map(|e| [e[0], e[1]]).chain(
                            (closed && !points.is_empty())
                                .then(|| [*points.last().unwrap(), points[0]]),
                        )
                    };
                    let [bottom, top] = if support {
                        self.clipboard_wall_heights(c)
                    } else if c.kind == Kind::Axis {
                        [self.source_heights(c)[0]; 2]
                    } else {
                        [z, z]
                    };
                    if support {
                        for p in points {
                            ui.painter().line_segment(
                                [
                                    project([p[0], p[1], bottom]).0,
                                    project([p[0], p[1], top]).0,
                                ],
                                Stroke::new(2.0_f32, ink),
                            );
                        }
                        for edge in edges() {
                            ui.painter().line_segment(
                                [
                                    project([edge[0][0], edge[0][1], top]).0,
                                    project([edge[1][0], edge[1][1], top]).0,
                                ],
                                Stroke::new(2.0_f32, ink),
                            );
                        }
                    }
                    for edge in edges() {
                        ui.painter().line_segment(
                            [
                                project([edge[0][0], edge[0][1], bottom]).0,
                                project([edge[1][0], edge[1][1], bottom]).0,
                            ],
                            Stroke::new(2.0_f32, ink),
                        );
                    }
                }
            }
        }
        let at = project(snapped.unwrap_or([target[0], target[1], z])).0;
        let painter = ui.painter().with_clip_rect(response.rect);
        if snapped.is_some() {
            painter.circle_stroke(at, 6., Stroke::new(2., Color32::YELLOW));
            painter.circle_filled(at, 2., Color32::WHITE);
        } else {
            painter.circle_stroke(at, 5., Stroke::new(1.5_f32, ink));
        }
        painter.text(
            at + egui::vec2(14., 14.),
            egui::Align2::LEFT_TOP,
            if base {
                "Базовая точка"
            } else {
                "Точка вставки · активный этаж"
            },
            egui::FontId::proportional(13.),
            ink,
        );
        ui.ctx().request_repaint_after(Duration::from_millis(150));
        if response.clicked_by(egui::PointerButton::Primary) {
            self.accept_copy_point(ui.ctx(), target, None);
        }
    }

    fn clipboard_wall_heights(&self, wall: &Contour) -> [f64; 2] {
        if self.building.enabled {
            wall.placement
                .wall(self.building.extent(self.building.active))
        } else {
            self.support_height.extent()
        }
    }

    fn clipboard_wall_opening_face(
        &self,
        opening: &Contour,
        preview_parent: Option<&Contour>,
        target_parent: Option<u64>,
    ) -> Option<[[f64; 3]; 4]> {
        if let Some(parent) = preview_parent {
            return crate::plan_trace::wall_openings::opening_face(
                opening,
                self.clipboard_wall_heights(parent),
            )
            .ok();
        }
        let target = target_parent.and_then(|id| {
            self.contours.iter().find(|c| {
                c.id == id
                    && c.kind == Kind::Support
                    && (!self.building.enabled || self.building.owner(c.id) == self.building.active)
            })
        });
        for parent in target.into_iter().chain(self.contours.iter().filter(|c| {
            c.kind == Kind::Support
                && (!self.building.enabled || self.building.owner(c.id) == self.building.active)
        })) {
            let mut probe = opening.clone();
            probe.parent = Some(parent.id);
            if let Ok(r) = crate::plan_trace::wall_openings::resolve(
                &probe,
                parent,
                self.clipboard_wall_heights(parent),
            ) {
                return Some(r.rectangle_xyz);
            }
        }
        // Until the cursor reaches a valid host, still show the opening's full
        // outline at the selected/source wall's target-storey height.
        let parent = target.or_else(|| {
            self.contours
                .iter()
                .find(|c| Some(c.id) == opening.parent && c.kind == Kind::Support)
        })?;
        crate::plan_trace::wall_openings::opening_face(opening, self.clipboard_wall_heights(parent))
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> App {
        let mut a = App::default();
        a.begin(Kind::Slab);
        a.choose_tool(Tool::Rectangle);
        a.sketch_click([0., 0.], false);
        a.sketch_click([6000., 4000.], false);
        a.begin(Kind::Hole);
        a.choose_tool(Tool::Rectangle);
        a.sketch_click([1000., 1000.], false);
        a.sketch_click([2000., 2000.], false);
        a.begin(Kind::MeshRegion);
        a.choose_tool(Tool::Rectangle);
        a.sketch_click([3000., 1000.], false);
        a.sketch_click([4000., 2000.], false);
        a.stiffnesses.plate_thickness_mm.insert(1, 350.);
        a.sync_stiffness_sources();
        a.begin(Kind::Support);
        a.sketch_click([0., 500.], false);
        a.sketch_click([6000., 500.], false);
        a.finish();
        a
    }
    #[test]
    fn column_subdivision_survives_copy_distinguishes_duplicates_and_undoes() {
        let mut app = sample();
        app.begin(Kind::Column);
        app.sketch_click([7000., 500.], false);
        let source = app.selected.unwrap();
        app.cancel();
        app.select_only(Some(source));
        app.contours
            .iter_mut()
            .find(|c| c.id == source)
            .unwrap()
            .placement
            .column_subdivide = true;
        let bundle = Bundle::read(&app.copy_bundle().unwrap().text().unwrap())
            .unwrap()
            .unwrap();
        assert!(bundle.contours[0].placement.column_subdivide);
        app.contours
            .iter_mut()
            .find(|c| c.id == source)
            .unwrap()
            .placement
            .column_subdivide = false;
        let before = app.contours.clone();
        app.start_paste(bundle.clone(), None).unwrap();
        app.commit_paste(bundle.base).unwrap();
        assert_eq!(app.contours.len(), before.len() + 1);
        assert!(app.contours.last().unwrap().placement.column_subdivide);
        let history = app.history.len();
        app.start_paste(bundle.clone(), None).unwrap();
        app.commit_paste(bundle.base).unwrap();
        assert_eq!(app.history.len(), history);
        assert_eq!(app.contours.len(), before.len() + 1);
        app.undo();
        assert_eq!(app.contours, before);
    }
    #[test]
    fn floor_replication_preserves_dependents_free_beam_z_and_is_one_undo() {
        let mut app = sample();
        app.building.enabled = true;
        for (id, elevation_mm) in [(2, 3000.), (3, 6500.)] {
            app.building.floors.push(building::Floor {
                id,
                name: format!("Этаж {id}"),
                elevation_mm,
                height_mm: 3000.,
            });
        }
        app.set_kind_lock(Kind::Column, false);
        app.set_kind_lock(Kind::RigidLink, false);
        app.set_kind_lock(Kind::Beam, false);
        let mut column = app.contours[3].clone();
        column.id = 5;
        column.kind = Kind::Column;
        column.points = vec![[7000., 500.]];
        app.contours.push(column);
        app.next_id = 6;
        app.sync_building_objects();
        app.add_bound_rigid_links(4, &[5]).unwrap();
        let mut beam = app.contours[3].clone();
        beam.id = 7;
        beam.kind = Kind::Beam;
        beam.points = vec![[500., 3500.], [5500., 3500.]];
        beam.placement.beam_z_mm = Some(vec![200., 1600.]);
        beam.mesh_size_mm = 200.;
        app.contours.push(beam);
        app.next_id = 8;
        app.load_cases
            .push(super::super::super::loads::LoadCase::new(2));
        app.active_load = 2;
        app.begin(Kind::LoadPoint);
        app.sketch_click([2500., 2500.], false);
        app.cancel();
        app.active_load = 1;
        app.result_by_combinations = false;
        // Tree selection makes case 2 visible even while case 1 is active.
        app.tree_load_selection.insert(8);
        app.contours[0].placement.movement_locked = true;
        app.sync_building_objects();
        app.sync_stiffness_sources();
        let design = app.stiffnesses.designs.keys().next_back().unwrap() + 1;
        app.stiffnesses.designs.insert(
            design,
            Design {
                name: "Индивидуальное конструирование стены".into(),
                bar: false,
                settings: crate::plan_trace::reinforcement::Settings {
                    shell: crate::plan_trace::reinforcement::ShellSettings {
                        minimum_percent: 0.3,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
        );
        app.stiffnesses.contour_designs.insert(4, design);
        assert_eq!(app.contours.len(), 8);
        let originals = app.contours.clone();
        let building = app.building.clone();
        let assignments = app.stiffnesses.assignments.clone();
        let material_assignments = app.stiffnesses.contour_materials.clone();
        let design_assignments = app.stiffnesses.contour_designs.clone();
        let history = app.history.len();
        let ids = [1, 4, 5, 7, 8];
        let floors = BTreeSet::from([1, 2, 3]);
        app.select_ids(ids, egui::Modifiers::NONE);
        assert_eq!(app.replicate_contours_to_floors(&ids, &floors).unwrap(), 16);
        assert_eq!(app.history.len(), history + 1);
        assert_eq!(app.selection_ids, BTreeSet::from(ids));
        let mut linked_originals = originals.clone();
        for c in &mut linked_originals {
            c.placement.floor_group = Some(c.id);
        }
        assert_eq!(&app.contours[..8], linked_originals.as_slice());
        assert_eq!(app.building.active, 1);
        for floor in [2, 3] {
            let copy = |kind| {
                app.contours
                    .iter()
                    .find(|c| c.kind == kind && app.building.owner(c.id) == floor)
                    .unwrap()
            };
            let slab = copy(Kind::Slab);
            assert!(slab.placement.movement_locked);
            assert_eq!(copy(Kind::Hole).parent, Some(slab.id));
            assert_eq!(copy(Kind::MeshRegion).parent, Some(slab.id));
            assert_eq!(
                copy(Kind::RigidLink).placement.rigid_link_targets,
                Some([copy(Kind::Column).id, copy(Kind::Support).id])
            );
            let delta = app.building.floor(floor).elevation_mm;
            assert_eq!(
                copy(Kind::Beam).placement.beam_z_mm,
                Some(vec![200. + delta, 1600. + delta])
            );
            assert_eq!(copy(Kind::Beam).mesh_size_mm, 200.);
            assert_eq!(copy(Kind::LoadPoint).load.as_ref().unwrap().case_id, 2);
            for original in &originals {
                let copied = copy(original.kind);
                assert_eq!(copied.points, original.points);
                if let Some(section) = assignments.get(&original.id) {
                    assert_eq!(app.stiffnesses.assignments[&copied.id], *section);
                    assert_eq!(
                        app.stiffnesses.material_id(copied.id),
                        app.stiffnesses.material_id(original.id)
                    );
                }
            }
            assert_eq!(
                app.stiffnesses.design_id(copy(Kind::Support).id),
                Some(design)
            );
        }
        let after = app.contours.clone();
        let next_id = app.next_id;
        assert_eq!(app.replicate_contours_to_floors(&ids, &floors).unwrap(), 0);
        assert_eq!(app.contours, after);
        assert_eq!(app.next_id, next_id);
        assert_eq!(app.history.len(), history + 1);
        app.undo();
        assert_eq!(app.contours, originals);
        assert_eq!(app.building, building);
        assert_eq!(app.stiffnesses.assignments, assignments);
        assert_eq!(app.stiffnesses.contour_materials, material_assignments);
        assert_eq!(app.stiffnesses.contour_designs, design_assignments);
        assert_eq!(app.history.len(), history);
    }

    #[test]
    fn floor_replication_validates_all_destinations_before_insertion_and_respects_locks() {
        let mut app = sample();
        app.cancel();
        app.building.enabled = true;
        for id in [2, 3] {
            app.building.floors.push(building::Floor {
                id,
                name: format!("Этаж {id}"),
                elevation_mm: (id - 1) as f64 * 3000.,
                height_mm: 3000.,
            });
        }
        let mut destination = app.contours[0].clone();
        destination.id = 5;
        app.contours.push(destination);
        app.building.contour_floors.insert(5, 2);
        app.next_id = 6;
        app.sync_stiffness_sources();
        let before = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let history = app.history.len();
        // Floor 2 can receive the hole; floor 3 has no slab. Neither is changed.
        assert!(app
            .replicate_contours_to_floors(&[2], &BTreeSet::from([2, 3]))
            .is_err());
        assert_eq!(serde_json::to_vec(&app.project_snapshot()).unwrap(), before);
        assert_eq!(app.history.len(), history);
        assert_eq!(app.next_id, 6);
        app.input_locked = true;
        assert!(app
            .replicate_contours_to_floors(&[1], &BTreeSet::from([2]))
            .is_err());
        app.input_locked = false;
        app.selection_filter[0] = false;
        assert!(app
            .replicate_contours_to_floors(&[1], &BTreeSet::from([2]))
            .is_err());
        app.selection_filter[0] = true;
        app.set_kind_lock(Kind::Slab, true);
        assert!(app
            .replicate_contours_to_floors(&[1], &BTreeSet::from([2]))
            .is_err());
        assert_eq!(app.contours.len(), 5);
        assert_eq!(app.history.len(), history);
    }
    #[test]
    fn normal_paste_to_other_floor_keeps_exact_xy_and_same_floor_still_places() {
        let mut a = sample();
        a.building.enabled = true;
        a.sync_building_objects();
        let ids = a.contours.iter().map(|c| c.id).collect::<Vec<_>>();
        a.select_ids(ids.clone(), egui::Modifiers::NONE);
        let bundle = Bundle::read(&a.copy_bundle().unwrap().text().unwrap())
            .unwrap()
            .unwrap();
        let originals = bundle.contours.clone();
        a.building.floors.push(building::Floor {
            id: 2,
            name: "2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        a.change_floor(2);
        a.paste_bundle(bundle.clone(), None).unwrap();
        assert!(a.clipboard_op.is_none());
        let copied = a
            .contours
            .iter()
            .filter(|c| !ids.contains(&c.id))
            .collect::<Vec<_>>();
        assert_eq!(copied.len(), originals.len());
        for (source, copy) in originals.iter().zip(copied) {
            assert_eq!(source.points, copy.points);
            assert_eq!(a.building.owner(copy.id), 2);
        }
        let after_first = a.contours.clone();
        let history = a.history.len();
        let next_id = a.next_id;
        a.paste_bundle(bundle.clone(), None).unwrap();
        assert_eq!(a.contours, after_first);
        assert_eq!(a.history.len(), history);
        assert_eq!(a.next_id, next_id);
        assert!(a.clipboard_op.is_none());
        assert!(a.status.contains("Пропущено совпадающих объектов: 4"));
        a.undo();
        assert_eq!(a.contours, originals);
        a.change_floor(1);
        a.paste_bundle(bundle, None).unwrap();
        assert!(a.clipboard_op.is_some());
    }

    #[test]
    fn paste_reuses_a_matching_slab_and_keeps_new_children() {
        let mut app = sample();
        app.select_only(Some(1));
        let bundle = app.copy_bundle().unwrap();
        let mut slab_only = bundle.clone();
        slab_only.contours.retain(|c| c.kind == Kind::Slab);
        let target = [13000., 7000.];
        app.start_paste(slab_only, None).unwrap();
        app.commit_paste(target).unwrap();
        let slab = app.contours.last_mut().unwrap();
        let slab_id = slab.id;
        slab.points.rotate_left(1);

        let before = app.contours.len();
        app.start_paste(bundle.clone(), None).unwrap();
        app.commit_paste(target).unwrap();
        assert_eq!(app.contours.len(), before + 2);
        assert!(app.contours[before..]
            .iter()
            .all(|c| c.parent == Some(slab_id)));
        assert!(app.status.contains("Пропущено совпадающих: 1"));

        app.start_paste(bundle, None).unwrap();
        app.commit_paste(target).unwrap();
        assert_eq!(app.contours.len(), before + 2);
        app.undo();
        assert_eq!(app.contours.len(), before);
    }

    #[test]
    fn coincident_loads_with_different_cases_elevations_or_intensities_are_distinct() {
        let mut app = sample();
        app.begin(Kind::LoadPoint);
        let point = [2500., 2500.];
        app.sketch_click(point, false);
        let data = app.copy_bundle().unwrap();
        let before = app.contours.len();
        app.load_cases
            .push(crate::plan_trace::loads::LoadCase::new(2));
        app.active_load = 2;

        for (height, magnitude) in [(0., 1.), (100., 1.), (100., 2.), (100., 2.)] {
            let mut data = data.clone();
            let load = &mut data.contours[0];
            load.placement.slab.offset_mm = height;
            load.load.as_mut().unwrap().magnitude.value = magnitude;
            app.start_paste(data, None).unwrap();
            app.commit_paste(point).unwrap();
        }
        assert_eq!(app.contours.len(), before + 3);
        assert!(app.contours[before..]
            .iter()
            .all(|c| c.load.as_ref().unwrap().case_id == 2));
    }
    #[test]
    fn copying_between_floors_keeps_nested_parent_ids_materials_and_undo() {
        let mut a = sample();
        a.building.enabled = true;
        a.sync_building_objects();
        let old_ids = a.contours.iter().map(|c| c.id).collect::<Vec<_>>();
        a.select_ids(old_ids.clone(), egui::Modifiers::default());
        let bundle = a.copy_bundle().unwrap();
        a.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        a.change_floor(2);
        a.start_paste(bundle, None).unwrap();
        a.commit_paste([3000., 2000.]).unwrap();
        let copies = a
            .contours
            .iter()
            .filter(|c| !old_ids.contains(&c.id))
            .collect::<Vec<_>>();
        assert!(!copies.is_empty());
        for c in &copies {
            assert_eq!(a.building.owner(c.id), 2);
            if let Some(parent) = c.parent {
                assert!(copies.iter().any(|p| p.id == parent));
            }
        }
        assert!(copies
            .iter()
            .filter(|c| c.kind == Kind::Slab)
            .all(|c| a.materials.contains_key(&c.id)));
        a.undo();
        assert_eq!(a.contours.iter().map(|c| c.id).collect::<Vec<_>>(), old_ids);
    }
    #[test]
    fn group_copy_keeps_children_materials_new_ids_and_is_one_undo() {
        let mut a = sample();
        a.select_ids([1, 4], egui::Modifiers::NONE);
        let before = a.contours.clone();
        let history = a.history.len();
        let data = a.copy_bundle().unwrap();
        assert_eq!(data.contours.len(), 4);
        assert_eq!(data.base, [3000., 2000.]);
        let data = Bundle::read(&data.text().unwrap()).unwrap().unwrap();
        a.start_paste(data, None).unwrap();
        assert_eq!(a.contours, before);
        a.commit_paste([13000., 7000.]).unwrap();
        assert_eq!(a.contours.len(), 8);
        assert_eq!(a.history.len(), history + 1);
        assert_eq!(&a.contours[..4], before.as_slice());
        let slab = a.contours[4..]
            .iter()
            .find(|c| c.kind == Kind::Slab)
            .unwrap();
        assert_ne!(slab.id, 1);
        assert_eq!(a.materials[&slab.id].thickness_mm, 350.);
        assert!(a.contours[4..]
            .iter()
            .filter(|c| matches!(c.kind, Kind::Hole | Kind::MeshRegion | Kind::LoadHole))
            .all(|c| c.parent == Some(slab.id)));
        for original in &before {
            let copy = a.contours[4..]
                .iter()
                .find(|c| c.kind == original.kind)
                .unwrap();
            let mut expected = original.clone();
            expected.translate([10000., 5000.]).unwrap();
            assert_eq!(copy.points, expected.points);
            assert_eq!(copy.curves, expected.curves);
        }
        a.undo();
        assert_eq!(a.contours, before);
    }
    #[test]
    fn clipboard_preserves_contour_material_and_color_without_duplicating_section() {
        let mut source = sample();
        source.sync_stiffness_sources();
        let section = source.stiffnesses.plate_thickness_mm[&4];
        let old = source.stiffnesses.material_id(4).unwrap();
        let mut material = source.stiffnesses.elastic[&old].clone();
        material.name = "Материал стены из буфера".into();
        material.primary.e_mpa = 28000.;
        material.alternative.e_mpa = 24000.;
        let color = [12, 34, 56];
        let override_id = source
            .stiffnesses
            .import_named_material(material.clone(), Some(color));
        source.stiffnesses.contour_materials.insert(4, override_id);
        source.select_only(Some(4));
        let text = source.copy_bundle().unwrap().text().unwrap();

        let mut target = sample();
        target.sync_stiffness_sources();
        let before = target.stiffnesses.entries.len();
        target
            .start_paste(Bundle::read(&text).unwrap().unwrap(), None)
            .unwrap();
        target.commit_paste([13000., 500.]).unwrap();
        let id = target.contours.last().unwrap().id;
        let imported = target.stiffnesses.material_id(id).unwrap();
        assert_eq!(target.stiffnesses.entries.len(), before);
        assert_eq!(target.stiffnesses.plate_thickness_mm[&id], section);
        assert_eq!(target.stiffnesses.elastic[&imported], material);
        assert_eq!(target.stiffnesses.material_colors[&imported], color);
    }
    #[test]
    fn clipboard_preserves_explicit_and_inherited_plate_designs_independently() {
        let mut source = sample();
        source.sync_stiffness_sources();
        let inherited =
            source.stiffnesses.designs[&source.stiffnesses.design_id(1).unwrap()].clone();
        let design = Design {
            name: "Конструирование стены из буфера".into(),
            bar: false,
            settings: crate::plan_trace::reinforcement::Settings {
                shell: crate::plan_trace::reinforcement::ShellSettings {
                    minimum_percent: 0.25,
                    ..Default::default()
                },
                ..Default::default()
            },
        };
        let override_id = source.stiffnesses.designs.keys().next_back().unwrap() + 1;
        source
            .stiffnesses
            .designs
            .insert(override_id, design.clone());
        source.stiffnesses.contour_designs.insert(4, override_id);
        source.select_ids([1, 4], egui::Modifiers::NONE);
        let data = Bundle::read(&source.copy_bundle().unwrap().text().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(data.named_designs[&1], inherited);
        assert_eq!(data.named_designs[&4], design);

        let mut target = sample();
        target.sync_stiffness_sources();
        let designs = target.stiffnesses.contour_designs.clone();
        let section_count = target.stiffnesses.entries.len();
        target.start_paste(data, None).unwrap();
        target.commit_paste([13000., 7000.]).unwrap();
        assert_eq!(target.stiffnesses.entries.len(), section_count);
        for (kind, original, expected) in [(Kind::Slab, 1, inherited), (Kind::Support, 4, design)] {
            let copy = target.contours[4..]
                .iter()
                .find(|c| c.kind == kind)
                .unwrap();
            let id = target.stiffnesses.contour_designs[&copy.id];
            assert_eq!(target.stiffnesses.designs[&id], expected);
            assert_eq!(
                target.stiffnesses.plate_thickness_mm[&copy.id],
                target.stiffnesses.plate_thickness_mm[&original]
            );
        }
        target.undo();
        assert_eq!(target.contours.len(), 4);
        assert_eq!(target.stiffnesses.contour_designs, designs);
    }
    #[test]
    fn standalone_child_reparents_at_destination_and_invalid_place_is_atomic() {
        let mut a = sample();
        a.select_only(Some(2));
        let data = a.copy_bundle().unwrap();
        a.start_paste(data, None).unwrap();
        let before = a.contours.clone();
        let history = a.history.len();
        let id = a.next_id;
        assert!(a.commit_paste([10000., 10000.]).is_err());
        assert_eq!(a.contours, before);
        assert_eq!(a.history.len(), history);
        assert_eq!(a.next_id, id);
        assert!(a.clipboard_op.is_some());
        a.commit_paste([4500., 3000.]).unwrap();
        let last = a.contours.last().unwrap();
        assert_eq!(last.kind, Kind::Hole);
        assert_eq!(last.parent, Some(1));
    }
    #[test]
    fn clipboard_events_keep_text_editing_and_paste_respects_locks_and_cancel() {
        let ctx = egui::Context::default();
        let mut a = sample();
        a.select_only(Some(4));
        let out = crate::plan_trace::headless::pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Copy],
                ..Default::default()
            },
            |ctx| a.clipboard_keys(ctx),
        );
        let text = out
            .platform_output
            .commands
            .iter()
            .find_map(|c| {
                if let egui::OutputCommand::CopyText(s) = c {
                    Some(s.clone())
                } else {
                    None
                }
            })
            .expect("clipboard text");
        let data = Bundle::read(&text).unwrap().unwrap();
        let before = a.contours.clone();
        a.input_locked = true;
        assert!(a.start_paste(data.clone(), None).is_err());
        assert_eq!(a.contours, before);
        a.input_locked = false;
        let _ = crate::plan_trace::headless::pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Paste(text.clone())],
                ..Default::default()
            },
            |ctx| a.clipboard_keys(ctx),
        );
        assert!(matches!(a.clipboard_op, Some(Operation::Place(_))));
        a.undo();
        assert!(a.clipboard_op.is_none());
        assert_eq!(a.contours, before);
        // Text input focus must retain standard native clipboard handling.
        let _ = crate::plan_trace::headless::ui(
            &ctx,
            egui::RawInput {
                events: vec![],
                ..Default::default()
            },
            |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let r = ui.text_edit_singleline(&mut a.status);
                    r.request_focus();
                });
            },
        );
        let _ = crate::plan_trace::headless::pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Paste(text)],
                ..Default::default()
            },
            |ctx| a.clipboard_keys(ctx),
        );
        assert!(a.clipboard_op.is_none());
        a.start_paste(data, None).unwrap();
        a.cancel();
        assert_eq!(a.contours, before);
    }
    #[test]
    fn base_point_changes_pivot_and_invalid_clipboard_never_starts_preview() {
        let mut a = sample();
        a.select_only(Some(4));
        let before = a.contours.clone();
        a.copy_base_command();
        let Some(Operation::Base(mut pending)) = a.clipboard_op.take() else {
            panic!("choose base")
        };
        pending.bundle.base = [0., 500.];
        let text = pending.bundle.text().unwrap();
        a.start_paste(Bundle::read(&text).unwrap().unwrap(), None)
            .unwrap();
        a.commit_paste([1000., 1500.]).unwrap();
        assert_eq!(
            a.contours.last().unwrap().points,
            vec![[1000., 1500.], [7000., 1500.]]
        );
        assert_eq!(&a.contours[..before.len()], before.as_slice());
        assert!(Bundle::read("unrelated clipboard text").unwrap().is_none());
        assert!(Bundle::read(&format!("{PREFIX}{{}}")).is_err());
        let mut data = a.copy_bundle().unwrap();
        data.contours[0].points.clear();
        data.contours[0].curves.clear();
        assert!(Bundle::read(&data.text().unwrap()).is_err());
    }
    #[test]
    fn spatial_copy_base_snaps_to_a_visible_node_at_its_actual_height() {
        let mut app = sample();
        app.building.enabled = true;
        app.building.floors[0].height_mm = 3000.;
        app.spatial.enabled = true;
        app.snap_settings.geometry_nodes = true;
        app.select_only(Some(4));
        app.copy_base_command();
        let project = |[x, y, z]: [f64; 3]| {
            (
                egui::pos2(
                    (50. + x * 0.1 + z * 0.03) as f32,
                    (60. + y * 0.1 + z * 0.04) as f32,
                ),
                z,
            )
        };
        let node = project([0., 500., 3000.]).0;
        let pointer = node + egui::vec2(3., 0.);
        let ctx = egui::Context::default();
        let frame = |app: &mut App, events| {
            crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 800.))),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        let (rect, response) =
                            ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                        app.spatial_source_interaction(
                            ui,
                            &response,
                            rect,
                            &project,
                            0.,
                            &[],
                            None,
                        );
                    });
                },
            )
        };
        frame(&mut app, vec![]);
        let hover = frame(&mut app, vec![egui::Event::PointerMoved(pointer)]);
        assert!(hover.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Circle(circle) if circle.center == node && circle.stroke.color == Color32::YELLOW)
        }));
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos: pointer,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        let Some(Operation::Place(pending)) = &app.clipboard_op else {
            panic!("choose placement")
        };
        assert_eq!(pending.bundle.base, [0., 500.]);
    }
    #[test]
    fn base_point_mouse_then_place_click_does_not_move_sources_or_start_a_frame() {
        fn frame(ctx: &egui::Context, a: &mut App, events: Vec<egui::Event>) -> Rect {
            let mut rect = Rect::NOTHING;
            let _ = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 800.))),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        rect = ui.available_rect_before_wrap();
                        a.canvas(ui);
                    });
                },
            );
            rect
        }
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let ctx = egui::Context::default();
        let mut a = sample();
        a.fit = false;
        a.camera = Camera {
            center: [3000., 2000.],
            zoom: 0.1,
            angle: 0.,
            plane: None,
        };
        a.select_only(Some(4));
        a.copy_base_command();
        let before = a.contours.clone();
        let history = a.history.len();
        let rect = frame(&ctx, &mut a, vec![]);
        frame(&ctx, &mut a, vec![]);
        let base = a.camera.screen([0., 500.], rect);
        frame(
            &ctx,
            &mut a,
            vec![egui::Event::PointerMoved(base), button(base, true)],
        );
        frame(&ctx, &mut a, vec![button(base, false)]);
        assert!(matches!(a.clipboard_op, Some(Operation::Place(_))));
        assert_eq!(a.contours, before);
        assert!(a.drag.is_none() && a.selection_start.is_none());
        let target = a.camera.screen([2000., 1500.], rect);
        frame(&ctx, &mut a, vec![egui::Event::PointerMoved(target)]);
        assert_eq!(a.contours, before);
        frame(&ctx, &mut a, vec![button(target, true)]);
        frame(&ctx, &mut a, vec![button(target, false)]);
        assert!(matches!(a.clipboard_op, Some(Operation::Place(_))));
        assert_eq!(a.contours.len(), before.len() + 1);
        assert_eq!(
            a.contours.last().unwrap().points,
            vec![[2000., 1500.], [8000., 1500.]]
        );
        assert_eq!(&a.contours[..before.len()], before.as_slice());
        assert_eq!(a.history.len(), history + 1);
    }
    #[test]
    fn copied_load_uses_active_case_preserves_units_and_keeps_mesh() {
        let mut a = sample();
        a.begin(Kind::LoadPoint);
        a.sketch_click([2500., 2500.], false);
        let data = a.copy_bundle().unwrap();
        a.load_cases
            .push(super::super::super::loads::LoadCase::new(2));
        a.active_load = 2;
        a.fe_mesh = Some(super::super::super::meshing::Mesh {
            building: None,
            quads: vec![],
            constrained_nodes: Default::default(),
            constrained_edges: Default::default(),
            nodes: vec![],
            elements: vec![],
            edges: vec![],
            support_boundary: Default::default(),
        });
        let magnitude = data.contours[0].load.as_ref().unwrap().magnitude;
        a.start_paste(data, None).unwrap();
        a.commit_paste([3000., 3000.]).unwrap();
        let data = a.contours.last().unwrap().load.as_ref().unwrap();
        assert_eq!(data.case_id, 2);
        assert_eq!(data.magnitude, magnitude);
        assert!(a.fe_mesh.is_some());
    }
}
