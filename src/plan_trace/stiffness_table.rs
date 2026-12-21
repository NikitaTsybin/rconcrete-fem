use super::*;
use crate::plan_trace::{
    loads::{ForceUnits, Magnitude},
    reinforcement::CONCRETE,
    stiffness::DatabaseConcrete,
};
use load_table::{cell, resized_width, reveal_button, sort_header, ROW_HEIGHT};
use object_properties::{Change, Item};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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
            Self::Plates => "Пластины",
            Self::Bars => "Сечения стержней",
        }
    }
    fn fields(self) -> &'static [Field] {
        use Field::*;
        match self {
            Self::Materials => &[Color, Name, Modulus, Nu, Weight, Count],
            Self::Concrete => &[Color, Name, Class, Factor, Modulus, Nu, Weight, Count],
            Self::Plates => &[Color, Object, Name, Floor, Thickness, Material],
            Self::Bars => &[Color, Name, Type, Width, Height, Count],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Field {
    Color,
    Object,
    Name,
    Floor,
    Thickness,
    Material,
    Class,
    Factor,
    Modulus,
    Nu,
    Weight,
    Type,
    Width,
    Height,
    Count,
}

impl Field {
    fn label(self, units: ForceUnits) -> &'static str {
        use Field::*;
        match self {
            Color => "Цвет",
            Object => "Объект",
            Name => "Наименование",
            Floor => "Этаж",
            Thickness => "Толщина, мм",
            Material => "Материал",
            Class => "Класс бетона",
            Factor => "kE",
            Modulus => "E, МПа",
            Nu => "ν",
            Weight => match units {
                ForceUnits::TonForce => "ρ, тс/м³",
                ForceUnits::KiloNewton => "ρ, кН/м³",
            },
            Type => "Тип",
            Width => "Ширина, мм",
            Height => "Высота, мм",
            Count => "Объектов",
        }
    }
    fn width(self) -> f32 {
        use Field::*;
        match self {
            Color => 88.,
            Name => 185.,
            Object => 118.,
            Floor => 118.,
            Material => 156.,
            Nu | Factor => 66.,
            Weight | Class | Thickness | Width | Height => 112.,
            _ => 94.,
        }
    }
    fn editable(self, tab: Tab) -> bool {
        use Field::*;
        !matches!(self, Object | Type | Count)
            && !(tab == Tab::Concrete && matches!(self, Modulus | Nu))
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Filter {
    tab: Tab,
    field: Field,
    enabled: bool,
    rule: Rule,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Rule {
    Contains(String),
    Choice(u64),
    Color([u8; 3]),
    Number {
        comparison: Comparison,
        value: f64,
        units: ForceUnits,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
enum Comparison {
    Equal,
    Min,
    Max,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    tab: Tab,
    alternative: bool,
    pub(super) filters: Vec<Filter>,
    pages: [Page; 4],
}

#[derive(Default)]
struct Page {
    query: String,
    selected: BTreeSet<u64>,
    anchor: Option<u64>,
    sort: Option<(usize, bool)>,
    widths: Vec<f32>,
    draft: Option<(u64, String)>,
}

impl Page {
    fn select_row(&mut self, ui: &mut egui::Ui, rows: &[Row], index: usize) {
        let id = rows[index].id;
        let mut selected = self.selected.contains(&id);
        if ui
            .checkbox(&mut selected, "")
            .on_hover_text("Выделить строку · Shift для диапазона")
            .changed()
        {
            let anchor = self
                .anchor
                .and_then(|a| rows.iter().position(|r| r.id == a));
            if let Some(first) = anchor.filter(|_| ui.input(|i| i.modifiers.shift)) {
                self.selected.extend(
                    rows[first.min(index)..=first.max(index)]
                        .iter()
                        .map(|r| r.id),
                );
            } else if selected {
                self.selected.insert(id);
            } else {
                self.selected.remove(&id);
            }
            self.anchor = Some(id);
        }
    }

    fn targets(&self, id: u64) -> Vec<u64> {
        if self.selected.contains(&id) {
            self.selected.iter().copied().collect()
        } else {
            vec![id]
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Text(String),
    Choice(u64, String),
    Color([u8; 3]),
    Number(f64),
}
struct Row {
    id: u64,
    values: Vec<Value>,
}
impl Value {
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.total_cmp(b),
            (Self::Color(a), Self::Color(b)) => a.cmp(b),
            (Self::Text(a), Self::Text(b)) | (Self::Choice(_, a), Self::Choice(_, b)) => a.cmp(b),
            _ => std::cmp::Ordering::Equal,
        }
    }
    fn contains(&self, text: &str) -> bool {
        match self {
            Self::Number(n) => n.to_string().contains(&text.replace(',', ".")),
            Self::Text(s) | Self::Choice(_, s) => s.to_lowercase().contains(text),
            Self::Color(_) => false,
        }
    }
}

impl Filter {
    fn matches(&self, row: &Row, units: ForceUnits, gravity: f64) -> bool {
        let Some(index) = self.tab.fields().iter().position(|f| *f == self.field) else {
            return true;
        };
        match (&self.rule, &row.values[index]) {
            (Rule::Contains(s), v) => v.contains(&s.trim().to_lowercase()),
            (Rule::Choice(a), Value::Choice(b, _)) => a == b,
            (Rule::Color(a), Value::Color(b)) => a == b,
            (
                Rule::Number {
                    comparison,
                    value,
                    units: source,
                },
                Value::Number(n),
            ) => {
                let target = if self.field == Field::Weight {
                    Magnitude {
                        value: *value,
                        units: *source,
                    }
                    .in_units(units, gravity)
                } else {
                    *value
                };
                let equal = (n - target).abs() <= 1e-9 * target.abs().max(1.);
                equal
                    || match comparison {
                        Comparison::Equal => false,
                        Comparison::Min => *n > target,
                        Comparison::Max => *n < target,
                    }
            }
            _ => false,
        }
    }
}

fn prepare_rows(
    rows: &mut Vec<Row>,
    tab: Tab,
    page: &Page,
    filters: &[Filter],
    units: ForceUnits,
    gravity: f64,
) {
    let query = page.query.trim().to_lowercase();
    rows.retain(|row| {
        (query.is_empty() || row.values.iter().any(|v| v.contains(&query)))
            && filters
                .iter()
                .filter(|f| f.tab == tab && f.enabled)
                .all(|f| f.matches(row, units, gravity))
    });
    if let Some((i, desc)) = page.sort {
        rows.sort_by(|a, b| {
            let order = if tab.fields()[i] == Field::Class {
                let class = |r: &Row| {
                    if let Value::Choice(key, _) = r.values[i] {
                        key
                    } else {
                        0
                    }
                };
                class(a).cmp(&class(b))
            } else if tab.fields()[i] == Field::Object {
                a.id.cmp(&b.id)
            } else {
                a.values[i].compare(&b.values[i])
            };
            (if desc { order.reverse() } else { order }).then(a.id.cmp(&b.id))
        });
    } else {
        rows.sort_by_key(|r| r.id);
    }
}

enum Action {
    Edit(u64, Field, Value, egui::Id),
    Remove(u64),
    Reveal(u64),
}

impl App {
    fn stiffness_rows(&self, tab: Tab, alternate: bool) -> Vec<Row> {
        use Value::*;
        let lib = &self.stiffnesses;
        let mut counts = BTreeMap::<u64, usize>::new();
        if tab != Tab::Plates {
            for c in &self.contours {
                let assignment = match tab {
                    Tab::Bars if matches!(c.kind, Kind::Beam | Kind::Column) => {
                        lib.assignments.get(&c.id).copied()
                    }
                    Tab::Materials | Tab::Concrete
                        if matches!(
                            c.kind,
                            Kind::Beam | Kind::Column | Kind::Support | Kind::Slab
                        ) =>
                    {
                        lib.material_id(c.id)
                    }
                    _ => None,
                };
                if let Some(id) = assignment {
                    *counts.entry(id).or_default() += 1;
                }
            }
        }
        let count = |id| Number(counts.get(&id).copied().unwrap_or(0) as f64);
        match tab {
            Tab::Materials | Tab::Concrete => lib
                .elastic
                .iter()
                .filter_map(|(&id, m)| {
                    if (tab == Tab::Concrete) != m.concrete.is_some() {
                        return None;
                    }
                    let mut values = vec![
                        Color(
                            lib.material_colors
                                .get(&id)
                                .copied()
                                .unwrap_or_else(|| drawing_flags::material_color_default(id)),
                        ),
                        Text(m.name.clone()),
                    ];
                    if let Some(c) = m.concrete {
                        values.push(Choice(
                            c.class as u64,
                            CONCRETE[c.class.min(CONCRETE.len() - 1)].0.into(),
                        ));
                        values.push(Number(if alternate {
                            c.alternative_factor
                        } else {
                            c.factor
                        }));
                    }
                    let v = m.resolve(alternate);
                    values.extend([
                        Number(v.e_mpa),
                        Number(v.nu),
                        Number(v.rho.in_units(self.load_units, self.gravity)),
                        count(id),
                    ]);
                    Some(Row { id, values })
                })
                .collect(),
            Tab::Bars => lib
                .entries
                .iter()
                .filter(|(_, e)| !e.family.is_plate())
                .map(|(&id, e)| Row {
                    id,
                    values: vec![
                        Color(
                            lib.colors
                                .get(&id)
                                .copied()
                                .unwrap_or_else(|| e.family.default_color()),
                        ),
                        Text(e.name.clone()),
                        Choice(
                            u64::from(e.family == crate::plan_trace::stiffness::Family::Column),
                            e.family.label().into(),
                        ),
                        Number(e.width_mm),
                        Number(e.material.thickness_mm),
                        count(id),
                    ],
                })
                .collect(),
            Tab::Plates => self
                .contours
                .iter()
                .filter(|c| matches!(c.kind, Kind::Slab | Kind::Support))
                .filter_map(|c| {
                    let id = c.id;
                    let h = *lib.plate_thickness_mm.get(&id)?;
                    let floor = self.building.owner(id);
                    let mat = lib.material_id(id).unwrap_or_default();
                    Some(Row {
                        id,
                        values: vec![
                            Color(
                                lib.thickness_colors
                                    .get(&h.to_string())
                                    .copied()
                                    .unwrap_or_else(|| {
                                        object_properties::family(c.kind).unwrap().default_color()
                                    }),
                            ),
                            Text(format!("{} {}", c.kind.label(), id)),
                            Text(c.name.clone()),
                            Choice(floor, self.building.floor(floor).name.clone()),
                            Number(h),
                            Choice(
                                mat,
                                lib.elastic
                                    .get(&mat)
                                    .map_or_else(String::new, |m| m.name.clone()),
                            ),
                        ],
                    })
                })
                .collect(),
        }
    }

    fn stiffness_choices(&self, field: Field) -> Vec<(u64, String)> {
        match field {
            Field::Floor => self
                .building
                .floors
                .iter()
                .map(|f| (f.id, f.name.clone()))
                .collect(),
            Field::Material => self
                .stiffnesses
                .elastic
                .iter()
                .map(|(&id, m)| (id, m.name.clone()))
                .collect(),
            Field::Class => CONCRETE
                .iter()
                .enumerate()
                .map(|(i, c)| (i as u64, c.0.to_owned()))
                .collect(),
            Field::Type => vec![(0, "Балка".into()), (1, "Колонна".into())],
            _ => vec![],
        }
    }

    fn stiffness_filters(
        &self,
        ui: &mut egui::Ui,
        tab: Tab,
        rows: &[Row],
        page: &mut Page,
        filters: &mut Vec<Filter>,
    ) {
        let units = self.load_units;
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut page.query)
                    .hint_text("Поиск по таблице")
                    .desired_width(200.),
            );
            ui.menu_button("+ Фильтр", |ui| {
                for (i, &field) in tab.fields().iter().enumerate() {
                    if ui.button(field.label(units)).clicked() {
                        let value = rows.first().map(|r| &r.values[i]);
                        let rule = match field {
                            Field::Name | Field::Object => Rule::Contains(String::new()),
                            Field::Floor => Rule::Choice(self.building.active),
                            Field::Color => Rule::Color(if let Some(Value::Color(c)) = value {
                                *c
                            } else {
                                [0; 3]
                            }),
                            Field::Type | Field::Material | Field::Class => {
                                Rule::Choice(if let Some(Value::Choice(id, _)) = value {
                                    *id
                                } else {
                                    self.stiffness_choices(field).first().map_or(0, |v| v.0)
                                })
                            }
                            _ => Rule::Number {
                                comparison: Comparison::Equal,
                                value: if let Some(Value::Number(v)) = value {
                                    *v
                                } else {
                                    0.
                                },
                                units,
                            },
                        };
                        filters.push(Filter {
                            tab,
                            field,
                            enabled: true,
                            rule,
                        });
                        ui.close();
                    }
                }
            });
            if ui
                .button("Сбросить")
                .on_hover_text("Очистить поиск и выключить фильтры этой вкладки")
                .clicked()
            {
                page.query.clear();
                for f in filters.iter_mut().filter(|f| f.tab == tab) {
                    f.enabled = false;
                }
                page.selected.clear();
                page.anchor = None;
            }
        });
        if !filters.iter().any(|f| f.tab == tab) {
            return;
        }
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("filters")
            .max_height(126.)
            .show(ui, |ui| {
                for (i, f) in filters.iter_mut().enumerate().filter(|(_, f)| f.tab == tab) {
                    ui.push_id(i, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut f.enabled, f.field.label(units));
                            match &mut f.rule {
                                Rule::Contains(s) => {
                                    ui.add(
                                        egui::TextEdit::singleline(s)
                                            .desired_width(170.)
                                            .hint_text("Содержит"),
                                    );
                                }
                                Rule::Choice(id) => load_table::filter_value(
                                    ui,
                                    id,
                                    self.stiffness_choices(f.field),
                                    "Значение удалено",
                                ),
                                Rule::Color(c) => {
                                    ui.color_edit_button_srgb(c);
                                }
                                Rule::Number {
                                    comparison,
                                    value,
                                    units: stored,
                                } => {
                                    load_table::filter_value(
                                        ui,
                                        comparison,
                                        [
                                            (Comparison::Equal, "Равно".into()),
                                            (Comparison::Min, "Не меньше".into()),
                                            (Comparison::Max, "Не больше".into()),
                                        ],
                                        "",
                                    );
                                    let mut display = if f.field == Field::Weight {
                                        Magnitude {
                                            value: *value,
                                            units: *stored,
                                        }
                                        .in_units(units, self.gravity)
                                    } else {
                                        *value
                                    };
                                    if ui
                                        .add(
                                            mini_fem::numeric::drag(&mut display)
                                                .speed(
                                                    if matches!(
                                                        f.field,
                                                        Field::Nu | Field::Factor | Field::Weight
                                                    ) {
                                                        0.01
                                                    } else {
                                                        1.
                                                    },
                                                )
                                                .update_while_editing(false),
                                        )
                                        .changed()
                                    {
                                        *value = display;
                                        *stored = units;
                                    }
                                }
                            }
                            if ui
                                .small_button("×")
                                .on_hover_text("Удалить фильтр")
                                .clicked()
                            {
                                remove = Some(i);
                            }
                        });
                    });
                }
            });
        if let Some(i) = remove {
            filters.remove(i);
        }
    }

    fn stiffness_cell(
        &self,
        ui: &mut egui::Ui,
        tab: Tab,
        row: &Row,
        i: usize,
        page: &mut Page,
        actions: &mut Vec<Action>,
    ) {
        let field = tab.fields()[i];
        let id = row.id;
        let edit = |value, widget| Action::Edit(id, field, value, widget);
        match &row.values[i] {
            Value::Color(c) => {
                let mut v = *c;
                let response = ui.color_edit_button_srgb(&mut v);
                if response.changed() {
                    actions.push(edit(Value::Color(v), response.id));
                }
                if tab == Tab::Plates {
                    response.on_hover_text("Цвет всех пластин этой толщины");
                }
            }
            Value::Text(text) if field == Field::Name => {
                let mut value = page
                    .draft
                    .as_ref()
                    .filter(|(key, _)| *key == id)
                    .map_or_else(|| text.clone(), |(_, v)| v.clone());
                let widget = egui::Id::unique(("stiffness_name", tab.label(), id));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut value)
                        .id(widget)
                        .char_limit(256)
                        .desired_width((ui.available_width() - 8.).max(12.)),
                );
                if r.changed() {
                    if let Some((old, name)) = page.draft.replace((id, value)) {
                        if old != id {
                            actions.push(Action::Edit(
                                old,
                                field,
                                Value::Text(name),
                                egui::Id::unique(("stiffness_name", tab.label(), old)),
                            ));
                        }
                    }
                }
                if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    r.surrender_focus();
                }
                r.on_hover_text(text);
            }
            Value::Choice(key, text) if field != Field::Type => {
                let mut value = *key;
                let response = egui::ComboBox::from_id_salt(("value", id, i))
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(text)
                    .show_ui(ui, |ui| {
                        for (v, label) in self.stiffness_choices(field) {
                            ui.selectable_value(&mut value, v, label);
                        }
                    })
                    .response;
                if value != *key {
                    actions.push(edit(Value::Choice(value, String::new()), response.id));
                }
            }
            Value::Text(text) | Value::Choice(_, text) => {
                ui.add(egui::Label::new(text).truncate())
                    .on_hover_text(text);
            }
            Value::Number(n) if !field.editable(tab) => {
                ui.label(match field {
                    Field::Count => n.to_string(),
                    Field::Weight => format!("{n:.3}"),
                    _ => format!("{n:.2}"),
                });
            }
            Value::Number(n) => {
                let mut value = *n;
                let (range, speed) = match field {
                    Field::Thickness => (0.001..=f64::MAX, 1.),
                    Field::Width | Field::Height => (1. ..=10_000., 1.),
                    Field::Factor => (0.001..=10., 0.01),
                    Field::Modulus => (1. ..=1e6, 1.),
                    Field::Nu => (-0.99..=0.49, 0.01),
                    Field::Weight => (0. ..=1e6, 0.01),
                    _ => return,
                };
                let response = ui.add(
                    mini_fem::numeric::drag(&mut value)
                        .range(range)
                        .speed(speed)
                        .update_while_editing(false),
                );
                if response.changed() {
                    actions.push(edit(Value::Number(value), response.id));
                }
            }
        }
    }

    fn edit_stiffness_cell(
        &mut self,
        tab: Tab,
        alternate: bool,
        ids: &[u64],
        field: Field,
        value: Value,
        widget: egui::Id,
    ) {
        if ids.is_empty() || !field.editable(tab) {
            return;
        }
        if tab == Tab::Plates {
            let items = ids.iter().copied().map(Item::Contour).collect::<Vec<_>>();
            if !self.property_editable(&items) {
                self.status =
                    "Среди отмеченных объектов есть недоступные для редактирования".into();
                return;
            }
            let change = match (field, value) {
                (Field::Name, Value::Text(s)) => Change::Name(s),
                (Field::Floor, Value::Choice(id, _)) => Change::Floor(id),
                (Field::Thickness, Value::Number(v)) => Change::Thickness(v),
                (Field::Material, Value::Choice(id, _)) => Change::Material(id),
                (Field::Color, Value::Color(c)) => {
                    for id in ids {
                        if let Some(h) = self.stiffnesses.plate_thickness_mm.get(id) {
                            self.stiffnesses.thickness_colors.insert(h.to_string(), c);
                        }
                    }
                    return;
                }
                _ => return,
            };
            self.property_apply(&items, change, widget);
            return;
        }
        let lib = &mut self.stiffnesses;
        for &id in ids {
            if tab == Tab::Bars {
                let Some(e) = lib.entries.get_mut(&id) else {
                    continue;
                };
                match (field, &value) {
                    (Field::Color, Value::Color(c)) => {
                        lib.colors.insert(id, *c);
                    }
                    (Field::Name, Value::Text(s)) => e.name.clone_from(s),
                    (Field::Width, Value::Number(v)) => e.width_mm = *v,
                    (Field::Height, Value::Number(v)) => e.material.thickness_mm = *v,
                    _ => {}
                }
            } else {
                let Some(m) = lib.elastic.get_mut(&id) else {
                    continue;
                };
                let elastic = if alternate {
                    &mut m.alternative
                } else {
                    &mut m.primary
                };
                match (field, &value) {
                    (Field::Color, Value::Color(c)) => {
                        lib.material_colors.insert(id, *c);
                    }
                    (Field::Name, Value::Text(s)) => m.name.clone_from(s),
                    (Field::Modulus, Value::Number(v)) => elastic.e_mpa = *v,
                    (Field::Nu, Value::Number(v)) => elastic.nu = *v,
                    (Field::Weight, Value::Number(v)) => {
                        let weight = Magnitude {
                            value: *v,
                            units: self.load_units,
                        };
                        if let Some(c) = &mut m.concrete {
                            c.weight = weight;
                        } else {
                            elastic.rho = weight;
                        }
                    }
                    (Field::Class, Value::Choice(class, _)) => {
                        if let Some(c) = &mut m.concrete {
                            c.class = *class as usize;
                        }
                    }
                    (Field::Factor, Value::Number(v)) => {
                        if let Some(c) = &mut m.concrete {
                            if alternate {
                                c.alternative_factor = *v;
                            } else {
                                c.factor = *v;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn reveal_stiffness_row(&mut self, tab: Tab, id: u64) {
        use stiffness_ui::StiffnessFilter;
        match tab {
            Tab::Plates => self.select_contour_tree(vec![id]),
            Tab::Bars => self.select_stiffness_objects(StiffnessFilter::Section(id)),
            Tab::Materials | Tab::Concrete => {
                self.select_stiffness_objects(StiffnessFilter::Material(id))
            }
        }
    }

    pub(super) fn stiffness_table_window(&mut self, ctx: &egui::Context) {
        if !self.stiffness_table.open {
            return;
        }
        let mut state = std::mem::take(&mut self.stiffness_table);
        let mut open = true;
        let editable = !self.input_locked
            && self.mesh_job.is_none()
            && self.analysis_job.is_none()
            && self.alternative_job.is_none();
        let previous = state.tab;
        egui::Window::new("Табличное редактирование")
            .id(egui::Id::unique("stiffness_table"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .collapsible(false)
            .default_size([980., 430.])
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for tab in [Tab::Materials, Tab::Concrete, Tab::Plates, Tab::Bars] {
                        ui.selectable_value(&mut state.tab, tab, tab.label());
                    }
                });
                ui.separator();
                ui.push_id(state.tab.label(), |ui| {
                    self.stiffness_grid(ui, &mut state, editable)
                });
            });
        if !open || previous != state.tab {
            let page = &mut state.pages[previous as usize];
            if let Some((id, name)) = page.draft.take().filter(|_| editable) {
                self.edit_stiffness_cell(
                    previous,
                    state.alternative,
                    &page.targets(id),
                    Field::Name,
                    Value::Text(name),
                    egui::Id::unique(("stiffness_name", previous.label(), id)),
                );
            }
        }
        state.open = open;
        self.stiffness_table = state;
        self.sync_stiffness_sources();
    }

    fn stiffness_grid(&mut self, ui: &mut egui::Ui, state: &mut State, editable: bool) {
        let tab = state.tab;
        let page = &mut state.pages[tab as usize];
        let mut unused = if tab == Tab::Bars {
            self.unused_section_ids()
        } else {
            BTreeSet::new()
        };
        ui.horizontal_wrapped(|ui| match tab {
            Tab::Materials | Tab::Concrete => {
                let concrete = tab == Tab::Concrete;
                if ui
                    .add_enabled(
                        editable,
                        egui::Button::new(if concrete {
                            "+ Бетон"
                        } else {
                            "+ Материал"
                        }),
                    )
                    .clicked()
                {
                    self.stiffnesses
                        .add_material(concrete.then(DatabaseConcrete::default));
                }
                if self.stiffnesses.alternative_enabled {
                    ui.selectable_value(&mut state.alternative, false, "Основные");
                    ui.selectable_value(&mut state.alternative, true, "Альтернативные");
                }
            }
            Tab::Bars => {
                if ui
                    .add_enabled(editable, egui::Button::new("+ Стержень"))
                    .clicked()
                {
                    unused.insert(self.stiffnesses.add_bar_section());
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
            }
            Tab::Plates => {}
        });
        let alternate = self.stiffnesses.alternative_enabled && state.alternative;
        let used = if matches!(tab, Tab::Materials | Tab::Concrete) {
            self.used_material_ids()
        } else {
            BTreeSet::new()
        };
        let mut rows = self.stiffness_rows(tab, alternate);
        self.stiffness_filters(ui, tab, &rows, page, &mut state.filters);
        prepare_rows(
            &mut rows,
            tab,
            page,
            &state.filters,
            self.load_units,
            self.gravity,
        );
        let ids = rows.iter().map(|r| r.id).collect::<BTreeSet<_>>();
        page.selected.retain(|id| ids.contains(id));
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "Строк {} · отмечено {}",
                rows.len(),
                page.selected.len()
            ));
            ui.weak("Правка отмеченной строки применяется ко всем отмеченным строкам");
        });
        let fields = tab.fields();
        let deletable = tab != Tab::Plates;
        if page.widths.is_empty() {
            page.widths.extend(fields.iter().map(|f| f.width()));
            if deletable {
                page.widths.push(70.);
            }
            page.widths.push(62.);
        }
        let widths = page.widths.clone();
        let mut actions = vec![];
        let header = |ui: &mut egui::Ui, page: &mut Page| {
            for (i, &w) in widths.iter().enumerate() {
                let rect = cell(ui, i, w, |ui| {
                    if i == 0 {
                        let mut all = !ids.is_empty() && ids.len() == page.selected.len();
                        if ui
                            .checkbox(&mut all, "")
                            .on_hover_text("Выделить все строки")
                            .changed()
                        {
                            page.selected = if all { ids.clone() } else { BTreeSet::new() };
                            page.anchor = None;
                        }
                    }
                    if let Some(field) = fields.get(i) {
                        let descending = page.sort.filter(|s| s.0 == i).map(|s| s.1);
                        if sort_header(ui, field.label(self.load_units), descending) {
                            page.sort = Some((i, descending == Some(false)));
                        }
                    } else {
                        ui.add(
                            egui::Label::new(if deletable && i == fields.len() {
                                "Удалить"
                            } else {
                                "Схема"
                            })
                            .truncate(),
                        );
                    }
                });
                if let Some(w) = resized_width(ui, i, rect) {
                    page.widths[i] = w;
                }
            }
        };
        let draw_row =
            |ui: &mut egui::Ui, index: usize, page: &mut Page, actions: &mut Vec<Action>| {
                let row = &rows[index];
                let id = row.id;
                let can_edit = editable
                    && (tab != Tab::Plates || self.property_editable(&[Item::Contour(id)]));
                ui.horizontal(|ui| {
                    for (i, &field) in fields.iter().enumerate() {
                        cell(ui, i, widths[i], |ui| {
                            if i == 0 {
                                page.select_row(ui, &rows, index);
                            }
                            ui.add_enabled_ui(
                                !field.editable(tab)
                                    || can_edit && (field != Field::Floor || self.building.enabled),
                                |ui| {
                                    self.stiffness_cell(ui, tab, row, i, page, actions);
                                },
                            );
                        });
                    }
                    if deletable {
                        let can_remove = if tab == Tab::Bars {
                            unused.contains(&id)
                        } else {
                            !used.contains(&id)
                        };
                        cell(ui, fields.len(), widths[fields.len()], |ui| {
                            if ui
                                .add_enabled(editable && can_remove, egui::Button::new("×"))
                                .on_hover_text("Удалить строку")
                                .on_disabled_hover_text(
                                    "Запись используется или редактирование заблокировано",
                                )
                                .clicked()
                            {
                                actions.push(Action::Remove(id));
                            }
                        });
                    }
                    let last = widths.len() - 1;
                    cell(ui, last, widths[last], |ui| {
                        if reveal_button(ui).clicked() {
                            actions.push(Action::Reveal(id));
                        }
                    });
                });
            };
        egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = widths.iter().sum::<f32>()
                    + ui.spacing().item_spacing.x * (widths.len() - 1) as f32;
                ui.set_min_width(width);
                ui.horizontal(|ui| header(ui, page));
                ui.separator();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
                        for index in range {
                            let row = &rows[index];
                            let id = row.id;
                            ui.push_id(id, |ui| {
                                let rect = Rect::from_min_size(
                                    ui.next_widget_position(),
                                    egui::vec2(width, ROW_HEIGHT),
                                );
                                if page.selected.contains(&id) {
                                    ui.painter().rect_filled(
                                        rect,
                                        2.,
                                        ui.visuals().selection.bg_fill.gamma_multiply(0.32),
                                    );
                                } else if index % 2 == 1 {
                                    ui.painter()
                                        .rect_filled(rect, 0., ui.visuals().faint_bg_color);
                                }
                                draw_row(ui, index, page, &mut actions);
                            });
                        }
                    });
            });
        if let Some((id, name)) = page.draft.take() {
            let widget = egui::Id::unique(("stiffness_name", tab.label(), id));
            if ui.memory(|m| m.has_focus(widget)) && ids.contains(&id) {
                page.draft = Some((id, name));
            } else {
                actions.push(Action::Edit(id, Field::Name, Value::Text(name), widget));
            }
        }
        for action in actions {
            match action {
                Action::Reveal(id) => self.reveal_stiffness_row(tab, id),
                Action::Remove(id) => {
                    if tab == Tab::Bars {
                        self.remove_unused_sections(&[id].into());
                    } else {
                        self.stiffnesses.remove_unused_material(id);
                    }
                }
                Action::Edit(id, field, value, widget) if editable => {
                    let targets = page.targets(id);
                    self.edit_stiffness_cell(tab, alternate, &targets, field, value, widget);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_persist_per_tab_and_selected_edits_only_change_shown_plates() {
        let mut app = App::new_project();
        for x in [0., 3000., 6000.] {
            app.begin(Kind::Slab);
            app.choose_tool(Tool::Rectangle);
            app.sketch_click([x, 0.], false);
            app.sketch_click([x + 2000., 2000.], false);
        }
        app.sync_stiffness_sources();
        let ids = app.contours.iter().map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(ids.len(), 3);
        app.edit_stiffness_cell(
            Tab::Plates,
            false,
            &ids[..1],
            Field::Thickness,
            Value::Number(180.),
            egui::Id::unique(1),
        );
        app.edit_stiffness_cell(
            Tab::Plates,
            false,
            &ids[1..2],
            Field::Thickness,
            Value::Number(300.),
            egui::Id::unique(2),
        );
        app.stiffness_table.filters = vec![
            Filter {
                tab: Tab::Plates,
                field: Field::Thickness,
                enabled: true,
                rule: Rule::Number {
                    comparison: Comparison::Min,
                    value: 200.,
                    units: app.load_units,
                },
            },
            Filter {
                tab: Tab::Plates,
                field: Field::Name,
                enabled: false,
                rule: Rule::Contains("запас".into()),
            },
            Filter {
                tab: Tab::Bars,
                field: Field::Name,
                enabled: true,
                rule: Rule::Contains("балка".into()),
            },
        ];
        let saved = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::new_project();
        restored
            .apply_project(
                serde_json::from_slice(&saved).unwrap(),
                "stiffness-table.zip".into(),
            )
            .unwrap();
        assert_eq!(
            restored.stiffness_table.filters,
            app.stiffness_table.filters
        );
        let mut page = Page::default();
        page.selected.extend(ids.iter().copied());
        let i = Tab::Plates
            .fields()
            .iter()
            .position(|&f| f == Field::Thickness)
            .unwrap();
        let mut rows = restored.stiffness_rows(Tab::Plates, false);
        for desc in [false, true] {
            page.sort = Some((i, desc));
            prepare_rows(
                &mut rows,
                Tab::Plates,
                &page,
                &restored.stiffness_table.filters,
                restored.load_units,
                restored.gravity,
            );
            assert_eq!(
                rows.iter().map(|r| r.id).collect::<Vec<_>>(),
                if desc {
                    vec![ids[1], ids[2]]
                } else {
                    vec![ids[2], ids[1]]
                }
            );
        }
        page.selected.retain(|id| rows.iter().any(|r| r.id == *id));
        restored.edit_stiffness_cell(
            Tab::Plates,
            false,
            &page.targets(ids[2]),
            Field::Thickness,
            Value::Number(270.),
            egui::Id::unique(3),
        );
        assert_eq!(
            ids.iter()
                .map(|id| restored.stiffnesses.plate_thickness_mm[id])
                .collect::<Vec<_>>(),
            vec![180., 270., 270.]
        );
        restored.reveal_stiffness_row(Tab::Plates, ids[2]);
        assert!(restored.is_selected(ids[2]) && !restored.is_selected(ids[1]));
    }

    #[test]
    fn material_and_bar_reveal_respect_visibility_and_alternative_edits() {
        let mut app = App::new_project();
        for x in [100., 900.] {
            app.begin(Kind::Column);
            app.sketch_click([x, 200.], false);
        }
        app.cancel();
        app.sync_stiffness_sources();
        let (a, b) = (app.contours[0].id, app.contours[1].id);
        let mat = app.stiffnesses.material_id(a).unwrap();
        let section = app.stiffnesses.assignments[&a];
        assert_eq!(app.stiffnesses.material_id(b), Some(mat));
        app.reveal_stiffness_row(Tab::Bars, section);
        assert!(app.is_selected(a) && app.is_selected(b));
        app.view_visibility.contours.insert(b);
        app.view_visibility_changed();
        app.reveal_stiffness_row(Tab::Materials, mat);
        assert!(app.is_selected(a) && !app.is_selected(b));
        app.stiffnesses.alternative_enabled = true;
        let base = app.stiffnesses.elastic[&mat].primary;
        app.edit_stiffness_cell(
            Tab::Materials,
            true,
            &[mat],
            Field::Modulus,
            Value::Number(27400.),
            egui::Id::unique(10),
        );
        assert_eq!(app.stiffnesses.elastic[&mat].primary, base);
        assert_eq!(app.stiffnesses.elastic[&mat].alternative.e_mpa, 27400.);
        let id = app
            .stiffnesses
            .add_material(Some(DatabaseConcrete::default()));
        app.edit_stiffness_cell(
            Tab::Concrete,
            false,
            &[id],
            Field::Factor,
            Value::Number(0.7),
            egui::Id::unique(11),
        );
        assert_eq!(app.stiffnesses.elastic[&id].concrete.unwrap().factor, 0.7);
        app.edit_stiffness_cell(
            Tab::Concrete,
            true,
            &[id],
            Field::Weight,
            Value::Number(2.45),
            egui::Id::unique(13),
        );
        for alternate in [false, true] {
            let rho = app.stiffnesses.elastic[&id].resolve(alternate).rho;
            assert_eq!(rho.value, 2.45);
            assert_eq!(rho.units, app.load_units);
        }
        app.edit_stiffness_cell(
            Tab::Bars,
            false,
            &[section],
            Field::Width,
            Value::Number(525.),
            egui::Id::unique(12),
        );
        assert_eq!(app.stiffnesses.entries[&section].width_mm, 525.);
    }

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
        assert_eq!(app.unused_section_ids(), [3].into());
        assert_eq!(app.remove_unused_sections(&[1, 2, 3, section].into()), 1);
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
        assert_eq!(reopened.stiffnesses.plate_thickness_mm[&slab.id], 200.);
        assert_eq!(reopened.stiffnesses.entries.len(), 1);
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
                let output = crate::plan_trace::headless::ui(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900., 600.))),
                        ..Default::default()
                    },
                    |root| {
                        egui::CentralPanel::default().show(root, |ui| {
                            let mut state = std::mem::take(&mut app.stiffness_table);
                            app.stiffness_grid(ui, &mut state, true);
                            app.stiffness_table = state;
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
        assert!(plates.contains_key("Объект") && plates.contains_key("Толщина, мм"));
        assert!(!plates.contains_key("Балка 1"));
        let bars = render(Tab::Bars);
        assert!(bars.contains_key("Балка 1") && bars.contains_key("Ширина, мм"));
        assert!(bars.contains_key("Колонна 1") && bars.contains_key("Высота, мм"));
        assert!(!bars.contains_key("Плита 1"));
    }
}
