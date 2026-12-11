//! Reassign ownership while keeping world geometry, independently of the property editor.
use super::*;
use crate::plan_trace::model::{LevelAnchor, LevelRef};
use std::collections::BTreeSet;

#[cfg(test)]
#[path = "floor_transfer_tests.rs"]
mod tests;

fn nearest_level(z: f64, extent: [f64; 2]) -> LevelRef {
    let top = (z - extent[1]).abs() < (z - extent[0]).abs();
    LevelRef {
        anchor: if top {
            LevelAnchor::Top
        } else {
            LevelAnchor::Bottom
        },
        offset_mm: z - extent[usize::from(top)],
    }
}

impl App {
    fn floor_transfer_ready(&self) -> bool {
        self.building.enabled
            && !self.input_locked
            && self.analysis_job.is_none()
            && self.mesh_job.is_none()
            && self.alternative_job.is_none()
            && self.drag.is_none()
            && self.underlay_drag.is_none()
            && self.mode.is_none()
            && self.arc_placement.is_none()
            && self.scaling_op.is_none()
            && self.clipboard_op.is_none()
            && self.cad_edit.operation.is_none()
            && !self.measurements.active
    }

    pub(super) fn floor_transfer_menu(&mut self, ui: &mut egui::Ui) {
        if !self.building.enabled {
            return;
        }
        let ids: Vec<_> = self
            .contours
            .iter()
            .filter(|c| self.is_selected(c.id) && self.selectable(c) && c.kind != Kind::Axis)
            .map(|c| c.id)
            .collect();
        let underlays: Vec<_> = self
            .underlays
            .iter()
            .filter(|u| {
                (self.selected_underlay == Some(u.id) || self.underlay_selection.contains(&u.id))
                    && self.underlay_selectable(u)
            })
            .map(|u| u.id)
            .collect();
        let mut target = None;
        ui.add_enabled_ui(self.floor_transfer_ready() && (!ids.is_empty() || !underlays.is_empty()), |ui| {
            ui.menu_button("Перенести в этаж", |ui| {
                ui.label("Сохранить положение в пространстве");
                ui.separator();
                let mut floors: Vec<_> = self.building.floors.iter().collect();
                floors.sort_by(|a,b| a.elevation_mm.total_cmp(&b.elevation_mm));
                egui::ScrollArea::vertical().max_height(360.).show(ui,|ui| {
                    for f in floors {
                        if ui.button(format!("{} · {} мм", f.name, self.display_text.number(f.elevation_mm))).clicked() {
                            target = Some(f.id);
                            ui.close_menu();
                        }
                    }
                });
            }).response.on_hover_text("Принадлежность этажу меняется без перемещения. Привязки — к ближайшему низу или верху нового этажа. Отверстия переносятся вместе с родителем. Переносимые экземпляры отделяются от группы этажей; остальные копии сохраняются. Оси общие для проекта.");
        }).response.on_disabled_hover_text("Выделите исходные объекты и завершите текущую операцию");
        if let Some(target) = target {
            if let Err(e) = self.transfer_to_floor(&ids, &underlays, target) {
                self.status = e;
            }
        }
    }

    pub(super) fn transfer_to_floor(
        &mut self,
        ids: &[u64],
        underlays: &[u64],
        floor: u64,
    ) -> Result<(), String> {
        if !self.floor_transfer_ready() {
            return Err("Завершите текущую операцию и снимите блокировку исходных данных".into());
        }
        if !self.building.floors.iter().any(|f| f.id == floor) {
            return Err("Целевой этаж не найден".into());
        }
        let mut scope: BTreeSet<_> = ids.iter().copied().collect();
        for id in &scope {
            let c = self
                .contours
                .iter()
                .find(|c| c.id == *id)
                .ok_or("Выбранный объект удалён")?;
            if c.kind == Kind::Axis {
                return Err("Оси общие для проекта и не относятся к этажам".into());
            }
            if !self.selectable(c) {
                return Err("Скрытый или отфильтрованный объект нельзя перенести".into());
            }
        }
        loop {
            let count = scope.len();
            for c in &self.contours {
                if c.parent.is_some_and(|p| scope.contains(&p))
                    || c.placement
                        .rigid_link_targets
                        .is_some_and(|t| scope.contains(&t[0]))
                {
                    scope.insert(c.id);
                }
            }
            if scope.len() == count {
                break;
            }
        }
        for c in self.contours.iter().filter(|c| scope.contains(&c.id)) {
            if c.parent.is_some_and(|p| !scope.contains(&p)) {
                return Err(format!(
                    "{}: перенесите вложенный объект вместе с его родителем",
                    c.display_name()
                ));
            }
            if c.placement
                .rigid_link_targets
                .is_some_and(|t| !scope.contains(&t[0]))
            {
                return Err("Связанная АЖТ переносится вместе с её колонной".into());
            }
        }
        let moving: BTreeSet<_> = scope
            .into_iter()
            .filter(|id| self.building.owner(*id) != floor)
            .collect();
        let mut overlay_offsets = Vec::new();
        for id in underlays.iter().copied().collect::<BTreeSet<_>>() {
            if self.building.underlay_views.contains_key(&id) {
                return Err("Подложка размещена на виде. Выберите «На этаже» в её свойствах перед переносом в этаж".into());
            }
            let u = self
                .underlays
                .iter()
                .find(|u| u.id == id)
                .ok_or("Подложка удалена")?;
            if self.underlays_locked || !self.underlay_selectable(u) {
                return Err("Подложка скрыта, отфильтрована или заблокирована".into());
            }
            if self
                .building
                .underlay_floors
                .get(&id)
                .copied()
                .unwrap_or(self.building.floors[0].id)
                != floor
            {
                overlay_offsets.push((
                    id,
                    self.underlay_z(id) - self.building.floor(floor).elevation_mm,
                ));
            }
        }
        if moving.is_empty() && overlay_offsets.is_empty() {
            self.status = "Выбранные объекты уже относятся к этому этажу".into();
            return Ok(());
        }
        let groups: BTreeSet<_> = self
            .contours
            .iter()
            .filter(|c| moving.contains(&c.id))
            .filter_map(|c| c.placement.floor_group)
            .collect();
        let mut remaining = BTreeMap::<u64, Vec<u64>>::new();
        for c in &self.contours {
            if let Some(g) = c.placement.floor_group.filter(|g| groups.contains(g)) {
                if !moving.contains(&c.id) {
                    remaining.entry(g).or_default().push(c.id);
                }
            }
        }
        let mut candidate = self.contours.clone();
        let mut building = self.building.clone();
        let extent = building.extent(floor);
        for (old, c) in self.contours.iter().zip(&mut candidate) {
            if moving.contains(&c.id) {
                let previous = self.building.extent(self.building.owner(c.id));
                c.placement.slab = nearest_level(old.placement.slab.z(previous), extent);
                c.placement.bottom = nearest_level(old.placement.bottom.z(previous), extent);
                c.placement.top = nearest_level(old.placement.top.z(previous), extent);
                c.placement.space_top = old
                    .placement
                    .space_top
                    .map(|level| nearest_level(level.z(previous), extent));
                if matches!(
                    c.kind,
                    Kind::Hole | Kind::LoadHole | Kind::MeshRegion | Kind::Punching
                ) {
                    c.placement.slab = nearest_level(self.source_heights(old)[0], extent);
                }
                // Free-beam vertex heights and wall-opening offsets are already world-/parent-based.
                c.placement.floor_group = None;
                building.contour_floors.insert(c.id, floor);
            } else if let Some(members) = old.placement.floor_group.and_then(|g| remaining.get(&g))
            {
                // A moved former group leader may later be replicated independently.
                // Re-key remaining groups to a remaining ID to avoid joining it accidentally.
                c.placement.floor_group = if members.len() > 1 {
                    Some(members[0])
                } else {
                    None
                };
            }
            if old != c || self.building.owner(c.id) != building.owner(c.id) {
                if self.generator_readonly(c.id) || self.is_kind_locked(c.kind) {
                    return Err(
                        "Перенос затрагивает заблокированный тип или элементы генератора".into(),
                    );
                }
                c.placement.validate()?;
            }
        }
        for c in candidate.iter().filter(|c| moving.contains(&c.id)) {
            model::validate_candidate(&candidate, c)?;
        }
        for &(id, offset) in &overlay_offsets {
            building.underlay_floors.insert(id, floor);
            building.underlay_offsets.insert(id, offset);
        }
        building.validate()?;
        if moving.is_empty() {
            self.push_contour_metadata_undo();
        } else {
            self.push_contour_property_undo();
        }
        self.contours = candidate;
        self.building = building;
        self.building_sync.floor_instances.clear();
        self.sync_building_objects();
        if !moving.is_empty() {
            self.clear_mesh();
        }
        self.slab_cache = None;
        self.invalidate_scene_buffers();
        self.spatial.cache_reset();
        self.rebuild_index();
        self.prune_selection();
        self.status = format!(
            "Перенесено в «{}»: {}. Положение сохранено.{} Ctrl+Z — отменить",
            self.building.floor(floor).name,
            moving.len() + overlay_offsets.len(),
            if groups.is_empty() {
                ""
            } else {
                " Переносимые экземпляры отделены от группы этажей."
            }
        );
        Ok(())
    }
}
