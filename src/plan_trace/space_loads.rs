//! Derived ordinary Z area loads. Geometry remains owned by the source space/type.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Owned {
    pub id: u64,
    pub space: u64,
    pub template: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_trace::fem;
    use crate::plan_trace::loads::{ForceUnits, Magnitude};
    fn fixture() -> App {
        let mut app = App::new_project();
        app.building.enabled = true;
        app.begin(Kind::Space);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([6000., 4000.], false);
        app.cancel();
        app.sync_building_objects();
        let id = app.spaces.data.add("Жилое".into());
        let case = app.load_cases[0].id;
        app.spaces.data.types.get_mut(&id).unwrap().loads = vec![
            super::super::types::AreaLoad {
                id: 1,
                case: Some(case),
                magnitude: Magnitude {
                    value: 0.1,
                    units: ForceUnits::TonForce,
                },
            },
            super::super::types::AreaLoad {
                id: 2,
                case: Some(case),
                magnitude: Magnitude {
                    value: 0.2,
                    units: ForceUnits::TonForce,
                },
            },
        ];
        app.contours[0].placement.space_type_id = Some(id);
        app
    }
    #[test]
    fn type_loads_are_additive_stable_and_follow_geometry_without_replacing_manual_loads() {
        let mut app = fixture();
        app.sync_space_loads().unwrap();
        assert_eq!(app.contours.len(), 3);
        let owned = app.spaces.data.owned.clone();
        let before = app.contours.clone();
        let next = app.next_id;
        app.sync_space_loads().unwrap();
        assert_eq!(app.contours, before);
        assert_eq!(app.next_id, next);
        assert_eq!(app.spaces.data.owned, owned);
        let resultant = app
            .contours
            .iter()
            .filter(|c| managed(c))
            .map(|c| {
                let l = c.load.as_ref().unwrap();
                assert!(l.additive);
                assert!(!app.selectable(c));
                assert!(app.generator_readonly(c.id));
                geometry::area(&c.points).abs() / 1e6
                    * l.magnitude.in_units(ForceUnits::KiloNewton, 10.)
            })
            .sum::<f64>();
        assert!((resultant - 72.).abs() < 1e-8);
        let mut manual = app.contours[1].clone();
        manual.id = app.next_id;
        app.next_id += 1;
        manual.placement.space_load = None;
        let manual_id = manual.id;
        app.contours.push(manual.clone());
        app.contours[0].translate([1000., 0.]).unwrap();
        app.sync_space_loads().unwrap();
        for c in app.contours.iter().filter(|c| managed(c)) {
            assert_eq!(c.points, app.contours[0].points);
        }
        assert_eq!(
            app.contours.iter().find(|c| c.id == manual_id).unwrap(),
            &manual
        );
        app.contours.retain(|c| c.kind != Kind::Space);
        app.sync_space_loads().unwrap();
        assert_eq!(app.contours, vec![manual]);
    }
    #[test]
    fn ordinary_area_load_assembly_and_lira_export_receive_the_sum_of_type_loads() {
        let mut app = fixture();
        app.load_cases[0].kind = crate::plan_trace::loads::LoadType::Temporary;
        let mut slab = app.contours[0].clone();
        slab.kind = Kind::Slab;
        slab.id = 100;
        slab.placement.space_type_id = None;
        app.contours.push(slab);
        app.sync_building_objects();
        app.sync_stiffness_sources();
        app.sync_space_loads().unwrap();
        let mesh = crate::plan_trace::meshing::generate(&app.contours, 1000.).unwrap();
        let (scene, loads) = fem::lira_model(
            &mesh,
            &app.contours,
            &app.materials,
            &app.load_cases,
            10.,
            1000.,
            &fem::shell::Settings::default(),
        )
        .unwrap();
        let total = loads.iter().map(|l| l.resultant(&scene)[0]).sum::<f64>();
        assert!((total.abs() - 72.).abs() < 1e-7, "{total}");
        if let Some(path) = std::env::var_os("FEM_SPACE_TYPES_QA_PROJECT") {
            let mut roof = app
                .contours
                .iter()
                .find(|c| c.kind == Kind::Slab)
                .unwrap()
                .clone();
            roof.id = 101;
            roof.placement.slab.offset_mm = 3000.;
            app.contours.push(roof);
            app.next_id = app.next_id.max(102);
            app.spaces.data.types.values_mut().next().unwrap().purpose = "Жилое помещение".into();
            app.sync_building_objects();
            app.sync_stiffness_sources();
            app.sync_space_loads().unwrap();
            app.write_soil_project(&std::path::PathBuf::from(path))
                .unwrap();
        }
    }
    #[test]
    fn shared_type_changes_roundtrip_and_undo_keep_derived_ids_without_extra_history() {
        let mut app = fixture();
        app.sync_space_loads().unwrap();
        let ids = app.spaces.data.owned.clone();
        app.push_space_types_undo();
        let depth = app.history.len();
        app.spaces.data.types.values_mut().next().unwrap().loads[0]
            .magnitude
            .value = 0.4;
        app.sync_space_loads().unwrap();
        assert_eq!(app.spaces.data.owned, ids);
        assert_eq!(app.history.len(), depth);
        app.undo();
        app.sync_space_loads().unwrap();
        assert_eq!(
            app.spaces.data.types.values().next().unwrap().loads[0]
                .magnitude
                .value,
            0.1
        );
        assert_eq!(app.spaces.data.owned, ids);
        let path =
            std::env::temp_dir().join(format!("space-loads-{}.slab.zip", std::process::id()));
        app.write_soil_project(&path).unwrap();
        let mut loaded = App::new_project();
        loaded.load_project_path(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(loaded.contours, app.contours);
        assert_eq!(loaded.spaces.data, app.spaces.data);
        let before = loaded.contours.clone();
        let depth = loaded.history.len();
        loaded.sync_space_loads().unwrap();
        assert_eq!(loaded.contours, before);
        assert_eq!(loaded.history.len(), depth);
    }
}
pub(super) struct Cache {
    inputs: Vec<Contour>,
    types: BTreeMap<u64, super::types::SpaceType>,
    building: building::Building,
    cases: BTreeSet<u64>,
}
fn managed(c: &Contour) -> bool {
    c.kind == Kind::LoadArea && c.placement.space_load.is_some()
}
fn relevant(c: &&Contour) -> bool {
    c.kind == Kind::Space || managed(c)
}
impl App {
    pub(in super::super) fn sync_space_loads(&mut self) -> Result<(), String> {
        if self.analysis_job.is_some()
            || self.mesh_job.is_some()
            || self.drag.is_some()
            || self.arc_placement.is_some()
            || self.scaling_op.is_some()
            || self.clipboard_op.is_some()
        {
            return Ok(());
        }
        let cases = self
            .load_cases
            .iter()
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        if self.spaces.load_cache.as_ref().is_some_and(|old| {
            old.types == self.spaces.data.types
                && old.building == self.building
                && old.cases == cases
                && old.inputs.iter().eq(self.contours.iter().filter(relevant))
        }) {
            return Ok(());
        }
        let old = self
            .contours
            .iter()
            .filter(|c| managed(c))
            .map(|c| (c.id, c))
            .collect::<BTreeMap<_, _>>();
        let previous = self
            .spaces
            .data
            .owned
            .iter()
            .map(|o| ((o.space, o.template), o.id))
            .chain(old.values().filter_map(|c| {
                c.placement
                    .space_load
                    .map(|[space, template]| ((space, template), c.id))
            }))
            .collect::<BTreeMap<_, _>>();
        let mut used = self
            .contours
            .iter()
            .filter(|c| !managed(c))
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        let mut next = self.next_id.max(
            self.contours
                .iter()
                .map(|c| c.id)
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        );
        let mut generated = vec![];
        let mut owned = vec![];
        let mut owners = BTreeMap::new();
        for source in self.contours.iter().filter(|c| c.kind == Kind::Space) {
            let Some(t) = source
                .placement
                .space_type_id
                .and_then(|id| self.spaces.data.types.get(&id))
            else {
                continue;
            };
            for template in &t.loads {
                let Some(case) = template.case.filter(|id| cases.contains(id)) else {
                    continue;
                };
                if template.magnitude.value == 0. {
                    continue;
                }
                let id = if let Some(&id) = previous
                    .get(&(source.id, template.id))
                    .filter(|id| !used.contains(*id))
                {
                    id
                } else {
                    let id = next;
                    next = next
                        .checked_add(1)
                        .ok_or("Исчерпаны ID нагрузок пространств")?;
                    id
                };
                used.insert(id);
                let mut c:Contour=serde_json::from_value(serde_json::json!({"id":id,"kind":"LoadArea","points":source.points,"curves":source.curves,"parent":null,"support_open":false,"load":null,"refinement":null})).map_err(|e|e.to_string())?;
                c.name = format!("Пространство {} · нагрузка {}", source.id, template.id);
                c.placement.space_load = Some([source.id, template.id]);
                c.placement.slab = source.placement.slab;
                c.load = Some(crate::plan_trace::loads::LoadData {
                    direction: crate::plan_trace::loads::Direction::Z,
                    moment: false,
                    additive: true,
                    name: c.name.clone(),
                    mesh_constraint: false,
                    case_id: case,
                    magnitude: template.magnitude,
                    closed: true,
                });
                c.rebuild()?;
                owners.insert(id, self.building.owner(source.id));
                generated.push(c);
                owned.push(Owned {
                    id,
                    space: source.id,
                    template: template.id,
                });
                if generated.len() > 100000 {
                    return Err("Слишком много нагрузок пространств".into());
                }
            }
        }
        let changed = generated.len() != old.len()
            || generated.iter().any(|c| {
                old.get(&c.id).is_none_or(|old| **old != *c)
                    || self.building.owner(c.id) != owners[&c.id]
            });
        if changed {
            let old_ids = old.keys().copied().collect::<BTreeSet<_>>();
            drop(old);
            self.contours.retain(|c| !managed(c));
            self.contours.extend(generated);
            self.building
                .contour_floors
                .retain(|id, _| !old_ids.contains(id));
            self.building.contour_floors.extend(owners);
            self.next_id = next;
            self.analysis = None;
            self.analysis_input = None;
            self.combination_cache = None;
            self.alternative_cache = Default::default();
            self.source_view = None;
            self.load_scale_key = None;
            self.invalidate_scene_buffers();
            self.rebuild_index();
            self.prune_selection();
        }
        self.spaces.data.owned = owned;
        self.spaces.readonly = self.spaces.data.owned.iter().map(|o| o.id).collect();
        self.spaces.load_cache = Some(Cache {
            inputs: self.contours.iter().filter(relevant).cloned().collect(),
            types: self.spaces.data.types.clone(),
            building: self.building.clone(),
            cases,
        });
        Ok(())
    }
}
