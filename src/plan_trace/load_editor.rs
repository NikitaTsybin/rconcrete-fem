//! The shared grid only owns presentation. Keys always refer to FEM contours, even after a sort.
use super::{App, Change, Direction, ForceUnits, Item, Kind, Magnitude, Row, COLUMNS};
use eframe::egui;
use rconcrete_egui_data_editor::{
    controlled::{
        Batch, Cell, CellKey, Column, ColumnId, ControlledEditor, DataSource, Direction as Order,
        Request, RowId, View, WidgetResult,
    },
    ColumnType, RowAction,
};
use std::collections::{BTreeMap, BTreeSet};

const COLOR: ColumnId = ColumnId(0);
const NAME: ColumnId = ColumnId(1);
const FLOOR: ColumnId = ColumnId(2);
const KIND: ColumnId = ColumnId(3);
const INTENSITY: ColumnId = ColumnId(4);
const AXIS: ColumnId = ColumnId(5);
const CASE: ColumnId = ColumnId(6);
const WEIGHTED: ColumnId = ColumnId(7);
const MESH: ColumnId = ColumnId(8);
const AXES: [Direction; 4] = [
    Direction::X,
    Direction::Y,
    Direction::Z,
    Direction::NormalXoy,
];

fn columns() -> Vec<Column> {
    COLUMNS
        .iter()
        .enumerate()
        .map(|(i, &(name, width))| {
            let id = ColumnId(i as u64);
            let kind = match id {
                INTENSITY | WEIGHTED => ColumnType::Number,
                MESH => ColumnType::Checkbox,
                FLOOR | AXIS | CASE => ColumnType::Select(vec![]),
                _ => ColumnType::Text,
            };
            let mut c = Column::new(id, name, kind);
            c.settings.width = width;
            c.settings.read_only = matches!(id, KIND | WEIGHTED);
            c.settings.required = !matches!(id, NAME | COLOR);
            if id == NAME {
                c.settings.max_length = Some(256);
            }
            if id == MESH {
                c.settings.description = crate::plan_trace::loads::MESH_CONSTRAINT_HELP.into();
            }
            c
        })
        .collect()
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

struct Source<'a> {
    app: &'a App,
    rows: BTreeMap<RowId, &'a Row>,
    locked_floors: BTreeSet<u64>,
    locked_cases: BTreeSet<u64>,
    floors: Vec<(String, String)>,
    cases: Vec<(String, String)>,
}
impl<'a> Source<'a> {
    fn new(app: &'a App, rows: &'a [Row]) -> Self {
        Self {
            app,
            rows: rows.iter().map(|r| (RowId(r.id), r)).collect(),
            locked_floors: app.movement_locked_contours(),
            locked_cases: app
                .contours
                .iter()
                .filter(|c| c.kind == Kind::LoadHole && app.is_kind_locked(c.kind))
                .filter_map(|c| c.parent)
                .collect(),
            floors: app
                .building
                .floors
                .iter()
                .map(|f| (f.id.to_string(), f.name.clone()))
                .collect(),
            cases: app
                .load_cases
                .iter()
                .map(|c| (c.id.to_string(), c.display_name()))
                .collect(),
        }
    }
    fn prepare(&self, batch: &Batch) -> Result<Vec<(Vec<Item>, Change)>, &'static str> {
        if !batch.append.is_empty() {
            return Err("Создайте нагрузку на схеме");
        }
        // A paste may contain several fields, so validate every cell before taking an undo snapshot.
        let mut groups = BTreeMap::<(ColumnId, &str), (Vec<Item>, Change)>::new();
        let mut seen = BTreeSet::new();
        for patch in &batch.changes {
            let k = patch.key;
            let row = self.rows.get(&k.row).ok_or("Нагрузка вне таблицы")?;
            if !seen.insert((k.row, k.column))
                || !row.editable
                || k.column.0 >= COLUMNS.len() as u64
            {
                return Err("Ячейка недоступна");
            }
            let cell = self.cell(k);
            if cell.read_only || cell.value != patch.old {
                return Err("Значение изменилось или заблокировано");
            }
            let new = patch.new.as_str();
            if cell
                .choices
                .as_ref()
                .is_some_and(|v| !v.iter().any(|(id, _)| id == new))
            {
                return Err("Недоступное значение списка");
            }
            let change = match k.column {
                NAME if new.chars().count() <= 256 => Change::Name(new.into()),
                COLOR if new.is_empty() => Change::LoadColor(None),
                COLOR => {
                    let rgb = new.strip_prefix('#').unwrap_or(new);
                    if rgb.len() != 6 || !rgb.bytes().all(|v| v.is_ascii_hexdigit()) {
                        return Err("Введите цвет #RRGGBB");
                    }
                    let [_, r, g, b] = u32::from_str_radix(rgb, 16).unwrap().to_be_bytes();
                    Change::LoadColor(Some([r, g, b]))
                }
                FLOOR => Change::Floor(new.parse().map_err(|_| "Неизвестный этаж")?),
                CASE => Change::LoadCase(new.parse().map_err(|_| "Неизвестное загружение")?),
                AXIS => Change::LoadDirection(
                    AXES.into_iter()
                        .find(|d| d.label(false) == new)
                        .ok_or("Недопустимое направление")?,
                ),
                MESH => Change::LoadMeshConstraint(
                    new.parse().map_err(|_| "Недопустимый признак сетки")?,
                ),
                INTENSITY => {
                    let v = Magnitude {
                        value: new
                            .trim()
                            .replace(',', ".")
                            .parse()
                            .map_err(|_| "Введите число")?,
                        units: self.app.load_units,
                    };
                    if !v.value.is_finite()
                        || !v
                            .in_units(ForceUnits::KiloNewton, self.app.gravity)
                            .is_finite()
                    {
                        return Err("Недопустимая интенсивность");
                    }
                    Change::LoadMagnitude(v)
                }
                _ => return Err("Недопустимое значение ячейки"),
            };
            groups
                .entry((k.column, new))
                .or_insert_with(|| (vec![], change))
                .0
                .push(Item::Contour(row.id));
        }
        Ok(groups.into_values().collect())
    }
}

impl DataSource for Source<'_> {
    fn row_editable(&self, id: RowId) -> bool {
        self.rows[&id].editable
    }
    fn cell(&self, k: CellKey) -> Cell {
        let row = self.rows[&k.row];
        let hole = row.kind == Kind::LoadHole;
        if (hole && !matches!(k.column, NAME | KIND | FLOOR | CASE))
            || (k.column == FLOOR && !self.app.building.enabled)
        {
            let mut c = Cell::new("—");
            c.read_only = true;
            return c;
        }
        let mut cell = Cell::new(match k.column {
            COLOR if row.custom_color => hex(row.color),
            COLOR => String::new(),
            NAME => row.name.clone(),
            KIND => row.type_name().to_owned(),
            FLOOR => row.floor.to_string(),
            INTENSITY => row.magnitude.to_string(),
            AXIS => row.direction.label(false).into(),
            CASE => row.case.to_string(),
            WEIGHTED => (row.magnitude * row.factor).to_string(),
            MESH => row.mesh.to_string(),
            _ => unreachable!(),
        });
        cell.read_only = matches!(k.column, KIND | WEIGHTED)
            || (hole && k.column != NAME)
            || k.column == FLOOR && self.locked_floors.contains(&row.id)
            || k.column == CASE && self.locked_cases.contains(&row.id);
        match k.column {
            FLOOR => cell.choices = Some(self.floors.clone()),
            CASE => cell.choices = Some(self.cases.clone()),
            AXIS => {
                cell.choices = Some(
                    AXES.into_iter()
                        .filter(|d| *d != Direction::NormalXoy || row.kind == Kind::LoadLine)
                        .map(|d| (d.label(false).into(), d.label(row.moment).into()))
                        .collect(),
                )
            }
            INTENSITY | WEIGHTED => {
                let dim = if row.moment {
                    3
                } else {
                    row.kind.load_dimension()
                };
                let value = if k.column == WEIGHTED {
                    row.magnitude * row.factor
                } else {
                    row.magnitude
                };
                cell.display = Some(format!(
                    "{} {}",
                    self.app.display_text.number(value),
                    self.app.load_units.intensity_label(dim)
                ));
            }
            _ => {}
        }
        cell
    }
    fn widget(
        &self,
        ui: &mut egui::Ui,
        k: CellKey,
        _rect: egui::Rect,
        _: &Cell,
        editable: bool,
    ) -> WidgetResult {
        let row = self.rows[&k.row];
        if k.column != COLOR || row.kind == Kind::LoadHole {
            return WidgetResult::Default;
        }
        let mut rgb = row.color;
        let r = ui
            .centered_and_justified(|ui| ui.color_edit_button_srgb(&mut rgb))
            .inner;
        let mut result = WidgetResult::Drawn;
        if editable && r.changed() {
            result = WidgetResult::Edit(hex(rgb));
        }
        if editable {
            // egui's color picker already owns the default response popup ID.
            egui::Popup::context_menu(&r)
                .id(r.id.with("reset_load_color"))
                .show(|ui| {
                    if ui.button("Цвет по умолчанию").clicked() {
                        result = WidgetResult::Edit(String::new());
                        ui.close();
                    }
                });
        }
        r.on_hover_text(format!(
            "{} · {} · ПКМ для сброса",
            if row.custom_color {
                "Индивидуальный цвет"
            } else {
                "Цвет по умолчанию"
            },
            hex(row.color)
        ));
        result
    }
    fn action_enabled(&self, row: RowId, action: &str) -> bool {
        action == "show" || action == "remove" && self.rows[&row].removable
    }
    fn paint_action(&self, ui: &egui::Ui, row: RowId, action: &str, r: &egui::Response) -> bool {
        let center = r.rect.center();
        let stroke = egui::Stroke::new(
            1.6,
            if self.action_enabled(row, action) {
                ui.style().interact(r).fg_stroke.color
            } else {
                ui.visuals().weak_text_color()
            },
        );
        if action == "show" {
            ui.painter()
                .arrow(center - egui::vec2(8., 0.), egui::vec2(16., 0.), stroke);
        } else {
            for dy in [-4., 4.] {
                let d = egui::vec2(4., dy);
                ui.painter().line_segment([center - d, center + d], stroke);
            }
        }
        true
    }
}

#[derive(Default)]
pub(super) struct Grid {
    editor: ControlledEditor,
    pub(super) keyboard: bool,
    redo: Vec<(usize, Batch)>,
}
impl Grid {
    pub(super) fn sort(&self) -> Option<(usize, bool)> {
        self.editor
            .view
            .sort
            .map(|(col, order)| (col.0 as usize, order == Order::Descending))
    }
    pub(super) fn summary(&mut self, ui: &mut egui::Ui, rows: &[Row]) {
        let ids = rows.iter().map(|r| RowId(r.id)).collect::<BTreeSet<_>>();
        self.editor.marked.retain(|id| ids.contains(id));
        ui.label(format!(
            "Нагрузок {} · выделено {}",
            rows.len(),
            self.editor.marked.len()
        ));
    }
    pub(super) fn show(&mut self, app: &mut App, ui: &mut egui::Ui, rows: &[Row]) {
        let editor = &mut self.editor;
        editor.show_toolbar = false;
        editor.set_compact(true);
        editor.set_max_height(Some(ui.available_height().max(80.)));
        if editor.actions.is_empty() {
            for (id, label, hint) in [
                ("remove", "Удалить", "Удалить нагрузку"),
                ("show", "На схеме", "Выделить на схеме"),
            ] {
                let mut action = RowAction::new(id, label);
                action.tooltip = hint.into();
                action.width = 74.;
                editor.actions.push(action);
            }
        }
        let ids = rows.iter().map(|r| RowId(r.id)).collect::<Vec<_>>();
        let cols = columns();
        let source = Source::new(app, rows);
        let out = editor.show(
            ui,
            "fem_loads",
            View {
                rows: &ids,
                columns: &cols,
                source: &source,
            },
        );
        self.keyboard = out.owns_keyboard;
        drop(source);
        for req in out.requests {
            match req {
                Request::Sort(col, order) => self.editor.view.sort = order.map(|o| (col, o)),
                Request::Action { row, id, .. } => {
                    let Some(r) = rows.iter().find(|r| r.id == row.0) else {
                        continue;
                    };
                    let remove = id == "remove" && r.removable;
                    if remove || id == "show" {
                        app.tree_load_selection.clear();
                        app.select_load_tree(vec![r.id]);
                        if remove && app.is_selected(r.id) {
                            app.remove();
                            self.editor.marked.remove(&row);
                            self.redo.clear();
                        }
                    }
                }
                Request::Edit(batch) => {
                    if let Err(msg) = self.apply(app, rows, batch) {
                        self.editor.reject(msg)
                    } else {
                        self.redo.clear()
                    }
                }
                Request::Undo => self.undo(app),
                Request::Redo => self.redo(app, rows),
                _ => {}
            }
        }
    }
    fn apply(&self, app: &mut App, rows: &[Row], batch: Batch) -> Result<(), &'static str> {
        let edits = Source::new(app, rows).prepare(&batch)?;
        if !edits.is_empty() {
            app.commit_load_edits(edits, batch);
        }
        Ok(())
    }
    fn undo(&mut self, app: &mut App) {
        if app.input_locked
            || app.mesh_job.is_some()
            || app.analysis_job.is_some()
            || app.alternative_job.is_some()
        {
            return;
        }
        if let Some(batch) = app.last_load_edit() {
            if app.undo_contour_edit() {
                self.redo.push((app.history.len(), batch));
            }
        } else {
            app.undo();
            self.redo.clear();
        }
    }
    fn redo(&mut self, app: &mut App, rows: &[Row]) {
        let Some((index, batch)) = self.redo.last() else {
            return;
        };
        if *index != app.history.len() {
            self.redo.clear();
            return;
        }
        if let Err(msg) = self.apply(app, rows, batch.clone()) {
            self.editor.reject(msg)
        } else {
            self.redo.pop();
        }
    }
    #[cfg(test)]
    pub(super) fn mark(&mut self, id: u64) {
        self.editor.marked.insert(RowId(id));
    }
    #[cfg(test)]
    pub(super) fn edit(
        &mut self,
        app: &mut App,
        rows: &[Row],
        id: u64,
        col: u64,
        value: &str,
    ) -> Result<(), String> {
        let ids = rows.iter().map(|r| RowId(r.id)).collect::<Vec<_>>();
        let cols = columns();
        let source = Source::new(app, rows);
        let batch = self.editor.propose(
            &View {
                rows: &ids,
                columns: &cols,
                source: &source,
            },
            CellKey {
                row: RowId(id),
                column: ColumnId(col),
            },
            value,
        )?;
        self.apply(app, rows, batch).map_err(String::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> App {
        let mut app = App::new_project();
        for i in 0..3 {
            app.begin_with_moment(Kind::LoadPoint, i == 2);
            app.sketch_click([100. + i as f64 * 500., 500.], false);
        }
        app
    }
    fn rows(app: &App) -> Vec<Row> {
        app.load_table_rows(&BTreeMap::from([(app.active_load, 2.)]))
    }
    #[test]
    fn paste_after_sort_is_atomic_with_project_undo_and_redo() {
        let mut app = model();
        let before = app.contours.clone();
        let history = app.history.len();
        let mut grid = Grid::default();
        let mut visible = rows(&app);
        visible.reverse();
        let ids = visible.iter().map(|r| RowId(r.id)).collect::<Vec<_>>();
        let cols = columns();
        let src = Source::new(&app, &visible);
        let edit = grid
            .editor
            .paste(
                &View {
                    rows: &ids,
                    columns: &cols,
                    source: &src,
                },
                CellKey {
                    row: ids[0],
                    column: INTENSITY,
                },
                "2,25\tX\n-3.5\tY",
            )
            .unwrap();
        let mut stale = edit.clone();
        stale.changes.last_mut().unwrap().old = "changed".into();
        assert!(grid.apply(&mut app, &visible, stale).is_err());
        assert_eq!(app.history.len(), history);
        assert_eq!(app.contours, before);
        grid.apply(&mut app, &visible, edit).unwrap();
        assert_eq!(app.history.len(), history + 1);
        let result = rows(&app);
        assert_eq!(result[1].magnitude, -3.5);
        assert_eq!(result[2].magnitude, 2.25);
        assert_eq!(result[2].direction, Direction::X);
        assert_eq!(app.contours[0], before[0]);
        let after = app.contours.clone();
        grid.undo(&mut app);
        assert_eq!(app.contours, before);
        let original = rows(&app);
        grid.redo(&mut app, &original);
        assert_eq!(app.contours, after);
    }

    #[test]
    fn visible_marks_respect_locks_read_only_fields_and_load_direction() {
        let mut app = model();
        let mut grid = Grid::default();
        let mut visible = rows(&app);
        for r in &visible {
            grid.mark(r.id);
        }
        let before = app.contours.clone();
        visible.pop();
        visible[1].editable = false;
        let id = visible[0].id;
        for (col, text) in [
            (WEIGHTED, "1"),
            (KIND, "test"),
            (AXIS, "n(XOY)"),
            (INTENSITY, "NaN"),
            (COLOR, "#xyz"),
        ] {
            assert!(grid.edit(&mut app, &visible, id, col.0, text).is_err());
        }
        assert_eq!(app.contours, before);
        grid.edit(&mut app, &visible, id, NAME.0, "Контроль")
            .unwrap();
        assert_eq!(app.contours[0].load.as_ref().unwrap().name, "Контроль");
        assert_eq!(&app.contours[1..], &before[1..]);
    }

    #[test]
    fn swatch_click_changes_marked_loads_and_context_menu_resets_them() {
        use egui::{Event, PointerButton, Shape};
        let mut app = model();
        let before = rows(&app);
        let mut grid = Grid::default();
        for r in &before[..2] {
            grid.mark(r.id);
        }
        let ctx = egui::Context::default();
        let mut frame = |app: &mut App, events| {
            let visible = rows(app);
            crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600., 800.),
                    )),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| grid.show(app, ui, &visible));
                },
            )
        };
        frame(&mut app, vec![]);
        let [r, g, b] = before[0].color;
        let swatch = frame(&mut app, vec![])
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(rct) if rct.fill == egui::Color32::from_rgb(r, g, b) => {
                    Some(rct.rect.center())
                }
                _ => None,
            })
            .expect("load color swatch");
        let mut click = |app: &mut App, pos, button| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            frame(app, vec![])
        };
        let picker = click(&mut app, swatch, PointerButton::Primary);
        let target = picker
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Rect(r)
                    if r.rect.width() > 200. && (r.rect.width() - r.rect.height()).abs() < 1. =>
                {
                    Some(r.rect.center())
                }
                _ => None,
            })
            .expect("left click must keep the color picker open");
        click(&mut app, target, PointerButton::Primary);
        let edited = rows(&app);
        assert!(edited[0].custom_color && edited[1].custom_color);
        assert_ne!(edited[0].color, before[0].color);
        assert_eq!(edited[1].color, edited[0].color);
        assert!(!edited[2].custom_color);
        let menu = click(&mut app, swatch, PointerButton::Secondary);
        let reset = menu
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.job.text == "Цвет по умолчанию" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("right click must open reset menu");
        click(&mut app, reset, PointerButton::Primary);
        assert!(rows(&app).iter().all(|r| !r.custom_color));
    }

    #[test]
    fn load_grid_shows_weighted_values_and_unit_labels_without_touching_geometry() {
        let mut app = model();
        let before = app.contours.clone();
        let mut visible = rows(&app);
        visible[0].magnitude = 12.5;
        let mut grid = Grid::default();
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let out = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1600., 450.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| grid.show(&mut app, ui, &visible));
                },
            );
            let units = app.load_units.intensity_label(0);
            if out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text.starts_with("25") && t.galley.job.text.contains(&units))){
                assert_eq!(app.contours,before);
                return
            }
        }
        panic!("Missing weighted load or unit");
    }
}
