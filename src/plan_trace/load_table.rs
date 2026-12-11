use super::object_properties::{Change, Item};
use super::*;
use crate::plan_trace::loads::{Direction, ForceUnits, LoadType, Magnitude};
use std::collections::BTreeSet;

const ROW_HEIGHT: f32 = 25.;
const RESIZE_HANDLE: f32 = 7.;
const CASE_HEADERS: [&str; 5] = ["Имя", "Тип", "γf", "γl", "Удалить"];
const LOAD_TYPES: [(Kind, bool); 5] = [
    (Kind::LoadArea, false),
    (Kind::LoadLine, false),
    (Kind::LoadPoint, false),
    (Kind::LoadPoint, true),
    (Kind::LoadHole, false),
];
const COLUMNS: [(&str, f32); 11] = [
    ("Цвет", 86.),
    ("Имя", 189.),
    ("Этаж", 108.),
    ("Тип", 105.),
    ("Интенсивность", 118.),
    ("Направление", 108.),
    ("Загружение", 205.),
    ("С учётом коэфф.", 110.),
    ("Сетка", 56.),
    ("Удалить", 60.),
    ("На схеме", 64.),
];

pub(super) struct State {
    pub(super) open: bool,
    cases_open: bool,
    combinations_open: bool,
    kinds: [bool; 4],
    axes: [bool; 3],
    widths: [f32; COLUMNS.len()],
    sort: Option<(usize, bool)>,
    selected: BTreeSet<u64>,
    anchor: Option<u64>,
    name: Option<(u64, String)>,
    pub(super) filters: Vec<Filter>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            cases_open: false,
            combinations_open: false,
            kinds: [true; 4],
            axes: [true; 3],
            widths: COLUMNS.map(|(_, width)| width),
            sort: None,
            selected: BTreeSet::new(),
            anchor: None,
            name: None,
            filters: vec![],
        }
    }
}

impl State {
    fn filter_rows(&self, rows: &mut Vec<Row>, units: ForceUnits, gravity: f64) {
        rows.retain(|row| row.shown(self));
        for filter in self.filters.iter().filter(|filter| filter.enabled) {
            filter.rule.retain_rows(rows, units, gravity);
        }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Filter {
    enabled: bool,
    rule: Rule,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Rule {
    Name(String),
    Floor(u64),
    Kind(Kind, bool),
    Direction(Direction),
    Case(u64),
    Intensity {
        weighted: bool,
        at_least: bool,
        limit: Magnitude,
    },
    Mesh(bool),
    Color([u8; 3]),
}

impl Rule {
    fn label(&self) -> &'static str {
        match self {
            Self::Name(_) => "Имя содержит",
            Self::Floor(_) => "Этаж",
            Self::Kind(..) => "Тип",
            Self::Direction(_) => "Направление",
            Self::Case(_) => "Загружение",
            Self::Intensity { weighted: true, .. } => "С учётом коэфф.",
            Self::Intensity { .. } => "Интенсивность",
            Self::Mesh(_) => "Сетка",
            Self::Color(_) => "Цвет",
        }
    }

    fn retain_rows(&self, rows: &mut Vec<Row>, units: ForceUnits, gravity: f64) {
        match self {
            Self::Name(query) => {
                let query = query.trim().to_lowercase();
                if !query.is_empty() {
                    rows.retain(|row| row.name.to_lowercase().contains(&query));
                }
            }
            Self::Floor(id) => rows.retain(|r| r.floor == *id),
            Self::Kind(kind, moment) => rows.retain(|r| r.kind == *kind && r.moment == *moment),
            Self::Direction(direction) => rows.retain(|r| r.direction == *direction),
            Self::Case(id) => rows.retain(|r| r.case == *id),
            Self::Intensity {
                weighted,
                at_least,
                limit,
            } => {
                let limit = limit.in_units(units, gravity);
                rows.retain(|r| {
                    let value = if *weighted {
                        r.magnitude * r.factor
                    } else {
                        r.magnitude
                    };
                    r.kind != Kind::LoadHole
                        && if *at_least {
                            value >= limit
                        } else {
                            value <= limit
                        }
                });
            }
            Self::Mesh(mesh) => rows.retain(|r| r.mesh == *mesh),
            Self::Color(color) => rows.retain(|r| r.color == *color),
        }
    }
}

struct Row {
    id: u64,
    name: String,
    kind: Kind,
    floor: u64,
    case: u64,
    magnitude: f64,
    factor: f64,
    direction: Direction,
    moment: bool,
    mesh: bool,
    color: [u8; 3],
    custom_color: bool,
    editable: bool,
    removable: bool,
}

impl Row {
    fn type_index(&self) -> usize {
        match self.kind {
            Kind::LoadArea | Kind::LoadHole => 0,
            Kind::LoadLine => 1,
            _ if self.moment => 3,
            _ => 2,
        }
    }
    fn type_name(&self) -> &'static str {
        if self.moment {
            "Момент"
        } else {
            self.kind.label()
        }
    }
    fn shown(&self, state: &State) -> bool {
        let direction = self.direction.index();
        state.kinds[self.type_index()]
            && state
                .axes
                .get(direction)
                .copied()
                .unwrap_or(state.axes[0] || state.axes[1])
    }
    fn name_id(&self) -> egui::Id {
        egui::Id::new(("load_table_name", self.id))
    }
}

enum Action {
    Edit(u64, Change, egui::Id),
    Reveal(u64),
    Delete(u64),
}

fn edited_rows(rows: &[Row], selected: &BTreeSet<u64>, id: u64, change: &Change) -> Vec<Item> {
    let batch = selected.contains(&id);
    rows.iter()
        .filter(|row| row.id == id || batch && selected.contains(&row.id))
        .filter(|row| {
            row.editable
                && match change {
                    Change::Name(_) => true,
                    Change::LoadDirection(Direction::NormalXoy) => row.kind == Kind::LoadLine,
                    _ => row.kind != Kind::LoadHole,
                }
        })
        .map(|row| Item::Contour(row.id))
        .collect()
}

fn filter_value<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    current: &mut T,
    values: impl IntoIterator<Item = (T, String)>,
    missing: &str,
) {
    let values = values.into_iter().collect::<Vec<_>>();
    let label = values
        .iter()
        .find(|(v, _)| v == current)
        .map_or(missing, |(_, label)| label.as_str());
    egui::ComboBox::from_id_salt("load_filter_value")
        .selected_text(label)
        .show_ui(ui, |ui| {
            for (value, label) in values {
                ui.selectable_value(current, value, label);
            }
        });
}

fn cell(
    ui: &mut egui::Ui,
    column: usize,
    width: f32,
    draw: impl FnOnce(&mut egui::Ui),
) -> egui::Rect {
    let (_, rect) = ui.allocate_space(egui::vec2(width, ROW_HEIGHT));
    let content = egui::Rect::from_min_max(rect.min, rect.max - egui::vec2(RESIZE_HANDLE, 0.));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(column)
            .max_rect(content)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(content));
    draw(&mut child);
    rect
}

fn resized_width(ui: &egui::Ui, column: usize, rect: egui::Rect) -> Option<f32> {
    let x = rect.right();
    let handle = egui::Rect::from_min_size(
        egui::pos2(x - RESIZE_HANDLE, rect.top()),
        egui::vec2(RESIZE_HANDLE + ui.spacing().item_spacing.x, ROW_HEIGHT),
    );
    let divider = ui
        .interact(
            handle,
            ui.id().with(("column_width", column)),
            egui::Sense::drag(),
        )
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
    let color = if divider.hovered() || divider.dragged() {
        ui.visuals().selection.stroke.color
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke.color
    };
    ui.painter().vline(
        x - 3.,
        handle.y_range().shrink(4.),
        egui::Stroke::new(1_f32, color),
    );
    divider
        .dragged()
        .then(|| (rect.width() + divider.drag_delta().x).clamp(54., 640.))
}

fn sort_header(ui: &mut egui::Ui, label: &str, descending: Option<bool>) -> bool {
    const ARROW_WIDTH: f32 = 15.;
    if descending.is_some() {
        ui.set_max_width((ui.available_width() - ARROW_WIDTH).max(1.));
    }
    let button = ui.add(egui::Button::new(label).small().truncate());
    let Some(descending) = descending else {
        return button.clicked();
    };
    let hit = Rect::from_min_size(
        button.rect.right_top(),
        egui::vec2(ARROW_WIDTH, button.rect.height()),
    );
    let response = ui.interact(hit, button.id.with("sort_arrow"), egui::Sense::click());
    let center = hit.center();
    let dy = if descending { 1. } else { -1. };
    let tip = center + egui::vec2(0., 5. * dy);
    let stroke = egui::Stroke::new(1.5_f32, ui.visuals().text_color());
    ui.painter()
        .line_segment([center - egui::vec2(0., 5. * dy), tip], stroke);
    ui.painter().add(egui::Shape::line(
        vec![
            tip + egui::vec2(-3.4, -3.4 * dy),
            tip,
            tip + egui::vec2(3.4, -3.4 * dy),
        ],
        stroke,
    ));
    button.clicked() || response.clicked()
}

impl App {
    pub(super) fn load_ribbon(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (icon, label, kind, moment) in [
                (Icon::Area, "Распределённая", Kind::LoadArea, false),
                (Icon::Line, "Линейная", Kind::LoadLine, false),
                (Icon::Point, "Сосредоточенная", Kind::LoadPoint, false),
                (Icon::Moment, "Момент", Kind::LoadPoint, true),
                (Icon::Opening, "Отверстие нагрузки", Kind::LoadHole, false),
            ] {
                let enabled = self.load.is_none()
                    && !self.is_kind_locked(kind)
                    && self.show_loads
                    && (kind != Kind::LoadHole || self.selected_load_area().is_some());
                if ribbon_button(
                    ui,
                    icon,
                    label,
                    enabled,
                    self.mode == Some(kind) && self.new_load_moment == moment,
                ) {
                    self.begin_with_moment(kind, moment);
                }
            }
            ui.separator();
            if ribbon_button(ui, Icon::Wind, "Ветер", true, self.wind.open) {
                self.wind.open = true;
            }
            if ribbon_button(
                ui,
                Icon::Table,
                "Таблица нагрузок",
                true,
                self.load_table.open,
            ) {
                self.load_table.open = true;
            }
            if ribbon_button(
                ui,
                Icon::Cases,
                "Загружения",
                true,
                self.load_table.cases_open,
            ) {
                self.load_table.cases_open = true;
            }
            if ribbon_button(
                ui,
                Icon::Combinations,
                "Сочетания",
                true,
                self.load_table.combinations_open,
            ) {
                self.load_table.combinations_open = true;
            }
            ui.separator();
            self.new_load_controls(ui);
        });
    }

    pub(super) fn load_manager_windows(&mut self, ctx: &egui::Context) {
        let mut cases_open = self.load_table.cases_open;
        egui::Window::new("Загружения")
            .id(egui::Id::new("load_cases_window"))
            .default_size([640., 375.])
            .min_size([360., 180.])
            .open(&mut cases_open)
            .show(ctx, |ui| {
                let name_width = (ui.available_width() * 0.47).clamp(160., 440.);
                self.load_case_table(ui, name_width, 150., true);
            });
        self.load_table.cases_open = cases_open;
        let mut combinations_open = self.load_table.combinations_open;
        egui::Window::new("Сочетания нагрузок")
            .id(egui::Id::new("load_combinations_window"))
            .default_size([840., 420.])
            .min_size([360., 200.])
            .open(&mut combinations_open)
            .show(ctx, |ui| {
                self.combination_table(ui, (ui.available_height() - 26.).max(140.));
            });
        self.load_table.combinations_open = combinations_open;
    }

    pub(super) fn load_case_table(
        &mut self,
        ui: &mut egui::Ui,
        name_width: f32,
        type_width: f32,
        scroll_rows: bool,
    ) {
        if ui
            .add_enabled(!self.input_locked, egui::Button::new("Добавить загружение"))
            .clicked()
        {
            self.load_cases
                .push(crate::plan_trace::loads::LoadCase::new(self.next_load));
            self.next_load += 1;
        }
        let mut remove_case = None;
        let can_remove = self.load_cases.len() > 1;
        let occupied = self
            .contours
            .iter()
            .filter_map(|c| c.load.as_ref().map(|l| l.case_id))
            .collect::<BTreeSet<_>>();
        let id = ui.make_persistent_id("load_case_widths");
        let mut adjusted = ui
            .data(|d| d.get_temp::<[Option<f32>; CASE_HEADERS.len()]>(id))
            .unwrap_or_default();
        let defaults = [name_width, type_width, 56., 56., 61.];
        let widths: [f32; CASE_HEADERS.len()] =
            std::array::from_fn(|i| adjusted[i].unwrap_or(defaults[i]));
        egui::ScrollArea::horizontal()
            .id_salt("load_case_scroll")
            .show(ui, |ui| {
                let width = widths.iter().sum::<f32>()
                    + ui.spacing().item_spacing.x * (widths.len() - 1) as f32;
                ui.set_min_width(width);
                ui.horizontal(|ui| {
                    for (i, label) in CASE_HEADERS.into_iter().enumerate() {
                        let rect = cell(ui, i, widths[i], |ui| {
                            let response = ui.add(egui::Label::new(label).truncate());
                            match i {
                                2 => {
                                    response.on_hover_text("Коэффициент надёжности по нагрузке");
                                }
                                3 => {
                                    response.on_hover_text("Коэффициент длительности");
                                }
                                _ => {}
                            }
                        });
                        if let Some(width) = resized_width(ui, i, rect) {
                            adjusted[i] = Some(width);
                        }
                    }
                });
                ui.separator();
                let mut draw_rows = |ui: &mut egui::Ui| {
                    if self.input_locked {
                        ui.disable();
                    }
                    for (index, case) in self.load_cases.iter_mut().enumerate() {
                        ui.push_id(case.id, |ui| {
                            if index % 2 != 0 {
                                let rect = Rect::from_min_size(
                                    ui.next_widget_position(),
                                    egui::vec2(width, ROW_HEIGHT),
                                );
                                ui.painter()
                                    .rect_filled(rect, 0., ui.visuals().faint_bg_color);
                            }
                            ui.horizontal(|ui| {
                                cell(ui, 0, widths[0], |ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut case.name)
                                            .desired_width((ui.available_width() - 8.).max(12.)),
                                    );
                                });
                                cell(ui, 1, widths[1], |ui| {
                                    egui::ComboBox::from_id_salt("load_type")
                                        .width(ui.available_width())
                                        .truncate()
                                        .selected_text(case.kind.label())
                                        .show_ui(ui, |ui| {
                                            for kind in LoadType::ALL {
                                                if ui
                                                    .selectable_value(
                                                        &mut case.kind,
                                                        kind,
                                                        kind.label(),
                                                    )
                                                    .changed()
                                                    && kind == LoadType::SelfWeight
                                                {
                                                    case.gamma_l = 1.;
                                                }
                                            }
                                        });
                                });
                                for (i, coefficient) in [&mut case.gamma_f, &mut case.gamma_l]
                                    .into_iter()
                                    .enumerate()
                                {
                                    cell(ui, i + 2, widths[i + 2], |ui| {
                                        ui.add_sized(
                                            [ui.available_width(), 20.],
                                            egui::DragValue::new(coefficient)
                                                .range(0.0..=100.)
                                                .speed(0.05)
                                                .max_decimals(3),
                                        );
                                    });
                                }
                                cell(ui, 4, widths[4], |ui| {
                                    let protected =
                                        self.loads_locked && occupied.contains(&case.id);
                                    if ui
                                        .add_enabled(
                                            can_remove && !protected,
                                            egui::Button::new("−"),
                                        )
                                        .on_hover_text(if !can_remove {
                                            "Должно остаться хотя бы одно загружение"
                                        } else if protected {
                                            "Снимите блокировку нагрузок"
                                        } else {
                                            "Удалить загружение"
                                        })
                                        .clicked()
                                    {
                                        remove_case = Some(case.id);
                                    }
                                });
                            });
                        });
                    }
                };
                if scroll_rows {
                    egui::ScrollArea::vertical()
                        .id_salt("load_case_rows")
                        .show(ui, draw_rows);
                } else {
                    draw_rows(ui);
                }
            });
        ui.data_mut(|d| d.insert_temp(id, adjusted));
        if let Some(id) = remove_case {
            self.request_delete_load_case(id);
        }
    }

    fn load_table_rows(&self, cases: &BTreeMap<u64, f64>) -> Vec<Row> {
        let editing = !self.input_locked
            && self.mesh_job.is_none()
            && self.analysis_job.is_none()
            && self.alternative_job.is_none();
        self.contours
            .iter()
            .filter_map(|c| {
                if !c.kind.is_load() {
                    return None;
                }
                let data = c.load.as_ref()?;
                let factor = *cases.get(&data.case_id)?;
                let type_name = if data.moment {
                    "Момент"
                } else {
                    c.kind.label()
                };
                let name = if !data.name.is_empty() {
                    data.name.clone()
                } else if !c.name.is_empty() {
                    c.name.clone()
                } else {
                    format!("{type_name} {}", c.id)
                };
                let editable =
                    editing && !self.is_kind_locked(c.kind) && !self.generator_readonly(c.id);
                Some(Row {
                    id: c.id,
                    name,
                    kind: c.kind,
                    floor: self.building.owner(c.id),
                    case: data.case_id,
                    magnitude: data.magnitude.in_units(self.load_units, self.gravity),
                    factor,
                    direction: data.direction,
                    moment: data.moment,
                    mesh: data.mesh_constraint,
                    color: c.placement.load_color.unwrap_or_else(|| {
                        let [r, g, b, _] = self.contour_color(c.kind).to_array();
                        [r, g, b]
                    }),
                    custom_color: c.placement.load_color.is_some(),
                    editable,
                    removable: editable && !self.object_hidden_without_sections(c),
                })
            })
            .collect()
    }

    fn load_filter_menu(&self, ui: &mut egui::Ui, filters: &mut Vec<Filter>) {
        let limit = Magnitude {
            value: 0.,
            units: self.load_units,
        };
        let [r, g, b, _] = self.contour_color(Kind::LoadArea).to_array();
        ui.menu_button("+ Фильтр", |ui| {
            for rule in [
                Rule::Name(String::new()),
                Rule::Floor(self.building.active),
                Rule::Kind(Kind::LoadArea, false),
                Rule::Direction(Direction::Z),
                Rule::Case(self.active_load),
                Rule::Intensity {
                    weighted: false,
                    at_least: true,
                    limit,
                },
                Rule::Intensity {
                    weighted: true,
                    at_least: true,
                    limit,
                },
                Rule::Mesh(true),
                Rule::Color([r, g, b]),
            ] {
                if ui.button(rule.label()).clicked() {
                    filters.push(Filter {
                        enabled: true,
                        rule,
                    });
                    ui.close_menu();
                }
            }
        });
    }

    fn load_filter_rows(&self, ui: &mut egui::Ui, filters: &mut Vec<Filter>) {
        if filters.is_empty() {
            return;
        }
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("load_filter_rows")
            .max_height(126.)
            .show(ui, |ui| {
                for (index, filter) in filters.iter_mut().enumerate() {
                    ui.push_id(index, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut filter.enabled, filter.rule.label())
                                .on_hover_text("Учитывать этот фильтр");
                            match &mut filter.rule {
                                Rule::Name(query) => {
                                    ui.add(
                                        egui::TextEdit::singleline(query)
                                            .hint_text("Часть имени")
                                            .desired_width(160.),
                                    );
                                }
                                Rule::Floor(id) => filter_value(
                                    ui,
                                    id,
                                    self.building.floors.iter().map(|f| (f.id, f.name.clone())),
                                    "Этаж удалён",
                                ),
                                Rule::Kind(kind, moment) => {
                                    let mut value = (*kind, *moment);
                                    filter_value(
                                        ui,
                                        &mut value,
                                        LOAD_TYPES.map(|(kind, moment)| {
                                            (
                                                (kind, moment),
                                                if moment { "Момент" } else { kind.label() }
                                                    .to_owned(),
                                            )
                                        }),
                                        "Выберите тип",
                                    );
                                    (*kind, *moment) = value;
                                }
                                Rule::Direction(direction) => filter_value(
                                    ui,
                                    direction,
                                    [
                                        Direction::X,
                                        Direction::Y,
                                        Direction::Z,
                                        Direction::NormalXoy,
                                    ]
                                    .map(|axis| (axis, axis.label(false).to_owned())),
                                    "Выберите направление",
                                ),
                                Rule::Case(id) => filter_value(
                                    ui,
                                    id,
                                    self.load_cases.iter().map(|c| (c.id, c.display_name())),
                                    "Загружение удалено",
                                ),
                                Rule::Intensity {
                                    at_least, limit, ..
                                } => {
                                    filter_value(
                                        ui,
                                        at_least,
                                        [(true, "От".into()), (false, "До".into())],
                                        "",
                                    );
                                    let mut value = limit.in_units(self.load_units, self.gravity);
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut value)
                                                .speed(0.1)
                                                .update_while_editing(false),
                                        )
                                        .on_hover_text(
                                            "Порог в единицах столбца. Знак значения учитывается.",
                                        )
                                        .changed()
                                        && value.is_finite()
                                    {
                                        *limit = Magnitude {
                                            value,
                                            units: self.load_units,
                                        };
                                    }
                                }
                                Rule::Mesh(mesh) => filter_value(
                                    ui,
                                    mesh,
                                    [(true, "Да".into()), (false, "Нет".into())],
                                    "",
                                ),
                                Rule::Color(color) => {
                                    ui.color_edit_button_srgb(color);
                                }
                            }
                            if ui
                                .small_button("−")
                                .on_hover_text("Удалить фильтр")
                                .clicked()
                            {
                                remove = Some(index);
                            }
                        });
                    });
                }
            });
        if let Some(index) = remove {
            filters.remove(index);
        }
    }

    pub(super) fn load_table_window(&mut self, ctx: &egui::Context) {
        if !self.load_table.open {
            return;
        }
        let mut state = std::mem::take(&mut self.load_table);
        let mut open = true;
        let cases = if self.result_by_combinations {
            self.view_weights()
                .unwrap_or_default()
                .into_iter()
                .filter(|(_, factor)| *factor != 0.)
                .collect::<BTreeMap<_, _>>()
        } else {
            BTreeMap::from([(
                self.active_load,
                self.displayed_load_factor(self.active_load).unwrap_or(0.),
            )])
        };
        let mut rows = self.load_table_rows(&cases);
        let mut actions = Vec::new();
        egui::Window::new("Таблица нагрузок")
            .id(egui::Id::new("load_table"))
            .default_size([1300., 470.])
            .min_width(430.)
            .min_height(180.)
            .resizable(true)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let title = if self.result_by_combinations {
                        self.combinations
                            .iter()
                            .find(|c| c.id == self.active_combination)
                            .map_or_else(
                                || format!("Сочетание {}", self.active_combination),
                                |c| format!("Сочетание · {}", c.display_name()),
                            )
                    } else {
                        self.active_load_name()
                    };
                    ui.strong(title);
                    ui.separator();
                    for (enabled, (label, help)) in state.kinds.iter_mut().zip([
                        ("qa", "Площадные нагрузки и их отверстия"),
                        ("ql", "Линейные нагрузки"),
                        ("p", "Сосредоточенные силы"),
                        ("m", "Сосредоточенные моменты"),
                    ]) {
                        ui.checkbox(enabled, label).on_hover_text(help);
                    }
                    ui.separator();
                    for (enabled, axis) in state.axes.iter_mut().zip(["X", "Y", "Z"]) {
                        ui.checkbox(enabled, axis);
                    }
                    ui.separator();
                    self.load_filter_menu(ui, &mut state.filters);
                });
                self.load_filter_rows(ui, &mut state.filters);
                state.filter_rows(&mut rows, self.load_units, self.gravity);
                self.sort_load_table(&mut rows, state.sort);
                let ids = rows.iter().map(|row| row.id).collect::<BTreeSet<_>>();
                state.selected.retain(|id| ids.contains(id));
                ui.label(format!(
                    "Нагрузок {} · выделено {}",
                    rows.len(),
                    state.selected.len()
                ));
                if self
                    .load_cases
                    .iter()
                    .any(|c| c.kind == LoadType::SelfWeight && cases.contains_key(&c.id))
                {
                    ui.small("Собственный вес задаётся материалами и сечениями.");
                }
                ui.separator();
                egui::ScrollArea::horizontal()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let widths = state.widths;
                        let width = widths.iter().sum::<f32>()
                            + ui.spacing().item_spacing.x * (COLUMNS.len() - 1) as f32;
                        ui.set_min_width(width);
                        ui.horizontal(|ui| {
                            for (column, (label, _)) in COLUMNS.into_iter().enumerate() {
                                let rect = cell(ui, column, widths[column], |ui| {
                                    if column == 0 {
                                        let mut all =
                                            !ids.is_empty() && state.selected.len() == ids.len();
                                        if ui
                                            .checkbox(&mut all, "")
                                            .on_hover_text("Выделить все строки")
                                            .changed()
                                        {
                                            state.selected =
                                                if all { ids.clone() } else { BTreeSet::new() };
                                        }
                                    }
                                    if column >= 9 {
                                        ui.add(egui::Label::new(label).truncate());
                                        return;
                                    }
                                    let descending = state
                                        .sort
                                        .filter(|(index, _)| *index == column)
                                        .map(|(_, descending)| descending);
                                    if sort_header(ui, label, descending) {
                                        state.sort = Some((column, descending == Some(false)));
                                    }
                                });
                                if let Some(width) = resized_width(ui, column, rect) {
                                    state.widths[column] = width;
                                }
                            }
                        });
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
                                for index in range {
                                    let row = &rows[index];
                                    ui.push_id(row.id, |ui| {
                                        let r = egui::Rect::from_min_size(
                                            ui.next_widget_position(),
                                            egui::vec2(width, ROW_HEIGHT),
                                        );
                                        if state.selected.contains(&row.id) {
                                            ui.painter().rect_filled(
                                                r,
                                                2.,
                                                ui.visuals().selection.bg_fill.gamma_multiply(0.32),
                                            );
                                        } else if index % 2 != 0 {
                                            ui.painter().rect_filled(
                                                r,
                                                0.,
                                                ui.visuals().faint_bg_color,
                                            );
                                        }
                                        self.load_table_row(
                                            ui,
                                            row,
                                            &rows,
                                            index,
                                            &widths,
                                            &mut state,
                                            &mut actions,
                                        );
                                    });
                                }
                            });
                    });
            });
        if let Some((id, name)) = state.name.take() {
            let widget = egui::Id::new(("load_table_name", id));
            if open && ctx.memory(|m| m.has_focus(widget)) {
                state.name = Some((id, name));
            } else {
                actions.push(Action::Edit(id, Change::Name(name), widget));
            }
        }
        state.open = open;
        for action in actions {
            match action {
                Action::Reveal(id) => self.select_load_tree(vec![id]),
                Action::Delete(id) => {
                    self.select_load_tree(vec![id]);
                    if self.is_selected(id) {
                        self.remove();
                    }
                    state.selected.remove(&id);
                }
                Action::Edit(id, change, widget) => {
                    let items = edited_rows(&rows, &state.selected, id, &change);
                    self.property_apply(&items, change, widget);
                }
            }
        }
        self.load_table = state;
    }

    fn sort_load_table(&self, rows: &mut [Row], sort: Option<(usize, bool)>) {
        let Some((column, descending)) = sort else {
            return;
        };
        rows.sort_by(|a, b| {
            let order = match column {
                0 => a.color.cmp(&b.color),
                1 => a.name.cmp(&b.name),
                2 => self
                    .building
                    .floor(a.floor)
                    .elevation_mm
                    .total_cmp(&self.building.floor(b.floor).elevation_mm),
                3 => a.type_name().cmp(b.type_name()),
                4 => a.magnitude.total_cmp(&b.magnitude),
                5 => a.direction.index().cmp(&b.direction.index()),
                6 => a.case.cmp(&b.case),
                7 => (a.magnitude * a.factor).total_cmp(&(b.magnitude * b.factor)),
                8 => a.mesh.cmp(&b.mesh),
                _ => std::cmp::Ordering::Equal,
            };
            (if descending { order.reverse() } else { order }).then_with(|| a.id.cmp(&b.id))
        });
    }

    fn load_table_row(
        &self,
        ui: &mut egui::Ui,
        row: &Row,
        rows: &[Row],
        index: usize,
        widths: &[f32; COLUMNS.len()],
        state: &mut State,
        actions: &mut Vec<Action>,
    ) {
        let updatable = row.editable && row.kind != Kind::LoadHole;
        ui.horizontal(|ui| {
            cell(ui, 0, widths[0], |ui| {
                let mut selected = state.selected.contains(&row.id);
                if ui
                    .checkbox(&mut selected, "")
                    .on_hover_text("Выделить строку · Shift для диапазона")
                    .changed()
                {
                    let anchor = state
                        .anchor
                        .and_then(|id| rows.iter().position(|r| r.id == id));
                    if let Some(first) = anchor.filter(|_| ui.input(|i| i.modifiers.shift)) {
                        state.selected.extend(
                            rows[first.min(index)..=first.max(index)]
                                .iter()
                                .map(|r| r.id),
                        );
                    } else if selected {
                        state.selected.insert(row.id);
                    } else {
                        state.selected.remove(&row.id);
                    }
                    state.anchor = Some(row.id);
                }
                if row.kind == Kind::LoadHole {
                    ui.label("—");
                    return;
                }
                let mut color = row.color;
                let response = ui
                    .add_enabled_ui(updatable, |ui| ui.color_edit_button_srgb(&mut color))
                    .inner
                    .on_hover_text(if row.custom_color {
                        "Индивидуальный цвет · ПКМ для сброса"
                    } else {
                        "Цвет по умолчанию · нажмите для изменения"
                    });
                if response.changed() {
                    actions.push(Action::Edit(
                        row.id,
                        Change::LoadColor(Some(color)),
                        response.id,
                    ));
                }
                response.context_menu(|ui| {
                    if ui.button("Цвет по умолчанию").clicked() {
                        actions.push(Action::Edit(row.id, Change::LoadColor(None), response.id));
                        ui.close_menu();
                    }
                });
            });
            cell(ui, 1, widths[1], |ui| {
                let widget = row.name_id();
                let mut name = state
                    .name
                    .as_ref()
                    .filter(|(id, _)| *id == row.id)
                    .map_or_else(|| row.name.clone(), |(_, name)| name.clone());
                let r = ui.add_enabled(
                    row.editable,
                    egui::TextEdit::singleline(&mut name)
                        .id(widget)
                        .desired_width((ui.available_width() - 8.).max(12.))
                        .char_limit(256),
                );
                if r.changed() {
                    if let Some((id, old)) = state.name.replace((row.id, name)) {
                        if id != row.id {
                            actions.push(Action::Edit(
                                id,
                                Change::Name(old),
                                egui::Id::new(("load_table_name", id)),
                            ));
                        }
                    }
                }
                if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    r.surrender_focus();
                }
                r.on_hover_text(&row.name);
            });
            cell(ui, 2, widths[2], |ui| {
                if !self.building.enabled {
                    ui.label("—");
                    return;
                }
                let mut floor = row.floor;
                let response = ui
                    .add_enabled_ui(updatable, |ui| {
                        egui::ComboBox::from_id_salt("floor")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(&self.building.floor(floor).name)
                            .show_ui(ui, |ui| {
                                for f in &self.building.floors {
                                    ui.selectable_value(&mut floor, f.id, &f.name);
                                }
                            })
                            .response
                    })
                    .inner;
                if floor != row.floor {
                    actions.push(Action::Edit(row.id, Change::Floor(floor), response.id));
                }
            });
            cell(ui, 3, widths[3], |ui| {
                ui.add(egui::Label::new(row.type_name()).truncate());
            });
            cell(ui, 4, widths[4], |ui| {
                if row.kind == Kind::LoadHole {
                    ui.label("—");
                    return;
                }
                let mut value = row.magnitude;
                let units = self.load_units;
                let dim = if row.moment {
                    3
                } else {
                    row.kind.load_dimension()
                };
                let response = ui
                    .add_enabled(
                        updatable,
                        egui::DragValue::new(&mut value)
                            .speed(0.1)
                            .update_while_editing(false)
                            .suffix(format!(" {}", units.intensity_label(dim))),
                    )
                    .on_hover_text(format!(
                        "Значение с коэффициентом · {} {}",
                        self.display_text.number(row.magnitude * row.factor),
                        units.intensity_label(dim)
                    ));
                if response.changed() {
                    actions.push(Action::Edit(
                        row.id,
                        Change::LoadMagnitude(Magnitude { value, units }),
                        response.id,
                    ));
                }
            });
            cell(ui, 5, widths[5], |ui| {
                if row.kind == Kind::LoadHole {
                    ui.label("—");
                    return;
                }
                let mut direction = row.direction;
                let response = ui
                    .add_enabled_ui(updatable, |ui| {
                        egui::ComboBox::from_id_salt("direction")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(direction.label(row.moment))
                            .show_ui(ui, |ui| {
                                for axis in [
                                    Direction::X,
                                    Direction::Y,
                                    Direction::Z,
                                    Direction::NormalXoy,
                                ] {
                                    if axis != Direction::NormalXoy || row.kind == Kind::LoadLine {
                                        ui.selectable_value(
                                            &mut direction,
                                            axis,
                                            axis.label(row.moment),
                                        );
                                    }
                                }
                            })
                            .response
                    })
                    .inner;
                if direction != row.direction {
                    actions.push(Action::Edit(
                        row.id,
                        Change::LoadDirection(direction),
                        response.id,
                    ));
                }
            });
            cell(ui, 6, widths[6], |ui| {
                let mut case = row.case;
                let name = self
                    .load_cases
                    .iter()
                    .find(|c| c.id == case)
                    .map_or_else(|| format!("№{case}"), |c| c.display_name());
                let response = ui
                    .add_enabled_ui(updatable, |ui| {
                        egui::ComboBox::from_id_salt("case")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(&name)
                            .show_ui(ui, |ui| {
                                for c in &self.load_cases {
                                    ui.selectable_value(&mut case, c.id, c.display_name());
                                }
                            })
                            .response
                    })
                    .inner
                    .on_hover_text(name);
                if case != row.case {
                    actions.push(Action::Edit(row.id, Change::LoadCase(case), response.id));
                }
            });
            cell(ui, 7, widths[7], |ui| {
                if row.kind == Kind::LoadHole {
                    ui.label("—");
                } else {
                    ui.label(self.display_text.number(row.magnitude * row.factor))
                        .on_hover_text(format!("Коэффициент {:.4}", row.factor));
                }
            });
            cell(ui, 8, widths[8], |ui| {
                let mut mesh = row.mesh;
                let response = ui
                    .add_enabled(updatable, egui::Checkbox::without_text(&mut mesh))
                    .on_hover_text(crate::plan_trace::loads::MESH_CONSTRAINT_HELP);
                if response.changed() {
                    actions.push(Action::Edit(
                        row.id,
                        Change::LoadMeshConstraint(mesh),
                        response.id,
                    ));
                }
            });
            cell(ui, 9, widths[9], |ui| {
                if ui
                    .add_enabled(row.removable, egui::Button::new("×"))
                    .on_hover_text("Удалить нагрузку")
                    .clicked()
                {
                    actions.push(Action::Delete(row.id));
                }
            });
            cell(ui, 10, widths[10], |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(31., 20.), egui::Sense::click());
                let style = ui.style().interact(&response);
                ui.painter().rect_filled(rect, 3., style.bg_fill);
                ui.painter().arrow(
                    rect.center() - egui::vec2(8., 0.),
                    egui::vec2(16., 0.),
                    egui::Stroke::new(1.6_f32, style.fg_stroke.color),
                );
                if response.on_hover_text("Выделить на схеме").clicked() {
                    actions.push(Action::Reveal(row.id));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        mut draw: impl FnMut(&mut egui::Ui),
    ) -> egui::FullOutput {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(760., 360.))),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, &mut draw);
            },
        )
    }

    #[test]
    fn dragging_case_header_resizes_first_column_without_editing_cases() {
        let mut app = App::default();
        let case = serde_json::to_value(&app.load_cases[0]).unwrap();
        let ctx = egui::Context::default();
        let mut id = egui::Id::NULL;
        let mut draw = |ui: &mut egui::Ui| {
            id = ui.make_persistent_id("load_case_widths");
            app.load_case_table(ui, 190., 150., true);
        };
        let output = frame(&ctx, vec![], &mut draw);
        let handle = output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                egui::Shape::LineSegment { points: [a, b], .. }
                    if a.x == b.x && ((b.y - a.y) - (ROW_HEIGHT - 8.)).abs() < 0.01 =>
                {
                    Some(a.lerp(*b, 0.5))
                }
                _ => None,
            })
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .expect("first column divider");
        let click = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &ctx,
            vec![egui::Event::PointerMoved(handle), click(handle, true)],
            &mut draw,
        );
        let end = handle + egui::vec2(72., 0.);
        frame(&ctx, vec![egui::Event::PointerMoved(end)], &mut draw);
        frame(&ctx, vec![click(end, false)], draw);
        let widths = ctx
            .data(|data| data.get_temp::<[Option<f32>; CASE_HEADERS.len()]>(id))
            .unwrap();
        assert!((widths[0].unwrap() - 262.).abs() < 0.1, "{widths:?}");
        assert!(widths[1..].iter().all(Option::is_none));
        assert_eq!(serde_json::to_value(&app.load_cases[0]).unwrap(), case);
    }

    #[test]
    fn sort_indicator_draws_opposite_arrowheads_without_text_glyphs() {
        for descending in [false, true] {
            let ctx = egui::Context::default();
            let output = frame(&ctx, vec![], |ui| {
                ui.horizontal(|ui| {
                    cell(ui, 0, 54., |ui| {
                        sort_header(ui, "Интенсивность", Some(descending));
                    });
                });
            });
            let (clip, points) = output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    egui::Shape::Path(path) if path.points.len() == 3 => {
                        Some((item.clip_rect, &path.points))
                    }
                    _ => None,
                })
                .expect("drawn arrowhead");
            assert!(
                points.iter().all(|p| clip.contains(*p)),
                "{points:?} vs {clip:?}"
            );
            assert_eq!(points[1].y > points[0].y, descending);
            assert_eq!(points[1].y > points[2].y, descending);
        }
    }

    #[test]
    fn custom_load_filters_preserve_rules_and_enabled_state_when_project_reopens() {
        let mut app = App::new_project();
        app.load_units = ForceUnits::TonForce;
        app.gravity = 10.;
        for (i, (name, value)) in [("Ветер X", 0.9), ("ВЕТЕР Y", 1.5), ("Снег", 5.)]
            .into_iter()
            .enumerate()
        {
            app.begin_with_moment(Kind::LoadPoint, false);
            app.sketch_click([100. + i as f64 * 500., 500.], false);
            let load = app.contours.last_mut().unwrap().load.as_mut().unwrap();
            load.name = name.into();
            load.magnitude = Magnitude {
                units: ForceUnits::TonForce,
                value,
            };
        }
        let cases = BTreeMap::from([(app.active_load, 2.)]);
        app.load_table.filters = vec![
            Filter {
                enabled: true,
                rule: Rule::Name(" вЕтЕр ".into()),
            },
            Filter {
                enabled: true,
                rule: Rule::Intensity {
                    weighted: true,
                    at_least: true,
                    limit: Magnitude {
                        units: ForceUnits::KiloNewton,
                        value: 20.,
                    },
                },
            },
            Filter {
                enabled: false,
                rule: Rule::Direction(Direction::X),
            },
        ];
        let expected = [app.contours[1].id];
        let matched = |app: &App| {
            let mut rows = app.load_table_rows(&cases);
            app.load_table
                .filter_rows(&mut rows, app.load_units, app.gravity);
            rows.into_iter().map(|r| r.id).collect::<Vec<_>>()
        };
        assert_eq!(matched(&app), expected);
        let contents = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&contents).unwrap(),
                PathBuf::from("load-filters.slab.zip"),
            )
            .unwrap();
        assert_eq!(restored.load_table.filters, app.load_table.filters);
        assert_eq!(matched(&restored), expected);
        restored.load_units = ForceUnits::KiloNewton;
        assert_eq!(matched(&restored), expected);
        restored.load_table.filters[1].enabled = false;
        assert_eq!(matched(&restored), [app.contours[0].id, app.contours[1].id]);
        restored.load_table.filters[2].enabled = true;
        assert!(matched(&restored).is_empty());
    }

    #[test]
    fn load_table_filters_and_batch_changes_apply_to_the_visible_selected_rows() {
        let mut app = App::default();
        for (index, direction) in [Direction::Z, Direction::X, Direction::Y]
            .into_iter()
            .enumerate()
        {
            app.begin_with_moment(Kind::LoadPoint, index == 2);
            app.sketch_click([index as f64 * 500., 500.], false);
            app.contours
                .last_mut()
                .unwrap()
                .load
                .as_mut()
                .unwrap()
                .direction = direction;
        }
        let case = app.active_load;
        let source = app.contours.clone();
        let mut rows = app.load_table_rows(&BTreeMap::from([(case, 2.)]));
        assert_eq!(rows.len(), 3);
        let mut state = State::default();
        state.axes[2] = false;
        state.kinds[3] = false;
        assert_eq!(
            rows.iter()
                .filter(|row| row.shown(&state))
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            [source[1].id]
        );
        app.sort_load_table(&mut rows, Some((5, false)));
        assert_eq!(
            rows.iter()
                .map(|row| row.direction.index())
                .collect::<Vec<_>>(),
            [0, 1, 2]
        );
        let selected = BTreeSet::from([source[0].id, source[2].id]);
        let change = Change::LoadMagnitude(Magnitude {
            value: 7.5,
            units: app.load_units,
        });
        let items = edited_rows(&rows, &selected, source[0].id, &change);
        app.property_apply(&items, change, egui::Id::new("test-load-intensity"));
        assert_eq!(app.contours[0].load.as_ref().unwrap().magnitude.value, 7.5);
        assert_eq!(app.contours[2].load.as_ref().unwrap().magnitude.value, 7.5);
        assert_eq!(app.contours[1], source[1]);
        app.undo();
        assert_eq!(app.contours, source);

        let color = [31, 184, 113];
        let change = Change::LoadColor(Some(color));
        let items = edited_rows(&rows, &selected, source[0].id, &change);
        app.property_apply(&items, change, egui::Id::new("test-load-color"));
        for &index in &[0, 2] {
            let c = &app.contours[index];
            assert_eq!(c.placement.load_color, Some(color));
            assert_eq!(app.source_ink(c), Color32::from_rgb(31, 184, 113));
            assert_eq!(c.load, source[index].load);
            assert!(c.placement.same_mesh_geometry(&source[index].placement));
            let data = serde_json::to_vec(c).unwrap();
            let restored: Contour = serde_json::from_slice(&data).unwrap();
            assert_eq!(restored.placement.load_color, Some(color));
        }
        assert_eq!(app.contours[1], source[1]);
        app.undo();
        assert_eq!(app.contours, source);
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Area,
    Line,
    Point,
    Moment,
    Opening,
    Wind,
    Table,
    Cases,
    Combinations,
}

fn ribbon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    enabled: bool,
    selected: bool,
) -> bool {
    let width = ui
        .painter()
        .layout_no_wrap(
            label.to_owned(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + 8.;
    ui.allocate_ui_with_layout(
        egui::vec2(width.max(44.), 64.),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            let response = ui
                .add_enabled_ui(enabled, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(44., 40.), egui::Sense::click());
                    let style = ui.style().interact_selectable(&response, selected);
                    let painter = ui.painter();
                    painter.rect_filled(rect, 4., style.bg_fill);
                    let p = |x, y| rect.min + egui::vec2(x, y);
                    let ink = if enabled {
                        Color32::from_rgb(102, 197, 235)
                    } else {
                        style.fg_stroke.color
                    };
                    let stroke = egui::Stroke::new(1.8_f32, ink);
                    match icon {
                        Icon::Area | Icon::Opening => {
                            let path = vec![p(7., 29.), p(16., 17.), p(37., 17.), p(29., 29.)];
                            painter.add(egui::Shape::convex_polygon(
                                path,
                                ink.gamma_multiply(0.18),
                                stroke,
                            ));
                            if matches!(icon, Icon::Area) {
                                for (x, y) in [(13., 24.), (23., 24.), (30., 21.)] {
                                    painter.arrow(p(x, y - 15.), egui::vec2(0., 13.), stroke);
                                }
                            } else {
                                painter.add(egui::Shape::closed_line(
                                    vec![p(17., 25.), p(21., 20.), p(29., 20.), p(25., 25.)],
                                    egui::Stroke::new(2_f32, Color32::LIGHT_RED),
                                ));
                            }
                        }
                        Icon::Line | Icon::Point => {
                            if matches!(icon, Icon::Line) {
                                painter.line_segment([p(8., 30.), p(36., 30.)], stroke);
                                for x in [8., 22., 36.] {
                                    painter.arrow(p(x, 9.), egui::vec2(0., 19.), stroke);
                                }
                            } else {
                                painter.arrow(p(22., 7.), egui::vec2(0., 21.), stroke);
                                painter.circle_stroke(p(22., 31.), 3.5, stroke);
                            }
                        }
                        Icon::Moment => {
                            let points: Vec<_> = (0..=18)
                                .map(|i| {
                                    let t = 0.25 + i as f32 * 0.28;
                                    p(22. + 10.5 * t.cos(), 21. + 10.5 * t.sin())
                                })
                                .collect();
                            let last = *points.last().unwrap();
                            let tangent = (last - points[points.len() - 2]).normalized();
                            let across = egui::vec2(-tangent.y, tangent.x);
                            let tip = last + tangent * 4.;
                            let base = tip - tangent * 8.;
                            painter.add(egui::Shape::line(points, stroke));
                            painter.add(egui::Shape::convex_polygon(
                                vec![tip, base + across * 4.5, base - across * 4.5],
                                ink,
                                egui::Stroke::NONE,
                            ));
                            painter.circle_filled(p(22., 21.), 2., ink);
                        }
                        Icon::Wind => {
                            for (y, x) in [(12., 32.), (20., 37.), (28., 28.)] {
                                painter.arrow(p(7., y), egui::vec2(x - 7., 0.), stroke);
                            }
                        }
                        Icon::Table => {
                            painter.rect_stroke(
                                egui::Rect::from_min_max(p(8., 9.), p(36., 31.)),
                                2.,
                                stroke,
                                egui::StrokeKind::Inside,
                            );
                            for y in [16., 23.] {
                                painter.line_segment([p(8., y), p(36., y)], stroke);
                            }
                            for x in [18., 27.] {
                                painter.line_segment([p(x, 9.), p(x, 31.)], stroke);
                            }
                        }
                        Icon::Cases | Icon::Combinations => {
                            let layered = matches!(icon, Icon::Combinations);
                            let (left, right) = if layered {
                                painter.line_segment([p(12., 5.), p(35., 5.)], stroke);
                                painter.line_segment([p(35., 5.), p(35., 26.)], stroke);
                                (8., 30.)
                            } else {
                                (9., 35.)
                            };
                            painter.rect_stroke(
                                egui::Rect::from_min_max(p(left, 10.), p(right, 32.)),
                                2.,
                                stroke,
                                egui::StrokeKind::Inside,
                            );
                            for y in [16., 22., 28.] {
                                if layered {
                                    painter
                                        .line_segment([p(left + 4., y), p(right - 4., y)], stroke);
                                } else {
                                    painter.circle_filled(p(left + 5., y), 1.3, ink);
                                    painter
                                        .line_segment([p(left + 9., y), p(right - 4., y)], stroke);
                                }
                            }
                        }
                    }
                    response
                })
                .inner;
            ui.label(label);
            response.on_hover_text(label).clicked()
        },
    )
    .inner
}
