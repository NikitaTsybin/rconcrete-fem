//! Persistent storey instances. IDs and ownership stay local to each instance.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, PartialEq)]
pub(super) struct Snapshot {
    contour: Contour,
    assignments: [Option<u64>; 3],
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> App {
        let mut app = App::default();
        app.building.enabled = true;
        for id in 2..=3 {
            app.building.floors.push(building::Floor {
                id,
                name: format!("Этаж {id}"),
                elevation_mm: (id - 1) as f64 * 3000.,
                height_mm: 3000.,
            });
        }
        app.contours = vec![serde_json::from_value(serde_json::json!({"id":1,"kind":"Slab","points":[[0,0],[4000,0],[4000,4000],[0,4000]],"parent":null,"support_open":false,"load":null,"refinement":null,"curves":[]})).unwrap()];
        app.next_id = 2;
        app.sync_building_objects();
        app
    }
    #[test]
    fn linked_floor_edits_from_a_copy_persist_and_undo_as_one_operation() {
        let mut app = fixture();
        app.replicate_contours_to_floors(&[1], &BTreeSet::from([1, 2, 3]))
            .unwrap();
        assert_eq!(app.contours.len(), 3);
        assert_eq!(app.linked_instance_floors(&[2]), BTreeSet::from([1, 2, 3]));
        let before = app.contours.clone();
        app.push_contour_property_undo();
        app.contours[1].points[1][0] = 4500.;
        app.contours[1].name = "Связанные плиты".into();
        app.contours[1].mesh_size_mm = 250.;
        app.sync_building_objects();
        assert!(app.contours.iter().all(|c| c.points[1][0] == 4500.
            && c.mesh_size_mm == 250.
            && c.name == "Связанные плиты"));
        app.undo();
        assert_eq!(app.contours, before);
        let saved = serde_json::to_vec(&app.contours).unwrap();
        app.contours = serde_json::from_slice(&saved).unwrap();
        app.building_sync = Default::default();
        app.sync_building_objects();
        app.contours[2].mesh_size_mm = 175.;
        app.sync_building_objects();
        assert!(app.contours.iter().all(|c| c.mesh_size_mm == 175.));
    }
    #[test]
    fn linked_floor_membership_removes_and_restores_instances_without_duplicates() {
        let mut app = fixture();
        app.replicate_contours_to_floors(&[1], &BTreeSet::from([1, 2, 3]))
            .unwrap();
        let before = app.contours.clone();
        app.building.active = 2;
        app.replicate_contours_to_floors(&[2], &BTreeSet::from([2, 3]))
            .unwrap();
        assert_eq!(app.contours.len(), 2);
        assert!(!app.contours.iter().any(|c| c.id == 1));
        assert!(app.has_linked_floor_copies(&[2]));
        app.replicate_contours_to_floors(&[2], &BTreeSet::from([2]))
            .unwrap();
        assert_eq!(app.linked_instance_floors(&[2]), BTreeSet::from([2]));
        assert!(!app.has_linked_floor_copies(&[2]));
        assert!(app
            .replicate_contours_to_floors(&[2], &BTreeSet::new())
            .is_err());
        assert_eq!(app.linked_instance_floors(&[2]), BTreeSet::from([2]));
        app.undo();
        assert!(app.has_linked_floor_copies(&[2]));
        app.undo();
        assert_eq!(app.contours, before);
        let history = app.history.len();
        app.replicate_contours_to_floors(&[2], &BTreeSet::from([1, 2, 3]))
            .unwrap();
        assert_eq!(app.contours.len(), 3);
        assert_eq!(app.history.len(), history);
    }
    #[test]
    fn linked_floor_geometry_respects_locked_instances() {
        let mut app = fixture();
        app.replicate_contours_to_floors(&[1], &BTreeSet::from([1, 2]))
            .unwrap();
        app.contours[1].placement.movement_locked = true;
        app.sync_building_objects();
        let before = app.contours.clone();
        app.contours[0].points[1][0] = 5000.;
        app.sync_building_objects();
        assert_eq!(app.contours, before);
        assert!(app
            .replicate_contours_to_floors(&[1], &BTreeSet::from([1]))
            .is_err());
    }
}

impl App {
    pub(super) fn split_floor_instances(&mut self, ids: &[u64]) -> Result<(), String> {
        if self.input_locked || self.analysis_job.is_some() || self.mesh_job.is_some() {
            return Err("Исходные данные заблокированы".into());
        }
        let mut groups = self
            .contours
            .iter()
            .filter(|c| ids.contains(&c.id))
            .filter_map(|c| c.placement.floor_group)
            .collect::<BTreeSet<_>>();
        loop {
            let members = self
                .contours
                .iter()
                .filter(|c| c.placement.floor_group.is_some_and(|g| groups.contains(&g)))
                .map(|c| c.id)
                .collect::<BTreeSet<_>>();
            let old = groups.len();
            for c in &self.contours {
                if c.parent.is_some_and(|p| members.contains(&p))
                    || c.placement
                        .rigid_link_targets
                        .is_some_and(|t| t.iter().any(|id| members.contains(id)))
                {
                    if let Some(group) = c.placement.floor_group {
                        groups.insert(group);
                    }
                }
            }
            if old == groups.len() {
                break;
            }
        }
        if groups.is_empty() {
            return Ok(());
        }
        self.push_contour_metadata_undo();
        for c in &mut self.contours {
            if c.placement.floor_group.is_some_and(|g| groups.contains(&g)) {
                c.placement.floor_group = None;
            }
        }
        self.building_sync.floor_instances.clear();
        self.sync_building_objects();
        self.status = "Элементы разделены. Связь между этажами удалена. Ctrl+Z — отменить".into();
        Ok(())
    }

    fn floor_instance_snapshot(&self, c: &Contour) -> Snapshot {
        Snapshot {
            contour: c.clone(),
            assignments: [
                self.stiffnesses.assignments.get(&c.id).copied(),
                self.stiffnesses.contour_materials.get(&c.id).copied(),
                self.stiffnesses.contour_designs.get(&c.id).copied(),
            ],
        }
    }

    pub(super) fn linked_instance_floors(&self, ids: &[u64]) -> BTreeSet<u64> {
        let groups = self
            .contours
            .iter()
            .filter(|c| ids.contains(&c.id))
            .filter_map(|c| c.placement.floor_group)
            .collect::<BTreeSet<_>>();
        self.contours
            .iter()
            .filter(|c| {
                ids.contains(&c.id) || c.placement.floor_group.is_some_and(|g| groups.contains(&g))
            })
            .map(|c| self.building.owner(c.id))
            .collect()
    }

    pub(super) fn has_linked_floor_copies(&self, ids: &[u64]) -> bool {
        let groups = ids
            .iter()
            .filter_map(|&id| {
                Some((
                    self.view_contour(id)?.placement.floor_group?,
                    self.building.owner(id),
                ))
            })
            .collect::<BTreeMap<_, _>>();
        !groups.is_empty()
            && self.contours.iter().any(|c| {
                c.placement
                    .floor_group
                    .and_then(|g| groups.get(&g))
                    .is_some_and(|&floor| self.building.owner(c.id) != floor)
            })
    }

    pub(super) fn replicate_contours_to_floors(
        &mut self,
        ids: &[u64],
        floors: &BTreeSet<u64>,
    ) -> Result<usize, String> {
        let mut roots = Vec::new();
        let mut groups = BTreeSet::new();
        for &id in ids {
            let c = self
                .contours
                .iter()
                .find(|c| c.id == id)
                .ok_or("Элемент удалён")?;
            let group = c.placement.floor_group.unwrap_or(c.id);
            if groups.insert(group) {
                roots.push(id);
            }
        }
        // Include dependent openings and attached rigid links in the same transaction.
        let mut source_ids = roots.iter().copied().collect::<BTreeSet<_>>();
        loop {
            let old = source_ids.len();
            for c in &self.contours {
                if c.parent.is_some_and(|p| source_ids.contains(&p))
                    || c.placement
                        .rigid_link_targets
                        .is_some_and(|t| t.iter().all(|id| source_ids.contains(id)))
                {
                    source_ids.insert(c.id);
                }
            }
            if old == source_ids.len() {
                break;
            }
        }
        groups.extend(
            self.contours
                .iter()
                .filter(|c| source_ids.contains(&c.id))
                .map(|c| c.placement.floor_group.unwrap_or(c.id)),
        );
        let removed = self
            .contours
            .iter()
            .filter(|c| {
                groups.contains(&c.placement.floor_group.unwrap_or(c.id))
                    && !floors.contains(&self.building.owner(c.id))
            })
            .collect::<Vec<_>>();
        if removed
            .iter()
            .any(|c| c.placement.movement_locked || self.is_kind_locked(c.kind))
        {
            return Err("Снятие этажа затрагивает заблокированный экземпляр".into());
        }
        let history = self.history.len();
        let count = self.create_floor_copies(&roots, floors)?;
        self.sync_floor_instances_from(&source_ids);
        let removed = self
            .contours
            .iter()
            .filter(|c| {
                c.placement.floor_group.is_some_and(|g| groups.contains(&g))
                    && !floors.contains(&self.building.owner(c.id))
            })
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        if !removed.is_empty() {
            if self.history.len() == history {
                self.push_contour_property_undo();
            }
            self.contours.retain(|c| !removed.contains(&c.id));
            self.building
                .contour_floors
                .retain(|id, _| !removed.contains(id));
            self.sync_stiffness_sources();
            self.clear_mesh();
            self.prune_selection();
        }
        self.building_sync.floor_instances.clear();
        self.sync_building_objects();
        Ok(count)
    }

    pub(super) fn sync_floor_instances(&mut self) {
        self.sync_floor_instances_from(&BTreeSet::new());
    }

    fn sync_floor_instances_from(&mut self, forced: &BTreeSet<u64>) {
        // Previews are cancelled by restoring just the directly edited objects.
        // Propagate only after a drag commits, retaining the pre-drag baseline.
        if !self.building.enabled || self.drag.is_some() {
            return;
        }
        let linked = self
            .contours
            .iter()
            .filter(|c| c.placement.floor_group.is_some());
        if forced.is_empty()
            && linked.clone().count() == self.building_sync.floor_instances.len()
            && linked.clone().all(|c| {
                self.building_sync
                    .floor_instances
                    .get(&c.id)
                    .is_some_and(|old| {
                        old.contour == *c
                            && old.assignments
                                == [
                                    self.stiffnesses.assignments.get(&c.id).copied(),
                                    self.stiffnesses.contour_materials.get(&c.id).copied(),
                                    self.stiffnesses.contour_designs.get(&c.id).copied(),
                                ]
                    })
            })
        {
            return;
        }
        let current = self
            .contours
            .iter()
            .filter(|c| c.placement.floor_group.is_some())
            .map(|c| (c.id, self.floor_instance_snapshot(c)))
            .collect::<BTreeMap<_, _>>();
        let previous = std::mem::take(&mut self.building_sync.floor_instances);
        let mut sources = BTreeMap::new();
        for (&id, snapshot) in &current {
            if forced.contains(&id) || previous.get(&id).is_some_and(|old| old != snapshot) {
                sources
                    .entry(snapshot.contour.placement.floor_group.unwrap())
                    .or_insert(snapshot.clone());
            }
        }
        if !sources.is_empty() {
            let mut candidate = self.contours.clone();
            let mut assignments = Vec::new();
            let mut changed = false;
            for c in &mut candidate {
                let Some(source) = c.placement.floor_group.and_then(|g| sources.get(&g)) else {
                    continue;
                };
                let id = c.id;
                let parent = c.parent;
                let targets = c.placement.rigid_link_targets;
                let cut_source = c.placement.cut_source;
                let mut replacement = source.contour.clone();
                replacement.id = id;
                replacement.parent = parent;
                replacement.placement.rigid_link_targets = targets;
                replacement.placement.cut_source = cut_source;
                if let Some(zs) = &mut replacement.placement.beam_z_mm {
                    let delta = self.building.floor(self.building.owner(id)).elevation_mm
                        - self
                            .building
                            .floor(self.building.owner(source.contour.id))
                            .elevation_mm;
                    for z in zs {
                        *z += delta;
                    }
                }
                changed |= *c != replacement
                    || current
                        .get(&id)
                        .is_some_and(|v| v.assignments != source.assignments);
                *c = replacement;
                assignments.push((id, source.assignments));
            }
            let validation = (|| {
                for c in candidate.iter().filter(|c| {
                    c.placement
                        .floor_group
                        .is_some_and(|g| sources.contains_key(&g))
                }) {
                    if previous.get(&c.id).is_some_and(|old| {
                        old.contour.placement.movement_locked
                            && (old.contour.points != c.points
                                || old.contour.curves != c.curves
                                || old.contour.placement.beam_z_mm != c.placement.beam_z_mm)
                    }) {
                        return Err("Связанный экземпляр на другом этаже заблокирован".to_string());
                    }
                    model::validate_candidate(&candidate, c)?;
                    if c.kind == Kind::WallOpening {
                        let parent = candidate
                            .iter()
                            .find(|p| Some(p.id) == c.parent)
                            .ok_or("Не найдена стена проёма")?;
                        crate::plan_trace::wall_openings::resolve(
                            c,
                            parent,
                            parent
                                .placement
                                .wall(self.building.extent(self.building.owner(parent.id))),
                        )?;
                    }
                }
                Ok::<_, String>(())
            })();
            if let Err(error) = validation {
                for c in &mut self.contours {
                    if let Some(old) = previous.get(&c.id) {
                        *c = old.contour.clone();
                    }
                }
                for (&id, old) in &previous {
                    self.set_instance_assignments(id, old.assignments);
                }
                self.status = error;
            } else if changed {
                let wind_metadata_only = self.contours.iter().zip(&candidate).all(|(a, b)| {
                    wind::only_receiver_changed(a, b)
                        || (!a.kind.affects_calculation() && !b.kind.affects_calculation())
                }) && assignments
                    .iter()
                    .all(|(id, values)| current.get(id).is_some_and(|s| s.assignments == *values));
                self.contours = candidate;
                for (id, values) in assignments {
                    self.set_instance_assignments(id, values);
                }
                self.spatial.cache_reset();
                self.slab_cache = None;
                if !wind_metadata_only {
                    self.clear_mesh();
                }
            }
        }
        self.building_sync.floor_instances = self
            .contours
            .iter()
            .filter(|c| c.placement.floor_group.is_some())
            .map(|c| (c.id, self.floor_instance_snapshot(c)))
            .collect();
    }

    pub(super) fn set_instance_assignments(&mut self, id: u64, values: [Option<u64>; 3]) {
        for (map, value) in [
            &mut self.stiffnesses.assignments,
            &mut self.stiffnesses.contour_materials,
            &mut self.stiffnesses.contour_designs,
        ]
        .into_iter()
        .zip(values)
        {
            if let Some(value) = value {
                map.insert(id, value);
            } else {
                map.remove(&id);
            }
        }
    }
}
