//! Rectangular setting-out grids create ordinary, independently editable global axes.
use super::*;
const MAX_INTERVALS: usize = 500;
#[derive(Clone, Copy, Debug, PartialEq)]
enum Series {
    Numbers,
    Russian,
    Latin,
}
impl Series {
    fn label(self) -> &'static str {
        match self {
            Self::Numbers => "1, 2, 3…",
            Self::Russian => "А, Б, В…",
            Self::Latin => "A, B, C…",
        }
    }
    fn first(self) -> &'static str {
        match self {
            Self::Numbers => "1",
            Self::Russian => "А",
            Self::Latin => "A",
        }
    }
    fn mark(self, start: &str, index: usize) -> Result<String, String> {
        if self == Self::Numbers {
            let n = start
                .trim()
                .parse::<u64>()
                .map_err(|_| "Начальная марка: введите положительное целое число")?;
            return n
                .checked_add(index as u64)
                .filter(|n| *n > 0 && *n <= 1_000_000_000)
                .map(|n| n.to_string())
                .ok_or_else(|| "Марки осей: допустимы числа от 1 до 1000000000".into());
        }
        let alphabet = if self == Self::Russian {
            "АБВГДЕЖИКЛМНПРСТУФШЭЮЯ"
        } else {
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
        }
        .chars()
        .collect::<Vec<_>>();
        let text = start.trim().to_uppercase();
        if text.is_empty() || text.chars().count() > 6 {
            return Err("Введите начальную буквенную марку оси".into());
        }
        let mut value = 0usize;
        for c in text.chars() {
            let digit =
                alphabet.iter().position(|v| *v == c).ok_or_else(|| {
                    format!("Недопустимая марка «{text}» для выбранного алфавита")
                })? + 1;
            value = value
                .checked_mul(alphabet.len())
                .and_then(|v| v.checked_add(digit))
                .ok_or("Слишком большая марка оси")?;
        }
        value = value
            .checked_add(index)
            .ok_or("Слишком большая марка оси")?;
        let mut out = vec![];
        while value > 0 {
            value -= 1;
            out.push(alphabet[value % alphabet.len()]);
            value /= alphabet.len();
        }
        Ok(out.into_iter().rev().collect())
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Direction {
    intervals: Vec<f64>,
    series: Series,
    start: String,
    step: f64,
    count: usize,
}
impl Direction {
    fn positions(&self) -> Result<Vec<f64>, String> {
        if self.intervals.is_empty() || self.intervals.len() > MAX_INTERVALS {
            return Err("Задайте от 1 до 500 интервалов в каждом направлении".into());
        }
        let mut values = vec![0.];
        let mut sum = 0.;
        for step in &self.intervals {
            if !step.is_finite() || !(1. ..=1e6).contains(step) {
                return Err("Интервалы осей: допустимо от 1 до 1000000 мм".into());
            }
            sum += step;
            values.push(sum);
        }
        self.series.mark(&self.start, self.intervals.len())?;
        Ok(values)
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Config {
    x: Direction,
    y: Direction,
    pub origin: Point,
    anchor: Point,
    angle: f64,
    extension: f64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            x: Direction {
                intervals: vec![6000.; 3],
                series: Series::Numbers,
                start: "1".into(),
                step: 6000.,
                count: 1,
            },
            y: Direction {
                intervals: vec![6000.; 2],
                series: Series::Russian,
                start: "А".into(),
                step: 6000.,
                count: 1,
            },
            origin: [0., 0.],
            anchor: [0., 0.],
            angle: 0.,
            extension: 2000.,
        }
    }
}
struct Axis {
    name: String,
    points: [Point; 2],
}
impl Config {
    fn lines(&self, origin: Point) -> Result<Vec<Axis>, String> {
        if origin.iter().any(|v| !v.is_finite() || v.abs() > 1e9)
            || self
                .anchor
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
            || !self.angle.is_finite()
            || self.angle.abs() > 360000.
            || !self.extension.is_finite()
            || !(0. ..=1e6).contains(&self.extension)
        {
            return Err("Проверьте точку привязки, угол и продление осей".into());
        }
        let x = self.x.positions()?;
        let y = self.y.positions()?;
        let width = *x.last().unwrap();
        let height = *y.last().unwrap();
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let at = |x: f64, y: f64| {
            let x = x - width * self.anchor[0];
            let y = y - height * self.anchor[1];
            [origin[0] + cos * x - sin * y, origin[1] + sin * x + cos * y]
        };
        let mut lines = vec![];
        for (i, &x) in x.iter().enumerate() {
            lines.push(Axis {
                name: self.x.series.mark(&self.x.start, i)?,
                points: [at(x, 0.), at(x, height)],
            });
        }
        for (i, &y) in y.iter().enumerate() {
            lines.push(Axis {
                name: self.y.series.mark(&self.y.start, i)?,
                points: [at(0., y), at(width, y)],
            });
        }
        Ok(lines)
    }
}
#[derive(Default)]
pub(super) struct State {
    pub active: bool,
    pub open: bool,
    pub placing: bool,
    config: Config,
}

fn direction_ui(ui: &mut egui::Ui, d: &mut Direction, index: usize) {
    ui.strong(if index == 0 {
        "Вертикальные оси (X)"
    } else {
        "Горизонтальные оси (Y)"
    });
    ui.horizontal(|ui| {
        let before = d.series;
        egui::ComboBox::from_id_salt(("axis_series", index))
            .width(105.)
            .selected_text(d.series.label())
            .show_ui(ui, |ui| {
                for series in [Series::Numbers, Series::Russian, Series::Latin] {
                    ui.selectable_value(&mut d.series, series, series.label());
                }
            });
        if d.series != before {
            d.start = d.series.first().into();
        }
        ui.label("С");
        ui.add(
            egui::TextEdit::singleline(&mut d.start)
                .desired_width(40.)
                .char_limit(6),
        )
        .on_hover_text("Начальная марка оси");
    });
    let mut remove = None;
    egui::ScrollArea::vertical()
        .id_salt(("axis_intervals_scroll", index))
        .max_height(190.)
        .show(ui, |ui| {
            egui::Grid::new(("axis_intervals", index))
                .striped(true)
                .num_columns(4)
                .min_col_width(0.)
                .spacing([6., 4.])
                .show(ui, |ui| {
                    for label in ["Ось", "Интервал, мм", "Позиция, мм", ""] {
                        ui.label(label);
                    }
                    ui.end_row();
                    let mut position = 0.;
                    for row in 0..=d.intervals.len() {
                        ui.label(d.series.mark(&d.start, row).unwrap_or_else(|_| "—".into()));
                        if row == 0 {
                            ui.label("—");
                        } else {
                            ui.push_id(row, |ui| {
                                ui.add_sized(
                                    [80., 20.],
                                    mini_fem::numeric::drag(&mut d.intervals[row - 1])
                                        .range(1. ..=1e6)
                                        .speed(100.)
                                        .max_decimals(2)
                                        .update_while_editing(false),
                                )
                            });
                            position += d.intervals[row - 1];
                        }
                        ui.label(format!("{position:.1}"));
                        if row == 0 {
                            ui.label("");
                        } else if ui
                            .small_button("−")
                            .on_hover_text("Удалить интервал")
                            .clicked()
                        {
                            remove = Some(row - 1);
                        }
                        ui.end_row();
                    }
                });
        });
    if let Some(i) = remove {
        d.intervals.remove(i);
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("Шаг, мм");
        ui.add(
            mini_fem::numeric::drag(&mut d.step)
                .range(1. ..=1e6)
                .speed(100.),
        );
        ui.label("×");
        ui.add(mini_fem::numeric::drag(&mut d.count).range(1..=MAX_INTERVALS));
        if ui
            .add_enabled(
                d.intervals.len() + d.count <= MAX_INTERVALS,
                egui::Button::new("Добавить"),
            )
            .clicked()
        {
            d.intervals.extend(std::iter::repeat_n(d.step, d.count));
        }
    });
}

impl App {
    pub(super) fn axis_grid_controls(&mut self, ui: &mut egui::Ui) {
        let before = self.axis_grid.active;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.axis_grid.active, false, "Линия");
            ui.selectable_value(&mut self.axis_grid.active, true, "Сетка");
            if self.axis_grid.active && ui.button("Параметры…").clicked() {
                self.axis_grid.open = true;
                self.axis_grid.placing = false;
            }
        });
        if before != self.axis_grid.active {
            self.draft.clear();
            self.draft_segments.clear();
            self.curve_controls.clear();
            self.sketch_history.clear();
            self.reset_dynamic();
            self.tool = Tool::Line;
            self.axis_grid.open = self.axis_grid.active;
            self.axis_grid.placing = false;
        }
        if self.axis_grid.active {
            ui.small(if self.axis_grid.placing {
                "Укажите точку привязки сетки; Esc — отмена."
            } else {
                "Настройте интервалы и марки осей в окне параметров."
            });
        }
    }
    pub(super) fn axis_grid_window(&mut self, ctx: &egui::Context) {
        if !self.axis_grid.open || self.mode != Some(Kind::Axis) {
            return;
        }
        let mut state = std::mem::take(&mut self.axis_grid);
        let mut open = true;
        let mut action = 0;
        egui::Window::new("Сетка осей")
            .id(egui::Id::unique("axis_grid_window"))
            .open(&mut open)
            .default_width(640.)
            .default_pos(ctx.content_rect().center() - egui::vec2(320., 250.))
            .collapsible(false)
            .resizable(true)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.label("Прямоугольная сетка · общие оси проекта");
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label("Точка привязки");
                        egui::Grid::new("axis_grid_anchor")
                            .spacing([3., 3.])
                            .show(ui, |ui| {
                                for y in (0..3).rev() {
                                    for x in 0..3 {
                                        let point = [x as f64 * 0.5, y as f64 * 0.5];
                                        let selected = state.config.anchor == point;
                                        let response = ui.add(
                                            egui::Button::new("")
                                                .selected(selected)
                                                .min_size(Vec2::splat(20.)),
                                        );
                                        ui.painter().circle_filled(
                                            response.rect.center(),
                                            if selected { 4. } else { 2. },
                                            ui.visuals().text_color(),
                                        );
                                        if response.clicked() {
                                            state.config.anchor = point;
                                        }
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                    ui.add_space(20.);
                    egui::Grid::new("axis_grid_position")
                        .num_columns(4)
                        .show(ui, |ui| {
                            for (index, label) in ["X, мм", "Y, мм"].into_iter().enumerate() {
                                ui.label(label);
                                ui.add(
                                    mini_fem::numeric::drag(&mut state.config.origin[index])
                                        .speed(100.)
                                        .max_decimals(2)
                                        .update_while_editing(false),
                                );
                            }
                            ui.end_row();
                            ui.label("Угол, °");
                            ui.add(
                                mini_fem::numeric::drag(&mut state.config.angle)
                                    .range(-360. ..=360.)
                                    .speed(1.),
                            );
                            ui.label("Продление, мм");
                            ui.add(
                                mini_fem::numeric::drag(&mut state.config.extension)
                                    .range(0. ..=1e6)
                                    .speed(100.)
                                    .update_while_editing(false),
                            );
                            ui.end_row();
                        });
                });
                ui.separator();
                ui.columns(2, |columns| {
                    direction_ui(&mut columns[0], &mut state.config.x, 0);
                    direction_ui(&mut columns[1], &mut state.config.y, 1);
                });
                ui.separator();
                let validation = state.config.lines(state.config.origin);
                if let Err(ref error) = validation {
                    ui.colored_label(Color32::LIGHT_RED, error);
                } else {
                    ui.small(format!(
                        "Осей: {} · после создания каждую ось можно редактировать отдельно",
                        validation.as_ref().unwrap().len()
                    ));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            validation.is_ok(),
                            egui::Button::new("Указать точку на модели"),
                        )
                        .clicked()
                    {
                        action = 1;
                    }
                    if ui
                        .add_enabled(validation.is_ok(), egui::Button::new("Создать по X, Y"))
                        .clicked()
                    {
                        action = 2;
                    }
                    if ui.button("Отмена").clicked() {
                        action = 3;
                    }
                });
            });
        state.open = open && action == 0;
        if !open || action == 3 {
            state.placing = false;
        }
        if action == 1 {
            state.placing = true;
        }
        let origin = state.config.origin;
        self.axis_grid = state;
        if action == 2 {
            self.axis_grid.placing = true;
            if let Err(error) = self.create_axis_grid(origin) {
                self.status = error;
                self.axis_grid.open = true;
            }
        }
    }
    pub(super) fn create_axis_grid(&mut self, origin: Point) -> Result<usize, String> {
        if self.kind_editing_blocked(Kind::Axis)
            || self.mesh_job.is_some()
            || self.analysis_job.is_some()
        {
            return Err("Сейчас создание осей недоступно".into());
        }
        let lines = self.axis_grid.config.lines(origin)?;
        let mut next = self.next_id.max(
            self.contours
                .iter()
                .map(|c| c.id)
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        );
        let mut axes = vec![];
        let mut skipped = 0;
        for line in lines {
            if self
                .contours
                .iter()
                .chain(&axes)
                .filter(|c| c.kind == Kind::Axis && c.points.len() == 2)
                .any(|c| {
                    let near = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6;
                    (near(c.points[0], line.points[0]) && near(c.points[1], line.points[1]))
                        || (near(c.points[0], line.points[1]) && near(c.points[1], line.points[0]))
                })
            {
                skipped += 1;
                continue;
            }
            let mut c = Contour {
                id: next,
                name: line.name,
                kind: Kind::Axis,
                points: line.points.to_vec(),
                curves: vec![],
                parent: None,
                support_open: true,
                placement: model::Placement {
                    axis_extension_mm: self.axis_grid.config.extension,
                    ..Default::default()
                },
                auxiliary_style: None,
                mesh_size_mm: 0.,
                column_angle: 0.,
                calculate_effective_length: false,
                restraint_mask: 4,
                use_foundation: false,
                foundation: None,
                grid: None,
                load: None,
                refinement: None,
            };
            c.rebuild()?;
            model::validate_candidate(&self.contours, &c)?;
            next = next.checked_add(1).ok_or("Исчерпаны ID объектов")?;
            axes.push(c);
        }
        let count = axes.len();
        if count > 0 {
            self.history.push(self.contours.clone());
            let ids = axes.iter().map(|c| c.id).collect::<Vec<_>>();
            self.contours.extend(axes);
            self.next_id = next;
            self.source_view = None;
            self.rebuild_index();
            self.invalidate_scene_buffers();
            self.spatial.cache_reset();
            self.select_ids(ids, egui::Modifiers::NONE);
        }
        self.axis_grid.config.origin = origin;
        self.status = format!(
            "Добавлено осей: {count}. Совпадающих пропущено: {skipped}. Ctrl+Z — отменить сетку."
        );
        Ok(count)
    }
    pub(super) fn paint_axis_grid_preview(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        origin: Point,
        project: &impl Fn(Point) -> (Pos2, f64),
    ) {
        if !self.axis_grid.active || !self.axis_grid.placing || self.axis_grid.open {
            return;
        }
        if let Ok(lines) = self.axis_grid.config.lines(origin) {
            let ink = self.contour_color(Kind::Axis);
            for line in lines {
                let ends = axes::extend(line.points, self.axis_grid.config.extension).map(project);
                for [a, b] in axes::segments(ends[0], ends[1], rect) {
                    painter.line_segment([a.0, b.0], Stroke::new(1.5, ink));
                }
                for p in ends {
                    if rect.contains(p.0) {
                        painter.circle_stroke(p.0, 11., Stroke::new(1.5, ink));
                        painter.text(
                            p.0,
                            egui::Align2::CENTER_CENTER,
                            &line.name,
                            egui::FontId::proportional(12.),
                            ink,
                        );
                    }
                }
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn smoke_axis_grid(&mut self, dialog: bool) {
        self.begin(Kind::Axis);
        self.axis_grid.active = true;
        self.axis_grid.placing = true;
        self.axis_grid.config.x.intervals = vec![6000., 4500., 6000.];
        self.axis_grid.config.y.intervals = vec![5000., 7000.];
        self.create_axis_grid([0., 0.]).unwrap();
        self.select_only(None);
        self.axis_grid.open = dialog;
        if !dialog {
            self.mode = None;
            self.axis_grid.placing = false;
        }
        self.fit = true;
    }
}
#[cfg(test)]
#[path = "axis_grid_tests.rs"]
mod tests;
