use super::*;

#[derive(Clone, Copy)]
pub(super) enum Pick {
    Source,
    Target(u64),
}

fn transferable(c: &Contour) -> bool {
    c.placement.cut_source.is_none()
        && c.placement.rigid_link_targets.is_none()
        && c.placement.space_load.is_none()
        && c.kind != Kind::LoadHole
}

fn takes_same_properties(source: &Contour, target: &Contour) -> bool {
    source.kind == target.kind
        && source.load.as_ref().map(|load| load.moment)
            == target.load.as_ref().map(|load| load.moment)
}

fn copy_values(source: &Contour, target: &mut Contour) {
    target.auxiliary_style = source.auxiliary_style.clone();
    target.mesh_size_mm = source.mesh_size_mm;
    target.calculate_effective_length = source.calculate_effective_length;
    target.restraint_mask = source.restraint_mask;
    target.use_foundation = source.use_foundation;
    target.placement.axis_extension_mm = source.placement.axis_extension_mm;
    target.placement.receives_wind = source.placement.receives_wind;
    target
        .placement
        .space_type
        .clone_from(&source.placement.space_type);
    target.placement.space_type_id = source.placement.space_type_id;
    target.placement.wall_rigid_zones = source.placement.wall_rigid_zones;
    target.placement.column_subdivide = source.placement.column_subdivide;
    target.placement.rigid_yz_mm = source.placement.rigid_yz_mm;
    target.placement.slab_rigid_z_mm = source.placement.slab_rigid_z_mm;
    target.placement.ignore_opening = source.placement.ignore_opening;
    if let (Some(source), Some(target)) = (&source.load, &mut target.load) {
        target.direction = source.direction;
        target.magnitude = source.magnitude;
        target.additive = source.additive;
        target.case_id = source.case_id;
        target.mesh_constraint = source.mesh_constraint;
    }
    if let (Some(source), Some(target)) = (&source.refinement, &mut target.refinement) {
        target.size = source.size;
    }
    if let (Some(source), Some(target)) = (&source.foundation, &mut target.foundation) {
        target.horizontal_enabled = source.horizontal_enabled;
        target.horizontal = source.horizontal;
    }
}

impl App {
    pub(super) fn begin_copy_properties(&mut self) {
        if !self.command_ready() {
            return;
        }
        self.cancel_command();
        self.select_only(None);
        self.selection_start = None;
        self.spatial.frame_start = None;
        self.property_copy = Some(Pick::Source);
        self.note_command(command_line::Command::CopyProperties);
    }

    pub(super) fn property_copy_prompt(&self) -> Option<&'static str> {
        self.property_copy.map(|pick| match pick {
            Pick::Source => "Выберите объект, с которого копируются свойства",
            Pick::Target(_) => "Выберите объект, на который переносятся свойства",
        })
    }

    pub(super) fn property_pick_canvas(&mut self, response: &egui::Response, hit: Option<u64>) {
        if response.hovered() {
            response.ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if !response.clicked_by(egui::PointerButton::Primary) {
            return;
        }
        if let Some(id) = hit {
            response.request_focus();
            self.pick_property_object(id);
        }
    }

    fn pick_property_object(&mut self, id: u64) {
        let Some(c) = self
            .view_contour(id)
            .filter(|c| self.selectable(c) && transferable(c))
        else {
            self.command_log("Выберите исходный объект модели, поддерживающий перенос свойств.");
            return;
        };
        let label = format!("{} №{}", c.kind.label(), c.id);
        match self.property_copy {
            Some(Pick::Source) => {
                self.property_copy = Some(Pick::Target(id));
                self.select_only(Some(id));
                self.command_log(format!("Источник · {label}"));
            }
            Some(Pick::Target(source)) => match self.transfer_properties(source, id) {
                Ok(changed) => {
                    self.property_copy = None;
                    self.select_only(Some(id));
                    self.command_log(if changed {
                        format!("Свойства перенесены · {label}")
                    } else {
                        format!("Свойства совпадают · {label}")
                    });
                }
                Err(error) => {
                    if self.view_contour(source).is_none() {
                        self.property_copy = Some(Pick::Source);
                    }
                    self.command_log(error);
                }
            },
            None => {}
        }
    }

    fn transfer_properties(&mut self, source: u64, target: u64) -> Result<bool, String> {
        if self.input_locked || self.mesh_job.is_some() || self.analysis_job.is_some() {
            return Err("Исходная модель заблокирована".into());
        }
        if source == target {
            return Err("Выберите другой объект назначения".into());
        }
        let source = self
            .view_contour(source)
            .filter(|c| transferable(c))
            .ok_or("Исходный объект недоступен")?;
        let target = self
            .view_contour(target)
            .filter(|c| transferable(c))
            .ok_or("Объект назначения недоступен")?;
        if !takes_same_properties(source, target) {
            return Err("Выберите объект того же типа".into());
        }
        let assignments = |id| {
            [
                self.stiffnesses.assignments.get(&id).copied(),
                self.stiffnesses.contour_materials.get(&id).copied(),
                self.stiffnesses.contour_designs.get(&id).copied(),
            ]
        };
        let values = assignments(source.id);
        let group = target.placement.floor_group;
        let keep_mesh = matches!(target.kind, Kind::Auxiliary | Kind::Axis);
        let locked = |c: &Contour| self.is_kind_locked(c.kind) || self.generator_readonly(c.id);
        let mut next = self.contours.clone();
        let mut affected = std::collections::BTreeSet::new();
        let mut assigned = Vec::new();
        let mut cases = BTreeMap::new();
        for c in next
            .iter_mut()
            .filter(|c| c.id == target.id || group.is_some() && c.placement.floor_group == group)
        {
            if locked(c) {
                return Err("Объект назначения или его связанный экземпляр заблокирован".into());
            }
            if !takes_same_properties(source, c) || !transferable(c) {
                return Err("Невозможно перенести свойства в связанный экземпляр".into());
            }
            let original_case = c.load.as_ref().map(|load| load.case_id);
            copy_values(source, c);
            let new_case = c.load.as_ref().map(|load| load.case_id);
            if let Some(case) =
                new_case.filter(|_| c.kind == Kind::LoadArea && original_case != new_case)
            {
                cases.insert(c.id, case);
            }
            assigned.push(c.id);
            affected.insert(c.id);
        }
        for c in &mut next {
            if c.kind != Kind::LoadHole {
                continue;
            }
            if let Some(&case) = c.parent.and_then(|id| cases.get(&id)) {
                if locked(c) {
                    return Err("Отверстие площадной нагрузки заблокировано".into());
                }
                if let Some(load) = &mut c.load {
                    load.case_id = case;
                }
                affected.insert(c.id);
            }
        }
        for c in next.iter().filter(|c| affected.contains(&c.id)) {
            model::validate_candidate(&next, c)?;
        }
        if next == self.contours && assigned.iter().all(|&id| assignments(id) == values) {
            return Ok(false);
        }
        if keep_mesh {
            self.push_contour_metadata_undo();
        } else {
            self.push_contour_property_undo();
        }
        self.contours = next;
        for id in assigned {
            self.set_instance_assignments(id, values);
        }
        self.sync_building_objects();
        self.sync_stiffness_sources();
        if !keep_mesh {
            self.clear_mesh();
        }
        self.slab_cache = None;
        self.load_scale_key = None;
        self.invalidate_scene_buffers();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate(id: u64, x: f64) -> Contour {
        serde_json::from_value(serde_json::json!({
            "id": id, "kind": "Slab", "support_open": false,
            "points": [[x, 0.], [x + 1000., 0.], [x + 1000., 1000.], [x, 1000.]],
            "curves": []
        }))
        .unwrap()
    }

    #[test]
    fn copying_properties_across_floors_preserves_placements_and_is_undoable() {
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
        let mut source = plate(1, 0.);
        source.mesh_size_mm = 200.;
        source.placement.receives_wind = true;
        let mut target = plate(2, 2000.);
        target.name = "Назначение".into();
        target.placement.slab.offset_mm = -300.;
        target.placement.floor_group = Some(2);
        let mut linked = target.clone();
        linked.id = 3;
        app.contours = vec![source, target, linked];
        app.building.contour_floors = BTreeMap::from([(1, 1), (2, 2), (3, 3)]);
        app.sync_building_objects();
        app.sync_stiffness_sources();
        let section = app.stiffnesses.add(
            crate::plan_trace::stiffness::Family::Slab,
            crate::plan_trace::fem::element::Material {
                thickness_mm: 375.,
                ..Default::default()
            },
        );
        app.stiffnesses.assignments.insert(1, section);
        app.sync_stiffness_sources();
        let before = app.contours.clone();
        let saved_owners = app.building.contour_floors.clone();
        app.begin_copy_properties();
        app.pick_property_object(1);
        app.change_floor(2);
        assert!(matches!(app.property_copy, Some(Pick::Target(1))));
        app.pick_property_object(2);
        assert!(app.property_copy.is_none());
        assert_eq!(app.building.contour_floors, saved_owners);
        for (c, old) in app.contours[1..].iter().zip(&before[1..]) {
            assert_eq!(c.points, old.points);
            assert_eq!(c.name, old.name);
            assert_eq!(c.placement.floor_group, old.placement.floor_group);
            assert_eq!(c.placement.slab, old.placement.slab);
            assert_eq!(c.mesh_size_mm, 200.);
            assert!(c.placement.receives_wind);
            assert_eq!(app.materials[&c.id].thickness_mm, 375.);
        }
        app.undo();
        assert_eq!(app.contours, before);
        assert_eq!(app.building.contour_floors, saved_owners);
        assert_eq!(app.materials[&2].thickness_mm, 200.);
    }
}
