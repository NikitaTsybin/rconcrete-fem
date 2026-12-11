use super::*;
use crate::plan_trace::stiffness::DatabaseConcrete;

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Materials,
    Concrete,
    Plates,
    Bars,
}

impl Tab {
    fn label(self) -> &'static str {
        match self {
            Self::Materials => "Материалы",
            Self::Concrete => "Материалы из базы",
            Self::Plates => "Жёсткости пластин",
            Self::Bars => "Жёсткости стержней",
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    tab: Tab,
    alternative: bool,
}

fn edit_name(ui: &mut egui::Ui, id: u64, name: &mut String) {
    ui.add_sized(
        [190., 20.],
        egui::TextEdit::singleline(name).id_salt(("record_name", id)),
    );
}

fn edit_color(ui: &mut egui::Ui, colors: &mut BTreeMap<u64, [u8; 3]>, id: u64, default: [u8; 3]) {
    let mut color = colors.get(&id).copied().unwrap_or(default);
    if ui.color_edit_button_srgb(&mut color).changed() {
        colors.insert(id, color);
    }
}

fn edit_dimension(ui: &mut egui::Ui, value: &mut f64) {
    ui.add(
        egui::DragValue::new(value)
            .range(1. ..=10_000.)
            .update_while_editing(false),
    );
}

fn grid(
    ui: &mut egui::Ui,
    tab: Tab,
    editable: bool,
    headers: impl IntoIterator<Item = impl AsRef<str>>,
    rows: impl FnOnce(&mut egui::Ui),
) {
    egui::ScrollArea::both()
        .id_salt(("table_scroll", tab.label()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_enabled_ui(editable, |ui| {
                egui::Grid::new(("stiffness_edit_grid", tab.label()))
                    .striped(true)
                    .spacing([13., 5.])
                    .show(ui, |ui| {
                        for header in headers {
                            ui.strong(header.as_ref());
                        }
                        ui.end_row();
                        rows(ui);
                    });
            });
        });
}

impl App {
    pub(super) fn stiffness_table_window(&mut self, ctx: &egui::Context) {
        if !self.stiffness_table.open {
            return;
        }
        let mut open = true;
        let editable = !self.input_locked && self.mesh_job.is_none() && self.analysis_job.is_none();
        egui::Window::new("Табличное редактирование")
            .id(egui::Id::new("stiffness_table"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .collapsible(false)
            .default_size([815., 390.])
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for tab in [Tab::Materials, Tab::Concrete, Tab::Plates, Tab::Bars] {
                        ui.selectable_value(&mut self.stiffness_table.tab, tab, tab.label());
                    }
                });
                ui.separator();
                match self.stiffness_table.tab {
                    Tab::Materials | Tab::Concrete => self.material_table(ui, editable),
                    Tab::Plates | Tab::Bars => self.section_table(ui, editable),
                }
            });
        self.stiffness_table.open = open;
        self.sync_stiffness_sources();
    }

    fn material_table(&mut self, ui: &mut egui::Ui, editable: bool) {
        let tab = self.stiffness_table.tab;
        let concrete = tab == Tab::Concrete;
        ui.horizontal_wrapped(|ui| {
            let add = if concrete {
                "+ Бетон"
            } else {
                "+ Материал"
            };
            if ui.add_enabled(editable, egui::Button::new(add)).clicked() {
                self.stiffnesses
                    .add_material(concrete.then(DatabaseConcrete::default));
            }
            if self.stiffnesses.alternative_enabled {
                ui.selectable_value(&mut self.stiffness_table.alternative, false, "Основные");
                ui.selectable_value(
                    &mut self.stiffness_table.alternative,
                    true,
                    "Альтернативные",
                );
            }
        });
        let alternate = self.stiffnesses.alternative_enabled && self.stiffness_table.alternative;
        let rho = format!("ρ, {}/м³", self.load_units.label());
        let mut columns = vec!["Цвет", "Наименование"];
        if concrete {
            columns.extend(["Класс бетона", "kE"]);
        }
        columns.extend(["E, МПа", "ν", &rho, ""]);
        let used = self.used_material_ids();
        let mut remove = None;
        grid(ui, tab, editable, columns, |ui| {
            for (&id, material) in &mut self.stiffnesses.elastic {
                if concrete != material.concrete.is_some() {
                    continue;
                }
                edit_color(
                    ui,
                    &mut self.stiffnesses.material_colors,
                    id,
                    drawing_flags::material_color_default(id),
                );
                edit_name(ui, id, &mut material.name);
                if let Some(c) = &mut material.concrete {
                    let classes = &crate::plan_trace::reinforcement::CONCRETE;
                    egui::ComboBox::from_id_salt(("concrete_class", id))
                        .width(65.)
                        .selected_text(classes[c.class.min(classes.len() - 1)].0)
                        .show_ui(ui, |ui| {
                            for (i, class) in classes.iter().enumerate() {
                                ui.selectable_value(&mut c.class, i, class.0);
                            }
                        });
                    let factor = if alternate {
                        &mut c.alternative_factor
                    } else {
                        &mut c.factor
                    };
                    ui.add(
                        egui::DragValue::new(factor)
                            .range(0.001..=10.)
                            .speed(0.01)
                            .update_while_editing(false),
                    );
                    let resolved = material.resolve(alternate);
                    ui.label(format!("{:.2}", resolved.e_mpa));
                    ui.label(format!("{:.2}", resolved.nu));
                    ui.label(format!(
                        "{:.3}",
                        resolved.rho.in_units(self.load_units, self.gravity)
                    ));
                } else {
                    let elastic = if alternate {
                        &mut material.alternative
                    } else {
                        &mut material.primary
                    };
                    stiffness_ui::elastic_fields(
                        ui,
                        elastic,
                        self.load_units,
                        self.gravity,
                        ["", "", ""],
                    );
                }
                if ui
                    .add_enabled(!used.contains(&id), egui::Button::new("−"))
                    .on_hover_text("Удалить материал")
                    .on_disabled_hover_text("Материал назначен объектам или используется в истории")
                    .clicked()
                {
                    remove = Some(id);
                }
                ui.end_row();
            }
        });
        if let Some(id) = remove {
            self.stiffnesses.remove_unused_material(id);
        }
    }

    fn section_table(&mut self, ui: &mut egui::Ui, editable: bool) {
        let tab = self.stiffness_table.tab;
        let plates = tab == Tab::Plates;
        let add = if plates {
            "+ Пластина"
        } else {
            "+ Стержень"
        };
        let mut unused = self.unused_section_ids();
        unused.retain(|id| self.stiffnesses.entries[id].family.is_plate() == plates);
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(editable, egui::Button::new(add)).clicked() {
                unused.insert(self.stiffnesses.add_default_section(plates));
            }
            if ui
                .add_enabled(
                    editable && !unused.is_empty(),
                    egui::Button::new(format!("Удалить неиспользуемые ({})", unused.len())),
                )
                .clicked()
            {
                self.remove_unused_sections(&unused);
            }
        });
        let mut columns = vec!["Цвет", "Наименование", "Тип"];
        if !plates {
            columns.push("Ширина, мм");
        }
        columns.extend([
            if plates {
                "Толщина, мм"
            } else {
                "Высота, мм"
            },
            "",
        ]);
        let mut remove = None;
        grid(ui, tab, editable, columns, |ui| {
            for (&id, entry) in self
                .stiffnesses
                .entries
                .iter_mut()
                .filter(|(_, e)| e.family.is_plate() == plates)
            {
                edit_color(
                    ui,
                    &mut self.stiffnesses.colors,
                    id,
                    entry.family.default_color(),
                );
                edit_name(ui, id, &mut entry.name);
                ui.label(entry.family.label());
                if !plates {
                    edit_dimension(ui, &mut entry.width_mm);
                }
                edit_dimension(ui, &mut entry.material.thickness_mm);
                if ui
                    .add_enabled(unused.contains(&id), egui::Button::new("−"))
                    .on_hover_text("Удалить жёсткость")
                    .on_disabled_hover_text("Жёсткость назначена объекту")
                    .clicked()
                {
                    remove = Some(id);
                }
                ui.end_row();
            }
        });
        if let Some(id) = remove {
            self.remove_unused_sections(&[id].into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unused_sections_include_defaults_and_deleted_object_history() {
        let mut app = App::new_project();
        app.begin(Kind::Column);
        app.sketch_click([100., 200.], false);
        let column = app.contours[0].id;
        let section = app.stiffnesses.assignments[&column];
        let physical = app.support_height.columns[&column].clone();
        app.stiffnesses.assignments.insert(999, 3);
        app.stiffnesses.colors.insert(3, [40, 50, 60]);
        let before = app.stiffnesses.clone();
        assert_eq!(app.unused_section_ids(), [1, 2, 3].into());
        assert_eq!(app.remove_unused_sections(&[1, 2, 3, section].into()), 3);
        assert_eq!(
            app.stiffnesses.entries.keys().copied().collect::<Vec<_>>(),
            [section]
        );
        assert_eq!(app.stiffnesses.assignments, [(column, section)].into());
        assert_eq!(app.support_height.columns[&column], physical);
        let mut reopened = App::new_project();
        reopened
            .apply_project(app.project_snapshot(), "sections-cleaned.slab.zip".into())
            .unwrap();
        assert_eq!(reopened.stiffnesses.entries.len(), 1);
        reopened.begin(Kind::Slab);
        for p in [[0., 0.], [3000., 0.], [3000., 3000.], [0., 3000.]] {
            reopened.sketch_click(p, false);
        }
        reopened.finish();
        let slab = reopened.contours.last().unwrap();
        assert_eq!(slab.kind, Kind::Slab);
        let recreated = reopened.stiffnesses.assignments[&slab.id];
        assert!(recreated >= before.next_id);
        assert!(reopened.stiffnesses.entries[&recreated].family.is_plate());
        app.undo();
        assert_eq!(app.stiffnesses, before);
    }

    #[test]
    fn tabs_edit_only_their_records_and_keep_names_in_one_column() {
        let mut app = App::default();
        app.stiffnesses.add_material(None);
        app.stiffnesses.add_material(None);
        app.stiffnesses
            .add_material(Some(DatabaseConcrete::default()));
        let ctx = egui::Context::default();
        let mut render = |tab| {
            app.stiffness_table.tab = tab;
            let mut cells = BTreeMap::new();
            for _ in 0..2 {
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900., 600.))),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| match tab {
                            Tab::Materials | Tab::Concrete => app.material_table(ui, true),
                            Tab::Plates | Tab::Bars => app.section_table(ui, true),
                        });
                    },
                );
                cells.extend(output.shapes.into_iter().filter_map(|clipped| {
                    if let egui::Shape::Text(text) = clipped.shape {
                        Some((text.galley.text().to_owned(), text.pos))
                    } else {
                        None
                    }
                }));
            }
            cells
        };
        let materials = render(Tab::Materials);
        assert!((materials["Материал 1"].x - materials["Материал 2"].x).abs() < 1.);
        assert!(materials["E, МПа"].x > materials["Наименование"].x);
        assert!(!materials.contains_key("Бетон 3"));
        let concrete = render(Tab::Concrete);
        assert!(concrete.contains_key("Бетон 3") && concrete.contains_key("Класс бетона"));
        assert!(!concrete.contains_key("Материал 1"));
        let plates = render(Tab::Plates);
        assert!(plates.contains_key("Плита 1") && plates.contains_key("Толщина, мм"));
        assert!(!plates.contains_key("Балка 1"));
        let bars = render(Tab::Bars);
        assert!(bars.contains_key("Балка 1") && bars.contains_key("Ширина, мм"));
        assert!(bars.contains_key("Колонна 1") && bars.contains_key("Высота, мм"));
        assert!(!bars.contains_key("Плита 1"));
    }
}
