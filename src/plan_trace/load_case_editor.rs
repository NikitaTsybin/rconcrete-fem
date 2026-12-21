//! Shared grid for the load-case window and sidebar. The model retains ownership of IDs and edits.
use super::{egui, App, LoadType};
use crate::plan_trace::loads::LoadCase;
use rconcrete_egui_data_editor::{controlled::*, ColumnType, RowAction};
use std::collections::{BTreeMap, BTreeSet};

const NAME: ColumnId = ColumnId(1);
const KIND: ColumnId = ColumnId(2);
const GAMMA_F: ColumnId = ColumnId(3);
const GAMMA_L: ColumnId = ColumnId(4);

struct Cases<'a> {
    by_id: BTreeMap<RowId, &'a LoadCase>,
    protected: BTreeSet<u64>,
    locked: bool,
}

fn value(case: &LoadCase, col: ColumnId) -> String {
    match col {
        NAME => case.name.clone(),
        KIND => case.kind.label().into(),
        GAMMA_F => case.gamma_f.to_string(),
        GAMMA_L => case.gamma_l.to_string(),
        _ => unreachable!(),
    }
}

impl DataSource for Cases<'_> {
    fn cell(&self, key: CellKey) -> Cell {
        Cell::new(value(self.by_id[&key.row], key.column))
    }
    fn row_editable(&self, _: RowId) -> bool {
        !self.locked
    }
    fn action_enabled(&self, row: RowId, action: &str) -> bool {
        action == "remove"
            && !self.locked
            && self.by_id.len() > 1
            && !self.protected.contains(&row.0)
    }
}

#[derive(Default)]
pub(super) struct Editors {
    pub(super) keyboard: bool,
    window: ControlledEditor,
    sidebar: ControlledEditor,
    undo: Vec<Batch>,
    redo: Vec<Batch>,
}

// Validate the whole edit against the original snapshot before changing a single case.
// Include implicit changes (self weight) in the inverse batch.
fn apply(cases: &mut [LoadCase], batch: Batch, new_edit: bool) -> Result<Batch, &'static str> {
    if !batch.append.is_empty() {
        return Err("Сначала добавьте загружение");
    }
    let mut next = cases.to_vec();
    let mut explicit_gamma_f = BTreeSet::new();
    for change in batch.changes {
        let col = change.key.column;
        let i = cases
            .iter()
            .position(|c| c.id == change.key.row.0)
            .ok_or("Загружение удалено")?;
        if !matches!(col, NAME | KIND | GAMMA_F | GAMMA_L) || value(&cases[i], col) != change.old {
            return Err("Загружение изменилось. Повторите редактирование");
        }
        let case = &mut next[i];
        match col {
            NAME => case.name = change.new,
            KIND => {
                case.kind = LoadType::ALL
                    .into_iter()
                    .find(|k| k.label() == change.new)
                    .ok_or("Неизвестный тип загружения")?
            }
            GAMMA_F | GAMMA_L => {
                let n = mini_fem::numeric::parse(&change.new)
                    .filter(|n| (0.0..=100.).contains(n))
                    .ok_or("Коэффициент должен быть от 0 до 100")?;
                if col == GAMMA_F {
                    explicit_gamma_f.insert(case.id);
                    case.gamma_f = n
                } else {
                    case.gamma_l = n
                }
            }
            _ => unreachable!(),
        }
    }
    let mut inverse = Batch::default();
    for (a, b) in cases.iter_mut().zip(next.iter_mut()) {
        if new_edit && a.kind != b.kind && b.kind == LoadType::SelfWeight {
            // A pasted coefficient takes precedence over the type's default.
            if !explicit_gamma_f.contains(&b.id) {
                b.gamma_f = 1.1;
            }
            b.gamma_l = 1.;
        }
        for column in [NAME, KIND, GAMMA_F, GAMMA_L] {
            let old = value(b, column);
            let new = value(a, column);
            if old != new {
                inverse
                    .changes
                    .push(rconcrete_egui_data_editor::controlled::Change {
                        key: CellKey {
                            row: RowId(a.id),
                            column,
                        },
                        old,
                        new,
                    });
            }
        }
        *a = b.clone();
    }
    Ok(inverse)
}

impl Editors {
    pub(super) fn show(&mut self, app: &mut App, ui: &mut egui::Ui, sidebar: bool) {
        // Each visible editor needs a stable scope and its own selection and draft.
        let (grid, name_width, type_width) = if sidebar {
            (&mut self.sidebar, 110., 100.)
        } else {
            (
                &mut self.window,
                (ui.available_width() * 0.47 - 100.).clamp(120., 340.),
                140.,
            )
        };
        if ui
            .add_enabled(!app.input_locked, egui::Button::new("Добавить загружение"))
            .clicked()
        {
            app.load_cases.push(LoadCase::new(app.next_load));
            app.next_load += 1;
        }
        let source = Cases {
            by_id: app.load_cases.iter().map(|c| (RowId(c.id), c)).collect(),
            protected: if app.loads_locked {
                app.contours
                    .iter()
                    .filter_map(|c| c.load.as_ref().map(|l| l.case_id))
                    .collect()
            } else {
                BTreeSet::new()
            },
            locked: app.input_locked,
        };
        let mut rows: Vec<_> = app.load_cases.iter().map(|c| RowId(c.id)).collect();
        if let Some((col, order)) = grid.view.sort {
            rows.sort_by(|a, b| {
                let (a, b) = (source.by_id[a], source.by_id[b]);
                let cmp = match col {
                    GAMMA_F => a.gamma_f.total_cmp(&b.gamma_f),
                    GAMMA_L => a.gamma_l.total_cmp(&b.gamma_l),
                    _ => value(a, col).cmp(&value(b, col)),
                };
                if order == Direction::Ascending {
                    cmp
                } else {
                    cmp.reverse()
                }
            });
        }
        let kinds = LoadType::ALL.map(|k| k.label().to_owned()).to_vec();
        let mut columns = [
            Column::new(NAME, "Имя", ColumnType::Text),
            Column::new(KIND, "Тип", ColumnType::Select(kinds)),
            Column::new(GAMMA_F, "γf", ColumnType::Number),
            Column::new(GAMMA_L, "γl", ColumnType::Number),
        ];
        for (c, width) in columns.iter_mut().zip([name_width, type_width, 62., 62.]) {
            c.settings.width = width;
            c.settings.required = c.id != NAME;
            if matches!(c.id, GAMMA_F | GAMMA_L) {
                c.settings.description = if c.id == GAMMA_F {
                    "Коэффициент надёжности по нагрузке"
                } else {
                    "Коэффициент длительности"
                }
                .into();
                c.settings.min = Some(0.);
                c.settings.max = Some(100.);
            }
        }
        grid.marked.retain(|row| source.by_id.contains_key(row));
        grid.show_toolbar = false;
        grid.permissions.edit = !app.input_locked;
        grid.set_compact(true);
        grid.set_max_height(Some(if sidebar {
            320.
        } else {
            ui.available_height().max(80.)
        }));
        if grid.actions.is_empty() {
            let mut remove = RowAction::new("remove", "−");
            remove.tooltip = "Удалить загружение".into();
            remove.width = 40.;
            grid.actions.push(remove);
        }
        let out = grid.show(
            ui,
            "shared_load_cases",
            View {
                rows: &rows,
                columns: &columns,
                source: &source,
            },
        );
        self.keyboard |= out.owns_keyboard;
        let remove = out.requests.iter().find_map(|req| match req {
            Request::Action { row, id, .. } if source.action_enabled(*row, id) => Some(row.0),
            _ => None,
        });
        drop(source);
        for req in out.requests {
            let new_edit = matches!(&req, Request::Edit(_));
            let (batch, undo) = match req {
                Request::Sort(col, order) => {
                    grid.view.sort = order.map(|o| (col, o));
                    continue;
                }
                _ if app.input_locked => continue,
                Request::Edit(b) => (b, false),
                Request::Undo => {
                    let Some(b) = self.undo.pop() else { continue };
                    (b, true)
                }
                Request::Redo => {
                    let Some(b) = self.redo.pop() else { continue };
                    (b, false)
                }
                _ => continue,
            };
            match apply(&mut app.load_cases, batch, new_edit) {
                Ok(inverse) if !inverse.changes.is_empty() => {
                    if new_edit {
                        self.redo.clear();
                    }
                    let history = if undo { &mut self.redo } else { &mut self.undo };
                    if history.len() >= 100 {
                        history.remove(0);
                    }
                    history.push(inverse);
                }
                Ok(_) => {}
                Err(message) => grid.reject(message),
            }
        }
        if let Some(id) = remove {
            app.request_delete_load_case(id);
            if !app.load_cases.iter().any(|case| case.id == id) {
                self.undo.clear();
                self.redo.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn atomic_edits_follow_case_ids_and_undo_self_weight_defaults() {
        let mut cases = [LoadCase::new(90), LoadCase::new(4)];
        cases[0].kind = LoadType::Temporary;
        cases[0].gamma_l = 0.4;
        cases[1].gamma_f = 1.2;
        let change = |row, col, from: &str, to: &str| Change {
            key: CellKey {
                row: RowId(row),
                column: col,
            },
            old: from.into(),
            new: to.into(),
        };
        let mut batch = Batch::default();
        batch.changes.push(change(
            90,
            KIND,
            LoadType::Temporary.label(),
            LoadType::SelfWeight.label(),
        ));
        batch.changes.push(change(4, GAMMA_F, "1.2", "NaN"));
        assert!(apply(&mut cases, batch.clone(), true).is_err());
        assert!(cases[0].kind == LoadType::Temporary);
        batch.changes[1].new = "1,4".into();
        let inverse = apply(&mut cases, batch, true).unwrap();
        assert_eq!(cases[0].gamma_f, 1.1);
        assert_eq!(cases[0].gamma_l, 1.);
        assert_eq!(cases[1].gamma_f, 1.4);
        let mut manual = Batch::default();
        manual.changes.push(change(90, GAMMA_F, "1.1", "1,15"));
        let undo_manual = apply(&mut cases, manual, true).unwrap();
        assert_eq!(cases[0].gamma_f, 1.15);
        apply(&mut cases, undo_manual, false).unwrap();
        cases.reverse();
        let redo = apply(&mut cases, inverse, false).unwrap();
        assert_eq!(cases[1].gamma_f, 1.);
        assert_eq!(cases[1].gamma_l, 0.4);
        assert_eq!(cases[0].gamma_f, 1.2);
        cases[0].gamma_f = 1.1;
        assert!(apply(&mut cases, redo, false).is_err());
        assert!(cases[1].kind == LoadType::Temporary);
        let mut paste = Batch::default();
        paste.changes.push(change(90, GAMMA_F, "1", "1.25"));
        paste.changes.push(change(
            90,
            KIND,
            LoadType::Temporary.label(),
            LoadType::SelfWeight.label(),
        ));
        apply(&mut cases, paste, true).unwrap();
        assert_eq!(cases[1].gamma_f, 1.25);
    }
    #[test]
    fn shared_grid_displays_cases_without_reordering_the_model() {
        let mut app = App::default();
        app.load_cases = vec![LoadCase::new(72), LoadCase::new(15)];
        app.load_cases[0].name = "Кровля".into();
        app.load_cases[1].name = "Ветер".into();
        let mut editors = Editors::default();
        editors.window.view.sort = Some((NAME, Direction::Ascending));
        let ctx = egui::Context::default();
        for _ in 0..3 {
            let out = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800., 400.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| editors.show(&mut app, ui, false));
                },
            );
            let y = |name: &str| {
                out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == name => Some(t.pos.y),
                    _ => None,
                })
            };
            if let (Some(a), Some(b)) = (y("Кровля"), y("Ветер")) {
                assert!(a > b);
                assert_eq!(app.load_cases[0].id, 72);
                return;
            }
        }
        panic!("No visible load cases");
    }
}
