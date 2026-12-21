use super::*;
use crate::plan_trace::{
    load_combinations::{self, Variant},
    reinforcement::{self, column},
};
use std::collections::VecDeque;

struct Input {
    id: u64,
    name: String,
    width: f64,
    height: f64,
    layout: column::Layout,
    material: column::Materials,
    demands: Vec<column::Demand>,
    stations: Vec<(usize, f64)>,
}

struct Output {
    input: Input,
    time_ms: f64,
    result: Result<column::Outcome, String>,
}

#[derive(Default)]
pub(super) struct State {
    open: bool,
    queue: VecDeque<Input>,
    results: Vec<Output>,
    errors: Vec<String>,
    selected: usize,
    source: Option<(usize, u64)>,
}

pub(super) fn property_controls(ui: &mut egui::Ui, settings: &mut reinforcement::Settings) {
    ui.checkbox(
        &mut settings.column.symmetric,
        "Симметрия противоположных граней",
    );
    egui::Grid::new("column_layout")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            ui.label("Бетон");
            egui::ComboBox::from_id_salt("column_concrete")
                .selected_text(
                    reinforcement::CONCRETE
                        .get(settings.concrete)
                        .map_or("—", |v| v.0),
                )
                .show_ui(ui, |ui| {
                    for (i, class) in reinforcement::CONCRETE.iter().enumerate() {
                        ui.selectable_value(&mut settings.concrete, i, class.0);
                    }
                });
            ui.end_row();
            ui.label("Арматура");
            egui::ComboBox::from_id_salt("column_steel")
                .selected_text(
                    reinforcement::STEEL
                        .get(settings.steel)
                        .map_or("—", |v| v.0),
                )
                .show_ui(ui, |ui| {
                    for (i, class) in reinforcement::STEEL.iter().enumerate() {
                        ui.selectable_value(&mut settings.steel, i, class.0);
                    }
                });
            ui.end_row();
            for (label, value, range, speed) in [
                (
                    "Привязка угловых, мм",
                    &mut settings.column.axis_cover_mm,
                    1. ..=1000.,
                    1.,
                ),
                (
                    "Мин. шаг по осям, мм",
                    &mut settings.column.minimum_pitch_mm,
                    1. ..=1000.,
                    1.,
                ),
                (
                    "Мин. площадь стержня, мм²",
                    &mut settings.column.minimum_bar_mm2,
                    1. ..=5000.,
                    1.,
                ),
                (
                    "Мин. армирование, %",
                    &mut settings.shell.minimum_percent,
                    0.01..=10.,
                    0.01,
                ),
                (
                    "Макс. армирование, %",
                    &mut settings.column.maximum_percent,
                    0.1..=20.,
                    0.01,
                ),
                (
                    "Трещины кратковр., мм",
                    &mut settings.shell.acrcsh,
                    0.01..=1.,
                    0.01,
                ),
                ("Трещины длит., мм", &mut settings.shell.acrcl, 0.01..=1., 0.01),
            ] {
                ui.label(label);
                ui.add(
                    mini_fem::numeric::drag(value)
                        .range(range)
                        .speed(speed)
                        .update_while_editing(false),
                );
                ui.end_row();
            }
        });
}

impl App {
    fn column_force_source(&self) -> Option<(usize, u64)> {
        Some((
            self.analysis.as_ref()?.cases.as_ptr() as usize,
            self.mesh_generation,
        ))
    }

    fn column_design_inputs(&self, ids: &[u64]) -> Result<(VecDeque<Input>, Vec<String>), String> {
        if ids.is_empty() {
            return Err("Выделите одну или несколько колонн схемы".into());
        }
        if self
            .analysis_input
            .as_ref()
            .is_none_or(|key| *key != self.analysis_key())
        {
            return Err("Сначала выполните актуальный расчёт всех загружений".into());
        }
        let analysis = self.analysis.as_ref().ok_or("Нет результатов МКЭ")?;
        let first = analysis
            .cases
            .first()
            .and_then(|c| c.shell.as_ref())
            .ok_or("Нет пространственных стержневых результатов")?;
        let mut combinations = Vec::new();
        for combo in &self.combinations {
            let mut variants = Vec::new();
            for variant in Variant::ALL {
                let weights = combo.weights(&self.load_cases, variant)?;
                variants.push(load_combinations::components(analysis, &weights)?);
            }
            combinations.push((combo.id, variants));
        }
        if combinations.is_empty() {
            return Err("Добавьте сочетания загружений для подбора".into());
        }
        let mut queue = VecDeque::new();
        let mut errors = Vec::new();
        for &id in ids {
            let Some(source) = self.view_contour(id).filter(|c| c.kind == Kind::Column) else {
                continue;
            };
            let Some(property) = self
                .stiffnesses
                .resolved_entry_for(id, self.stiffness_variant)
                .filter(|e| !e.family.is_plate())
            else {
                errors.push(format!("Колонна №{id} · отсутствует сечение"));
                continue;
            };
            let settings = property.reinforcement;
            let mut input = Input {
                id,
                name: source.display_name(),
                width: property.width_mm,
                height: property.material.thickness_mm,
                layout: settings.column,
                material: column::Materials {
                    concrete: settings.concrete,
                    steel: settings.steel,
                    min_percent: settings.minimum_percent,
                    crack_short_mm: settings.acrcsh,
                    crack_long_mm: settings.acrcl,
                },
                demands: Vec::new(),
                stations: Vec::new(),
            };
            for (index, geometry) in first
                .beam_forces
                .iter()
                .enumerate()
                .filter(|(_, f)| f.id == id)
            {
                for step in 0..=8 {
                    let t = step as f64 / 8.;
                    let section = input.stations.len();
                    input.stations.push((index + 1, t));
                    for (id, variants) in &combinations {
                        let mut forces = [[0.; 3]; 4];
                        for (axis, cases) in variants.iter().enumerate() {
                            for (case, factor) in cases {
                                let source = case
                                    .shell
                                    .as_ref()
                                    .and_then(|s| s.beam_forces.get(index))
                                    .filter(|f| {
                                        f.id == geometry.id
                                            && f.points == geometry.points
                                            && f.length_m == geometry.length_m
                                    })
                                    .ok_or("Стержневые результаты относятся к разным сеткам")?;
                                let f = source.at(t);
                                for (target, force) in
                                    forces[axis].iter_mut().zip([f[0], f[2], f[3]])
                                {
                                    *target += factor * force;
                                }
                            }
                        }
                        if !input
                            .demands
                            .iter()
                            .rev()
                            .take(32)
                            .any(|d| d.combination == *id && d.forces == forces)
                        {
                            input.demands.push(column::Demand {
                                combination: *id,
                                section,
                                forces,
                            });
                        }
                    }
                }
            }
            if input.demands.is_empty() {
                errors.push(format!("Колонна №{id} · отсутствуют стержневые усилия"));
            } else {
                queue.push_back(input);
            }
        }
        Ok((queue, errors))
    }

    pub(super) fn column_reinforcement_button(&mut self, ui: &mut egui::Ui) {
        if ui.button("Армирование колонн · тест").clicked() {
            self.column_reinforcement.open = true;
        }
    }

    pub(super) fn column_reinforcement_window(&mut self, ctx: &egui::Context) {
        if !self.column_reinforcement.open && self.column_reinforcement.queue.is_empty() {
            return;
        }
        let mut state = std::mem::take(&mut self.column_reinforcement);
        if !state.queue.is_empty() && state.source != self.column_force_source() {
            state.queue.clear();
            state
                .errors
                .push("Результаты МКЭ изменились. Повторите подбор.".into());
        }
        if let Some(input) = state.queue.pop_front() {
            let start = Instant::now();
            let result = column::design(
                input.width,
                input.height,
                input.layout,
                input.material,
                &input.demands,
            );
            state.results.push(Output {
                input,
                result,
                time_ms: start.elapsed().as_secs_f64() * 1e3,
            });
            ctx.request_repaint();
        }
        let ids: Vec<_> = self
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Column && self.is_selected(c.id))
            .map(|c| c.id)
            .collect();
        let mut open = state.open;
        let mut run = false;
        egui::Window::new("Подбор арматуры колонн · тест")
            .id(egui::Id::unique("column_reinforcement"))
            .open(&mut open)
            .default_size([740., 440.])
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("Колонн выделено {}", ids.len()));
                    if state.queue.is_empty() {
                        run = ui.add_enabled(!ids.is_empty(), egui::Button::new("Выполнить подбор")).clicked();
                    } else if ui.button("Остановить").clicked() {
                        state.queue.clear();
                    }
                });
                ui.small("Проверка нормальных сечений по N, My, Mz из расчёта МКЭ. Расчётные длины и эксцентриситеты задаются в постановке расчёта.");
                if state.source.is_some() && state.source != self.column_force_source() {
                    ui.colored_label(Color32::YELLOW, "Результаты подбора относятся к предыдущему расчёту МКЭ");
                }
                for error in &state.errors {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                if !state.queue.is_empty() || !state.results.is_empty() {
                    let total_ms = state.results.iter().map(|r| r.time_ms).sum::<f64>();
                    ui.label(format!("Готово {} из {} · {:.0} мс расчёта", state.results.len(), state.queue.len() + state.results.len(), total_ms));
                }
                if state.results.is_empty() { return; }
                egui::ScrollArea::vertical().max_height(170.).show(ui, |ui| {
                    egui::Grid::new("column_reinforcement_results").striped(true).show(ui, |ui| {
                        for heading in ["Колонна", "b × h, мм", "As, мм²", "Трещины кр./дл., мм", "Время, мс"] { ui.strong(heading); }
                        ui.end_row();
                        for (i, row) in state.results.iter().enumerate() {
                            ui.selectable_value(&mut state.selected, i, format!("{} · №{}", row.input.name, row.input.id));
                            ui.label(format!("{:.0} × {:.0}", row.input.width, row.input.height));
                            match &row.result {
                                Ok(result) => {
                                    ui.label(format!("{:.1}", result.final_areas.iter().sum::<f64>()));
                                    ui.label(format!("{:.3} / {:.3}", result.crack_short_mm, result.crack_long_mm));
                                }
                                Err(_) => {
                                    ui.colored_label(Color32::LIGHT_RED, "Не подтверждено");
                                    ui.label("—");
                                }
                            }
                            ui.label(format!("{:.1}", row.time_ms));
                            ui.end_row();
                        }
                    });
                });
                ui.separator();
                if let Some(row) = state.results.get(state.selected) {
                    show_section(ui, row);
                }
            });
        state.open = open;
        if run {
            state.results.clear();
            state.selected = 0;
            state.source = self.column_force_source();
            match self.column_design_inputs(&ids) {
                Ok((queue, errors)) => {
                    state.queue = queue;
                    state.errors = errors;
                    ctx.request_repaint();
                }
                Err(error) => state.errors = vec![error],
            }
        }
        self.column_reinforcement = state;
    }
}

fn show_section(ui: &mut egui::Ui, row: &Output) {
    let result = match &row.result {
        Ok(result) => result,
        Err(error) => {
            ui.colored_label(Color32::LIGHT_RED, error);
            return;
        }
    };
    let labels = row.input.layout.labels();
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(158., 158.), egui::Sense::hover());
        let scale = 133. / row.input.width.max(row.input.height) as f32;
        let section = egui::Rect::from_center_size(rect.center(), scale * egui::vec2(row.input.width as f32, row.input.height as f32));
        let painter = ui.painter();
        painter.rect_stroke(section, 0., egui::Stroke::new(1., ui.visuals().weak_text_color()), egui::StrokeKind::Inside);
        let colors = [Color32::LIGHT_BLUE, Color32::LIGHT_GREEN, Color32::LIGHT_RED, Color32::YELLOW, Color32::KHAKI];
        for bar in &result.bars {
            let a = result.final_areas[bar.group] / result.groups[bar.group] as f64;
            let radius = ((a / std::f64::consts::PI).sqrt() as f32 * scale).max(2.);
            let position = rect.center() + scale * egui::vec2(bar.yz[0] as f32, -bar.yz[1] as f32);
            painter.circle_filled(position, radius, colors[bar.group]);
        }
        ui.vertical(|ui| {
            egui::Grid::new("column_reinforcement_groups").striped(true).show(ui, |ui| {
                for heading in ["Группа", "Шт.", "ПС1, мм²", "Итого, мм²", "На стержень, мм²"] { ui.strong(heading); }
                ui.end_row();
                for (i, n) in result.groups.into_iter().enumerate().filter(|(_, n)| *n > 0) {
                    ui.colored_label(colors[i], labels[i]);
                    ui.label(n.to_string());
                    ui.label(format!("{:.1}", result.strength[i]));
                    ui.label(format!("{:.1}", result.final_areas[i]));
                    ui.label(format!("{:.1}", result.final_areas[i] / n as f64));
                    ui.end_row();
                }
            });
            if let Some(&(element, t)) = row.input.stations.get(result.strength_at.1) {
                ui.small(format!("ПС1 · сочетание №{} · стержневой КЭ №{element}, t={t:.3} · ηε={:.3}", result.strength_at.0, result.strain_utilization));
            }
            if let Some(index) = result.crack_at.2 {
                if let Some(&(element, t)) = row.input.stations.get(result.crack_at.1) {
                    let [y, z] = result.bars[index].yz;
                    ui.small(format!("ПС2 · сочетание №{} · КЭ №{element}, t={t:.3} · Y={y:.0}, Z={z:.0} мм · ηcrc={:.3}", result.crack_at.0, result.crack_utilization));
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::super::current_queue_tests::{load, plate_app, solve};
    use super::*;
    use crate::plan_trace::{
        fem::element::Material, loads::Direction, model::LevelAnchor, stiffness::Family,
    };

    #[test]
    fn column_pilot_reads_spatial_fem_forces_for_twelve_columns() {
        let mut app = plate_app();
        let template = app.contours[0].clone();
        app.contours.clear();
        app.stiffnesses.contour_materials.clear();
        app.stiffnesses.assignments.clear();
        app.next_id = 1;
        app.mesh_size = 3100.;
        app.combinations = vec![load_combinations::Combination::new(1, [1])];
        let mut ids = Vec::new();
        for i in 0..12 {
            let xy = [4500. * i as f64, 0.];
            let id = app.next_id;
            let (width, height) = [(350., 350.), (300., 650.), (450., 650.), (600., 600.)][i % 4];
            let section = app.stiffnesses.add(
                Family::Column,
                Material {
                    thickness_mm: height,
                    e_mpa: 30_000.,
                    ..Default::default()
                },
            );
            app.stiffnesses.entries.get_mut(&section).unwrap().width_mm = width;
            app.stiffnesses.assignments.insert(id, section);
            let mut column = Contour {
                id,
                kind: Kind::Column,
                points: vec![xy],
                ..template.clone()
            };
            column.placement.top.anchor = LevelAnchor::Bottom;
            column.placement.top.offset_mm = 3000.;
            app.contours.push(column);
            app.contours.push(Contour {
                id: id + 1,
                kind: Kind::PointRestraint,
                restraint_mask: 63,
                points: vec![xy],
                ..template.clone()
            });
            app.next_id += 2;
            for (axis, value) in [
                (Direction::Z, 320. + 20. * i as f64),
                (Direction::X, 5. + i as f64),
                (Direction::Y, 2. + 0.5 * i as f64),
            ] {
                load(&mut app, Kind::LoadPoint, axis, false, value, vec![xy]);
                app.contours.last_mut().unwrap().placement.slab.offset_mm = 3000.;
            }
            ids.push(id);
        }
        solve(&mut app);
        let (queue, skipped) = app.column_design_inputs(&ids).unwrap();
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(queue.len(), ids.len());
        let mut report = Vec::new();
        for (i, input) in queue.into_iter().enumerate() {
            assert_eq!(input.id, ids[i]);
            let [n, my, mz] = input.demands[0].forces[0];
            assert!((n + 320. + 20. * i as f64).abs() < 1e-6);
            assert!(my.abs() > 1. && mz.abs() > 1.);
            let start = Instant::now();
            let outcome = column::design(
                input.width,
                input.height,
                input.layout,
                input.material,
                &input.demands,
            )
            .unwrap();
            let time_ms = start.elapsed().as_secs_f64() * 1000.;
            assert!(outcome.crack_utilization <= 1. + 1e-8);
            report.push(serde_json::json!({"column":input.id,"width_mm":input.width,"height_mm":input.height,"forces_kn_knm":[n,my,mz],"strength_mm2":outcome.strength,"final_mm2":outcome.final_areas,"crack_short_mm":outcome.crack_short_mm,"crack_long_mm":outcome.crack_long_mm,"time_ms":time_ms}));
        }
        if let Some(path) = std::env::var_os("MINI_FEM_COLUMN_FEM_REPORT") {
            std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
        }
    }
}
