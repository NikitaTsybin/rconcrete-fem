use super::*;
use crate::plan_trace::stiffness::{Family, Library};

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
struct Choice {
    section: Option<u64>,
    material: Option<u64>,
}

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Choices([Choice; 4]);

impl Choices {
    fn resolve(&mut self, family: Family, library: &Library) -> &mut Choice {
        let saved = &mut self.0[family as usize];
        let sections = || {
            library
                .entries
                .iter()
                .filter(|(_, e)| e.family.section_family() == family.section_family())
        };
        if saved.section.is_none() {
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
                ui.weak("По сечению");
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
        if let Some(section) = choice.section {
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
        let chosen_section = app.stiffnesses.add_default_section(false);
        let temporary_section = app.stiffnesses.add_default_section(true);
        let temporary_material = app.stiffnesses.add_material(None);
        app.sketch_sections.0[Family::Column as usize] = Choice {
            section: Some(chosen_section),
            material: Some(alternate),
        };
        app.sketch_sections.0[Family::Wall as usize] = Choice {
            section: Some(temporary_section),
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
        assert_eq!(app.stiffnesses.assignments[&wall], 1);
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
