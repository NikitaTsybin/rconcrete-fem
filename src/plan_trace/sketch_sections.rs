use super::*;
use crate::plan_trace::stiffness::{Family, Library};

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct Choice {
    #[serde(default)]
    thickness_mm: Option<f64>,
    section: Option<u64>,
    material: Option<u64>,
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Choices([Choice; 4]);

impl Choices {
    pub(super) fn migrate_plates(&mut self, library: &Library) {
        for family in [Family::Slab, Family::Wall] {
            let c = &mut self.0[family as usize];
            if let Some(entry) = c.section.take().and_then(|id| library.entries.get(&id)) {
                c.thickness_mm = Some(entry.material.thickness_mm);
            }
        }
    }
    fn resolve(&mut self, family: Family, library: &Library) -> &mut Choice {
        let saved = &mut self.0[family as usize];
        let sections = || {
            library
                .entries
                .iter()
                .filter(|(_, e)| e.family.section_family() == family.section_family())
        };
        if family.is_plate() {
            saved.section = None;
            saved.thickness_mm = Some(
                saved
                    .thickness_mm
                    .filter(|x| x.is_finite() && *x > 0.)
                    .unwrap_or(200.),
            );
        } else if saved.section.is_none() {
            saved.section = sections()
                .find(|(_, e)| e.family == family)
                .or_else(|| sections().next())
                .map(|(&id, _)| id);
        } else if !sections().any(|(&id, _)| Some(id) == saved.section) {
            saved.section = sections().next().map(|(&id, _)| id);
        }
        if saved.material.is_none() {
            saved.material = saved
                .section
                .and_then(|id| library.elastic_assignments.get(&id).copied())
                .filter(|id| library.elastic.contains_key(id))
                .or_else(|| library.elastic.keys().next().copied());
        } else if saved
            .material
            .is_some_and(|id| !library.elastic.contains_key(&id))
        {
            saved.material = library.elastic.keys().next().copied();
        }
        saved
    }
}

impl App {
    pub(super) fn sketch_section_controls(&mut self, ui: &mut egui::Ui) {
        let Some(family) = self.mode.and_then(object_properties::family) else {
            return;
        };
        let mut choice = *self.sketch_sections.resolve(family, &self.stiffnesses);
        ui.horizontal_wrapped(|ui| {
            ui.label("Материал");
            if let Some(mut material) = choice.material {
                self.material_combo(ui, ("sketch_material", family as usize), &mut material);
                choice.material = Some(material);
            } else {
                ui.weak("По умолчанию");
            }
            if let Some(h) = &mut choice.thickness_mm {
                ui.label("Толщина, мм");
                ui.add(mini_fem::numeric::drag(h).range(0.001..=f64::MAX).speed(1.));
                return;
            }
            ui.label("Сечение");
            egui::ComboBox::from_id_salt(("sketch_section", family as usize))
                .selected_text(
                    choice
                        .section
                        .and_then(|id| self.stiffnesses.entries.get(&id))
                        .map_or("Нет сечений", |e| &e.name),
                )
                .show_ui(ui, |ui| {
                    for (&id, e) in &self.stiffnesses.entries {
                        if e.family.section_family() == family.section_family() {
                            ui.selectable_value(&mut choice.section, Some(id), &e.name);
                        }
                    }
                });
        });
        self.sketch_sections.0[family as usize] = choice;
    }

    pub(super) fn assign_sketch_section(&mut self, kind: Kind, id: u64) {
        let Some(family) = object_properties::family(kind) else {
            return;
        };
        let choice = *self.sketch_sections.resolve(family, &self.stiffnesses);
        if let Some(h) = choice.thickness_mm {
            self.stiffnesses.plate_thickness_mm.insert(id, h);
        } else if let Some(section) = choice.section {
            self.stiffnesses.assignments.insert(id, section);
        }
        if let Some(material) = choice.material {
            self.stiffnesses.contour_materials.insert(id, material);
        }
        self.sync_stiffness_sources();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sketch_sections_assign_independent_saved_presets_and_handle_deleted_entries() {
        let mut app = App::new_project();
        let first_material = app.stiffnesses.add_material(None);
        let alternate = app.stiffnesses.add_material(None);
        app.stiffnesses
            .elastic
            .get_mut(&alternate)
            .unwrap()
            .primary
            .e_mpa = 17_000.;
        let chosen_section = app.stiffnesses.add_bar_section();
        let temporary_section = app.stiffnesses.add_bar_section();
        let temporary_material = app.stiffnesses.add_material(None);
        app.sketch_sections.0[Family::Column as usize] = Choice {
            thickness_mm: None,
            section: Some(chosen_section),
            material: Some(alternate),
        };
        app.sketch_sections.0[Family::Wall as usize] = Choice {
            thickness_mm: Some(270.),
            section: None,
            material: Some(temporary_material),
        };
        app.stiffnesses.entries.remove(&temporary_section);
        app.stiffnesses.elastic.remove(&temporary_material);
        app.begin(Kind::Column);
        app.sketch_click([0., 0.], false);
        let column = app.contours[0].id;
        assert_eq!(app.stiffnesses.assignments[&column], chosen_section);
        assert_eq!(
            app.stiffnesses
                .resolved_entry(column)
                .unwrap()
                .material
                .e_mpa,
            17_000.
        );
        app.begin(Kind::Support);
        app.sketch_click([500., 1000.], false);
        app.sketch_click([3000., 1000.], false);
        app.finish();
        let wall = app.contours[1].id;
        assert_eq!(app.stiffnesses.plate_thickness_mm[&wall], 270.);
        assert_eq!(app.stiffnesses.material_id(wall), Some(first_material));
        let project = app.project_snapshot();
        let mut restored = App::new_project();
        restored
            .apply_project(project, "presets.slab.zip".into())
            .unwrap();
        restored.begin(Kind::Column);
        restored.sketch_click([2000., 2000.], false);
        let column = restored.contours.last().unwrap().id;
        assert_eq!(restored.stiffnesses.assignments[&column], chosen_section);
        assert_eq!(restored.stiffnesses.material_id(column), Some(alternate));
    }
}
