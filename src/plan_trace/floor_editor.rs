//! The floor list owns the model order. Only the shared editor's view is sorted.
use super::{egui, App, Building, Floor};
use rconcrete_egui_data_editor::{controlled::*, ColumnType, RowAction};
use std::cell::Cell as Signal;
use std::collections::{BTreeMap, BTreeSet};

const VISIBLE: ColumnId = ColumnId(1);
const NUMBER: ColumnId = ColumnId(2);
const NAME: ColumnId = ColumnId(3);
const Z: ColumnId = ColumnId(4);
const H: ColumnId = ColumnId(5);

struct Floors<'a> {
    building: &'a Building,
    by_id: BTreeMap<RowId, &'a Floor>,
    heights: BTreeMap<RowId, f64>,
    top: RowId,
    locked: bool,
    activate: Signal<Option<u64>>,
    context: Signal<Option<(u64, egui::Pos2)>>,
}

impl<'a> Floors<'a> {
    fn new(building: &'a Building, locked: bool) -> Self {
        let mut levels: Vec<_> = building.floors.iter().collect();
        levels.sort_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm));
        let top = levels
            .last()
            .expect("validated building has at least one floor");
        let mut heights: BTreeMap<_, _> = levels
            .windows(2)
            .map(|pair| {
                (
                    RowId(pair[0].id),
                    pair[1].elevation_mm - pair[0].elevation_mm,
                )
            })
            .collect();
        heights.insert(RowId(top.id), top.height_mm);
        Self {
            by_id: building.floors.iter().map(|f| (RowId(f.id), f)).collect(),
            building,
            heights,
            top: RowId(top.id),
            locked,
            activate: Signal::new(None),
            context: Signal::new(None),
        }
    }

    fn rows(&self, sort: Option<(ColumnId, Direction)>) -> Vec<RowId> {
        let mut rows: Vec<_> = self.building.floors.iter().map(|f| RowId(f.id)).collect();
        if let Some((column, direction)) = sort {
            rows.sort_by(|a, b| {
                let cmp = match column {
                    VISIBLE => self
                        .building
                        .floor_visible(a.0)
                        .cmp(&self.building.floor_visible(b.0)),
                    NAME => self.by_id[a].name.cmp(&self.by_id[b].name),
                    Z => self.by_id[a]
                        .elevation_mm
                        .total_cmp(&self.by_id[b].elevation_mm),
                    H => self.heights[a].total_cmp(&self.heights[b]),
                    _ => a.cmp(b),
                };
                if direction == Direction::Ascending {
                    cmp
                } else {
                    cmp.reverse()
                }
            });
        }
        rows
    }
}

impl DataSource for Floors<'_> {
    fn cell(&self, key: CellKey) -> Cell {
        let f = self.by_id[&key.row];
        let mut cell = Cell::new(match key.column {
            VISIBLE => self.building.floor_visible(f.id).to_string(),
            NUMBER => f.id.to_string(),
            NAME => f.name.clone(),
            Z => f.elevation_mm.to_string(),
            H => self.heights[&key.row].to_string(),
            _ => unreachable!(),
        });
        cell.read_only = key.column == NUMBER
            || (key.column == H && key.row != self.top)
            || (self.locked && key.column != VISIBLE);
        cell
    }
    fn action_enabled(&self, _: RowId, action: &str) -> bool {
        action == "remove" && !self.locked && self.by_id.len() > 1
    }
    fn widget(
        &self,
        ui: &mut egui::Ui,
        key: CellKey,
        rect: egui::Rect,
        _: &Cell,
        _: bool,
    ) -> WidgetResult {
        // Preserve native cell editing, rectangular selection and clipboard handling.
        if matches!(key.column, NUMBER | NAME) {
            if self.building.active == key.row.0 {
                ui.painter()
                    .rect_filled(rect, 2., ui.visuals().selection.bg_fill);
            }
            if ui.rect_contains_pointer(rect) {
                ui.input(|i| {
                    if key.column == NUMBER && i.pointer.primary_clicked() {
                        self.activate.set(Some(key.row.0));
                    }
                    if i.pointer.secondary_clicked() {
                        if let Some(pos) = i.pointer.interact_pos() {
                            self.context.set(Some((key.row.0, pos)));
                        }
                    }
                });
            }
        }
        WidgetResult::Default
    }
}

#[derive(Default)]
pub(in crate::plan_trace::app) struct Editor {
    pub(in crate::plan_trace::app) keyboard: bool,
    grid: ControlledEditor,
    menu: Option<(u64, egui::Pos2)>,
    undo: Vec<Batch>,
    redo: Vec<Batch>,
}

fn number(text: &str) -> Result<f64, String> {
    mini_fem::numeric::parse(text).ok_or_else(|| "Введите число в миллиметрах".into())
}

// Check every cell against the same original floor layout before committing a paste.
fn apply(app: &mut App, batch: &Batch) -> Result<Batch, String> {
    if !batch.append.is_empty() {
        return Err("Сначала добавьте этаж".into());
    }
    let source = Floors::new(&app.building, app.input_locked);
    let mut next = app.building.floors.clone();
    let mut visibility = Vec::new();
    let mut inverse = Batch::default();
    for change in &batch.changes {
        let key = change.key;
        let f = next
            .iter_mut()
            .find(|f| f.id == key.row.0)
            .ok_or("Этаж удалён")?;
        let cell = source.cell(key);
        if cell.read_only || cell.value != change.old {
            return Err("Значение изменилось или ячейка недоступна для правки".into());
        }
        let old = match key.column {
            NAME => {
                f.name.clone_from(&change.new);
                f.name.clone()
            }
            Z => {
                f.elevation_mm = number(&change.new)?;
                f.elevation_mm.to_string()
            }
            H => {
                f.height_mm = number(&change.new)?;
                f.height_mm.to_string()
            }
            VISIBLE => {
                let show = change
                    .new
                    .parse::<bool>()
                    .map_err(|_| "Некорректная видимость этажа")?;
                visibility.push((f.id, show));
                show.to_string()
            }
            _ => return Err("Номер этажа нельзя изменить".into()),
        };
        if old != cell.value {
            inverse.changes.push(Change {
                key,
                old,
                new: cell.value,
            });
        }
    }
    if next != app.building.floors {
        let candidate = Building {
            floors: next,
            ..app.building.clone()
        };
        candidate.validate()?;
        if inverse.changes.iter().any(|c| c.key.column == H)
            && candidate
                .floors
                .iter()
                .max_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm))
                .map(|f| RowId(f.id))
                != Some(source.top)
        {
            return Err("После смены верхнего этажа задайте его высоту отдельной правкой".into());
        }
        if app.floor_changes_move_locked_contours(&app.building, &candidate, &BTreeSet::new()) {
            return Err("Изменение этажа сдвинет объект с заблокированным перемещением.".into());
        }
        let geometry_changed = candidate.floors.iter().map(super::floor_geometry).ne(app
            .building
            .floors
            .iter()
            .map(super::floor_geometry));
        app.building.floors = candidate.floors;
        if geometry_changed {
            app.building_changed();
            app.sync_building_objects();
        }
    }
    if !visibility.is_empty() {
        for (id, show) in visibility {
            if show {
                app.building.hidden_floors.remove(&id);
            } else {
                app.building.hidden_floors.insert(id);
            }
        }
        app.view_visibility_changed();
    }
    Ok(inverse)
}

impl Editor {
    pub(in crate::plan_trace::app) fn append_floor(
        &mut self,
        app: &mut App,
        name: Option<String>,
        height_mm: Option<f64>,
    ) -> Result<u64, String> {
        if app.input_locked || !app.building.enabled || app.building.floors.len() >= 500 {
            return Err("Добавление этажа недоступно".into());
        }
        let id = app.building.floors.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        let last = app
            .building
            .floors
            .iter()
            .max_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm))
            .unwrap();
        app.building.floors.push(Floor {
            id,
            name: name.unwrap_or_else(|| format!("Этаж {}", app.building.floors.len() + 1)),
            elevation_mm: last.elevation_mm + last.height_mm,
            height_mm: height_mm.unwrap_or(last.height_mm),
        });
        if let Err(message) = app.building.validate() {
            app.building.floors.pop();
            return Err(message);
        }
        self.reset_history();
        app.building_changed();
        Ok(id)
    }

    fn reset_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
    fn toolbar(&mut self, app: &mut App, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let visible = app
                .building
                .floors
                .iter()
                .filter(|f| app.building.floor_visible(f.id))
                .count();
            let mut all = visible == app.building.floors.len();
            let mixed = visible > 0 && !all;
            if ui
                .add(egui::Checkbox::new(&mut all, "Все").indeterminate(mixed))
                .on_hover_text("Показать / скрыть все этажи")
                .changed()
            {
                if app.active_floor_only() {
                    app.toggle_active_floor_only();
                }
                app.building.hidden_floors = if all {
                    BTreeSet::new()
                } else {
                    app.building.floors.iter().map(|f| f.id).collect()
                };
                app.view_visibility_changed();
            }
            if ui
                .add_enabled(
                    !app.input_locked && app.building.floors.len() < 500,
                    egui::Button::new("Добавить этаж"),
                )
                .clicked()
            {
                let id = match self.append_floor(app, None, None) {
                    Ok(id) => id,
                    Err(e) => {
                        self.grid.reject(e);
                        return;
                    }
                };
                app.change_floor(id);
                self.grid.select(CellKey {
                    row: RowId(id),
                    column: NAME,
                });
            }
        });
    }
    pub(super) fn show(&mut self, app: &mut App, ui: &mut egui::Ui) {
        self.toolbar(app, ui);
        let source = Floors::new(&app.building, app.input_locked);
        let rows = source.rows(self.grid.view.sort);
        let mut columns = [
            Column::new(VISIBLE, "Вид", ColumnType::Checkbox),
            Column::new(NUMBER, "№", ColumnType::Number),
            Column::new(NAME, "Этаж", ColumnType::Text),
            Column::new(Z, "Z, мм", ColumnType::Number),
            Column::new(H, "H, мм", ColumnType::Number),
        ];
        for (c, width) in columns.iter_mut().zip([42., 38., 100., 70., 65.]) {
            c.settings.width = width;
            c.settings.required = c.id != NAME;
        }
        columns[0].settings.description = "Показывать этаж".into();
        columns[1].settings.description = "Щёлкните по номеру, чтобы сделать этаж активным".into();
        columns[3].settings.description = "Отметка низа этажа".into();
        columns[4].settings.description =
            "Высота по отметкам. Вручную задаётся у верхнего этажа".into();
        columns[4].settings.min = Some(100.);
        columns[4].settings.max = Some(1e6);
        let grid = &mut self.grid;
        grid.show_toolbar = false;
        grid.show_marks = false;
        grid.set_compact(true);
        grid.set_frozen_columns(2);
        grid.options_mut().row_number_width = 0.;
        grid.options_mut().min_column_width = 32.;
        grid.set_max_height(Some(320.));
        if grid.actions.is_empty() {
            let mut remove = RowAction::new("remove", "−");
            remove.width = 28.;
            remove.tooltip = "Удалить этаж".into();
            grid.actions.push(remove);
        }
        let out = grid.show(
            ui,
            "building_floor_table",
            View {
                rows: &rows,
                columns: &columns,
                source: &source,
            },
        );
        self.keyboard = out.owns_keyboard;
        let activate = source.activate.get();
        let popup = ui.make_persistent_id("floor_context");
        if let Some(target) = source.context.get() {
            self.menu = Some(target);
            egui::Popup::open_id(ui.ctx(), popup);
        }
        if let Some(id) = activate {
            app.change_floor(id);
        }
        if let Some((id, pos)) = self.menu.filter(|(id, _)| rows.contains(&RowId(*id))) {
            egui::Popup::new(popup, ui.ctx().clone(), pos, ui.layer_id())
                .open_memory(None)
                .layout(egui::Layout::top_down_justified(egui::Align::Min))
                .show(|ui| {
                    if ui.button("Сделать активным").clicked() {
                        app.change_floor(id);
                        ui.close();
                    }
                    for (show, label) in [(true, "Показать"), (false, "Скрыть")] {
                        if ui.button(label).clicked() {
                            app.set_floor_visibility_from_menu(id, show);
                            ui.close();
                        }
                    }
                });
        }
        for request in out.requests {
            let new_edit = matches!(&request, Request::Edit(_));
            let undo = matches!(&request, Request::Undo);
            let batch = match request {
                Request::Sort(c, d) => {
                    self.grid.view.sort = d.map(|d| (c, d));
                    continue;
                }
                Request::Action { row, id, .. } if id == "remove" => {
                    app.request_delete_floor(row.0);
                    if !app.building.floors.iter().any(|f| f.id == row.0) {
                        self.reset_history();
                    }
                    continue;
                }
                Request::Edit(b) => b,
                Request::Undo => {
                    let Some(b) = self.undo.pop() else { continue };
                    b
                }
                Request::Redo => {
                    let Some(b) = self.redo.pop() else { continue };
                    b
                }
                _ => continue,
            };
            match apply(app, &batch) {
                Ok(inverse) if !inverse.changes.is_empty() => {
                    if new_edit {
                        self.redo.clear();
                    }
                    let stack = if undo { &mut self.redo } else { &mut self.undo };
                    if stack.len() >= 100 {
                        stack.remove(0);
                    }
                    stack.push(inverse);
                }
                Ok(_) => {}
                Err(message) => {
                    if !new_edit {
                        if undo {
                            self.undo.push(batch);
                        } else {
                            self.redo.push(batch);
                        }
                    }
                    self.grid.reject(message);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> App {
        let mut app = App::new_project();
        app.building = Building {
            enabled: true,
            active: 18,
            floors: vec![
                Floor {
                    id: 18,
                    name: "Нижний".into(),
                    elevation_mm: -500.,
                    height_mm: 3600.,
                },
                Floor {
                    id: 7,
                    name: "Верхний".into(),
                    elevation_mm: 3200.,
                    height_mm: 2800.,
                },
            ],
            ..Default::default()
        };
        app
    }
    fn change(id: u64, column: ColumnId, old: &str, new: &str) -> Change {
        Change {
            key: CellKey {
                row: RowId(id),
                column,
            },
            old: old.into(),
            new: new.into(),
        }
    }
    #[test]
    fn floor_paste_checks_the_entire_layout_and_undo_uses_ids() {
        let mut app = project();
        let original = app.building.clone();
        let mut batch = Batch {
            changes: vec![
                change(18, NAME, "Нижний", "Подвал"),
                change(7, Z, "3200", "-450"),
            ],
            ..Default::default()
        };
        assert!(apply(&mut app, &batch).is_err());
        assert_eq!(app.building, original);
        batch.changes[1].new = "3300,5".into();
        let inverse = apply(&mut app, &batch).unwrap();
        assert_eq!(app.building.floor(18).name, "Подвал");
        let source = Floors::new(&app.building, false);
        let height = source.cell(CellKey {
            row: RowId(18),
            column: H,
        });
        assert!(height.read_only);
        assert_eq!(height.value, "3800.5");
        assert!(
            !source
                .cell(CellKey {
                    row: RowId(7),
                    column: H
                })
                .read_only
        );
        apply(&mut app, &inverse).unwrap();
        assert_eq!(app.building, original);
    }
    #[test]
    fn floor_locks_allow_visibility_but_protect_geometry() {
        let mut app = project();
        let mut batch = Batch {
            changes: vec![change(18, H, "3700", "3000")],
            ..Default::default()
        };
        assert!(apply(&mut app, &batch).is_err());
        app.input_locked = true;
        batch.changes[0] = change(7, H, "2800", "3000");
        assert!(apply(&mut app, &batch).is_err());
        batch.changes[0] = change(7, VISIBLE, "true", "false");
        apply(&mut app, &batch).unwrap();
        assert!(!app.building.floor_visible(7));
        assert_eq!(app.building.floor(7).height_mm, 2800.);
    }
    #[test]
    fn sorted_floor_grid_activates_by_number_while_locked() {
        let mut app = project();
        app.input_locked = true;
        let mut editor = Editor::default();
        editor.grid.view.sort = Some((Z, Direction::Descending));
        let ctx = egui::Context::default();
        let mut frame = |events| {
            crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(395., 400.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| editor.show(&mut app, ui));
                },
            )
        };
        frame(vec![]);
        let out = frame(vec![]);
        let center = |text: &str| {
            out.shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == text => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert!(center("Верхний").y < center("Нижний").y);
        let pos = center("7");
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(app.building.active, 7);
        assert_eq!(app.building.floors[0].id, 18);
    }
}
