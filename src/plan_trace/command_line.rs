use super::*;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Command {
    Move,
    Copy,
    CopyProperties,
    Rotate,
    Scale,
    ScaleReference,
    Join,
    Split,
    RemoveVertices,
    Fillet,
    Offset,
    Area(contour_edit::BooleanOp),
    Erase,
    Undo,
    Properties,
    Fit,
    Create(Kind),
    Moment,
}

use contour_edit::BooleanOp;

const EDIT: &[(Command, &str, &str)] = &[
    (Command::Move, "MOVE", "Переместить"),
    (Command::Copy, "COPY", "Копировать"),
    (Command::CopyProperties, "MATCHPROP", "Копировать свойства"),
    (Command::Rotate, "ROTATE", "Повернуть"),
    (Command::Scale, "SCALE", "Масштаб"),
    (Command::ScaleReference, "SCALEREF", "Масштаб по отрезку"),
    (Command::Join, "JOIN", "Объединить"),
    (Command::Split, "EXPLODE", "Разбить"),
    (Command::RemoveVertices, "DELVERTEX", "Удалить вершины"),
    (Command::Fillet, "FILLET", "Фаска"),
    (Command::Offset, "OFFSET", "Смещение"),
    (
        Command::Area(BooleanOp::Union),
        "UNION",
        "Объединение площадей",
    ),
    (
        Command::Area(BooleanOp::Intersection),
        "INTERSECT",
        "Пересечение площадей",
    ),
    (
        Command::Area(BooleanOp::Difference),
        "SUBTRACT",
        "Разность площадей",
    ),
    (Command::Area(BooleanOp::Xor), "XOR", "Исключение площадей"),
    (Command::Erase, "ERASE", "Удалить"),
    (Command::Undo, "UNDO", "Отменить"),
];

const CREATE: &[(Command, &str, &str)] = &[
    (Command::Create(Kind::Slab), "SLAB", "Плита"),
    (Command::Create(Kind::Hole), "HOLE", "Отверстие"),
    (Command::Create(Kind::Support), "WALL", "Стена"),
    (
        Command::Create(Kind::WallOpening),
        "WALLOPENING",
        "Отверстие в стене",
    ),
    (Command::Create(Kind::Beam), "BEAM", "Балка"),
    (Command::Create(Kind::Column), "COLUMN", "Колонна"),
    (
        Command::Create(Kind::Auxiliary),
        "LINE",
        "Вспомогательная линия",
    ),
    (Command::Create(Kind::Axis), "AXIS", "Ось"),
    (
        Command::Create(Kind::Triangulation),
        "MESHLINE",
        "Ограничение триангуляции",
    ),
    (
        Command::Create(Kind::MeshRegion),
        "MESHREGION",
        "Область КЭ",
    ),
    (
        Command::Create(Kind::Punching),
        "SUMAREA",
        "Область суммирования",
    ),
    (Command::Create(Kind::Foundation), "FOUNDATION", "Основание"),
    (Command::Create(Kind::Space), "SPACE", "Пространство"),
    (
        Command::Create(Kind::Restraint),
        "LINESUPPORT",
        "Линейная опора",
    ),
    (
        Command::Create(Kind::PointRestraint),
        "POINTSUPPORT",
        "Точечная опора",
    ),
    (Command::Create(Kind::RigidLink), "RIGIDLINK", "АЖТ"),
    (
        Command::Create(Kind::LoadPoint),
        "POINTLOAD",
        "Сосредоточенная нагрузка",
    ),
    (
        Command::Create(Kind::LoadLine),
        "LINELOAD",
        "Линейная нагрузка",
    ),
    (
        Command::Create(Kind::LoadArea),
        "AREALOAD",
        "Распределенная нагрузка",
    ),
    (
        Command::Create(Kind::LoadHole),
        "LOADHOLE",
        "Отверстие нагрузки",
    ),
    (Command::Moment, "MOMENT", "Сосредоточенный момент"),
];

const VIEW: &[(Command, &str, &str)] = &[
    (Command::Properties, "PROPERTIES", "Свойства"),
    (Command::Fit, "FIT", "Вписать"),
];

fn command_entries() -> impl Iterator<Item = &'static (Command, &'static str, &'static str)> {
    [EDIT, CREATE, VIEW].into_iter().flatten()
}

impl Command {
    pub(super) fn label(self) -> &'static str {
        command_entries().find(|entry| entry.0 == self).unwrap().2
    }

    fn parse(input: &str) -> Option<Self> {
        let input = input.replace('ё', "е");
        let english = input.trim_start_matches('_');
        command_entries()
            .find(|(_, en, ru)| {
                en.eq_ignore_ascii_case(english) || ru.to_lowercase().replace('ё', "е") == input
            })
            .map(|entry| entry.0)
            .or(match input.as_str() {
                "перенести" => Some(Self::Move),
                "масштабировать" => Some(Self::Scale),
                "скруглить" => Some(Self::Fillet),
                _ => None,
            })
    }

    fn needs_selection(self) -> bool {
        matches!(
            self,
            Self::Move
                | Self::Copy
                | Self::Rotate
                | Self::Scale
                | Self::ScaleReference
                | Self::Join
                | Self::Split
                | Self::RemoveVertices
                | Self::Erase
                | Self::Area(_)
        )
    }
}

#[derive(Default)]
pub(super) struct State {
    input: String,
    history: VecDeque<String>,
    expanded: bool,
    selecting: Option<Command>,
    last: Option<Command>,
    canvas: Option<egui::Id>,
}

fn parse_point(text: &str, base: Option<Point>) -> Result<Point, &'static str> {
    let (point, offset) = match text.trim().strip_prefix('@') {
        Some(point) => (point.trim(), base.ok_or("Сначала укажите базовую точку")?),
        None => (text.trim(), [0.; 2]),
    };
    // A pair separated by spaces accepts decimal commas. A comma between
    // coordinates uses decimal points, as in the CAD convention.
    let single = |s: &str| s.trim().split_whitespace().count() == 1;
    let comma = point
        .split_once(',')
        .filter(|(a, b)| !b.contains(',') && single(a) && single(b));
    let fields = if let Some((a, b)) = point.split_once(';').or(comma) {
        [a.trim(), b.trim()]
    } else {
        let mut parts = point.split_whitespace();
        let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err("Введите пару координат в мм, например 1200,500 или @1000,0");
        };
        [a, b]
    };
    let mut result = offset;
    for (value, field) in result.iter_mut().zip(fields) {
        *value += mini_fem::numeric::parse(field).ok_or("Некорректные координаты")?;
        if !value.is_finite() {
            return Err("Координаты должны быть конечными");
        }
    }
    Ok(result)
}

fn enter_pressed(input: &egui::InputState) -> bool {
    input.events.iter().any(|event| {
        matches!(event, egui::Event::Key {
            key: egui::Key::Enter, pressed: true, repeat: false, modifiers, ..
        } if *modifiers == egui::Modifiers::NONE)
    })
}

impl App {
    pub(super) fn note_command(&mut self, command: Command) {
        self.command_line.selecting = None;
        self.command_line.last = Some(command);
        self.command_log(command.label());
    }

    pub(super) fn note_command_canvas(&mut self, id: egui::Id) {
        self.command_line.canvas = Some(id);
    }

    pub(super) fn command_log(&mut self, message: impl Into<String>) {
        const LIMIT: usize = 100;
        if self.command_line.history.len() == LIMIT {
            self.command_line.history.pop_front();
        }
        self.command_line.history.push_back(message.into());
    }

    pub(super) fn command_point_log(&mut self, label: &str, point: Point) {
        let [x, y] = point.map(|value| {
            format!("{value:.3}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        });
        self.command_log(format!("{label} · {x}, {y} мм"));
    }

    fn command_idle(&self) -> bool {
        self.mode.is_none()
            && self.drag.is_none()
            && self.scaling_op.is_none()
            && self.clipboard_op.is_none()
            && self.cad_edit.operation.is_none()
            && self.property_copy.is_none()
            && !self.measurements.active
            && !self.grid_pick_origin
            && self.editing_views.pick_origin.is_none()
            && self.reuse_mode.is_none()
            && self.arc_placement.is_none()
    }

    pub(super) fn command_ready(&self) -> bool {
        self.command_idle()
            && !self.input_locked
            && self.analysis_job.is_none()
            && self.mesh_job.is_none()
    }

    pub(super) fn command_active(&self, command: Command) -> bool {
        self.command_line.selecting == Some(command)
            || match command {
                Command::Move => self.command_move_base().is_some(),
                Command::Copy => self.command_copy_base().is_some(),
                Command::CopyProperties => self.property_copy.is_some(),
                Command::Rotate => self.command_scaling_mode() == Some(scaling::Mode::Rotate),
                Command::Scale => self.command_scaling_mode() == Some(scaling::Mode::Factor),
                Command::ScaleReference => {
                    self.command_scaling_mode() == Some(scaling::Mode::Reference)
                }
                Command::Fillet => self.cad_tool() == Some(contour_edit::Tool::Fillet),
                Command::Offset => self.cad_tool() == Some(contour_edit::Tool::Offset),
                Command::RemoveVertices => {
                    self.cad_tool() == Some(contour_edit::Tool::RemoveVertices)
                }
                _ => false,
            }
    }

    fn command_has_selection(&self, command: Command) -> bool {
        if matches!(command, Command::Join | Command::Area(_)) {
            return self.selection_ids.len()
                + usize::from(
                    self.selected
                        .is_some_and(|id| !self.selection_ids.contains(&id)),
                )
                >= 2;
        }
        self.selected.is_some()
            || !self.selection_ids.is_empty()
            || (matches!(
                command,
                Command::Move
                    | Command::Rotate
                    | Command::Scale
                    | Command::ScaleReference
                    | Command::Erase
            ) && (self.selected_underlay.is_some()
                || !self.underlay_selection.is_empty()
                || !self.measurements.selected.is_empty()))
    }

    pub(super) fn request_edit_command(&mut self, command: Command) {
        self.prune_selection();
        if self.command_idle() && matches!(command, Command::Properties | Command::Fit) {
            self.command_line.selecting = None;
            self.note_command(command);
            if command == Command::Fit {
                if self.spatial.enabled {
                    self.spatial.fit_view();
                } else {
                    self.fit = true;
                }
            } else if !self.command_has_selection(Command::Erase)
                && self.fe_selection.items.is_empty()
            {
                self.command_log("Выберите объекты или конечные элементы");
            } else {
                self.open_properties_window();
            }
            return;
        }
        if !self.command_ready() {
            self.command_log("Завершите текущую операцию и проверьте блокировку исходных данных.");
            return;
        }
        if !command.needs_selection() || self.command_has_selection(command) {
            self.command_line.selecting = None;
            match command {
                Command::Move => self.begin_scaling(scaling::Mode::Move),
                Command::Rotate => self.begin_scaling(scaling::Mode::Rotate),
                Command::Scale => self.begin_scaling(scaling::Mode::Factor),
                Command::ScaleReference => self.begin_scaling(scaling::Mode::Reference),
                Command::Copy => self.copy_base_command(),
                Command::CopyProperties => self.begin_copy_properties(),
                Command::Fillet => self.cad_begin(contour_edit::Tool::Fillet),
                Command::Offset => self.cad_begin(contour_edit::Tool::Offset),
                Command::RemoveVertices => self.cad_begin(contour_edit::Tool::RemoveVertices),
                Command::Join | Command::Split | Command::Area(_) => self.run_cad_command(command),
                Command::Create(kind) => self.start_creation_command(kind, false),
                Command::Moment => self.start_creation_command(Kind::LoadPoint, true),
                Command::Erase => {
                    self.note_command(command);
                    self.remove();
                    self.command_log(self.status.clone());
                }
                Command::Undo => {
                    self.note_command(command);
                    self.undo();
                }
                Command::Properties | Command::Fit => unreachable!(),
            }
            if matches!(
                command,
                Command::Move
                    | Command::Rotate
                    | Command::Scale
                    | Command::ScaleReference
                    | Command::Copy
                    | Command::CopyProperties
                    | Command::Fillet
                    | Command::Offset
                    | Command::RemoveVertices
            ) && !self.command_active(command)
            {
                self.command_log(self.status.clone());
            }
        } else if self.command_line.selecting != Some(command) {
            self.command_line.selecting = Some(command);
            self.command_line.last = Some(command);
            self.command_log(format!("{} · выберите объекты", command.label()));
        }
    }

    fn start_creation_command(&mut self, kind: Kind, moment: bool) {
        if kind.is_restraint() && !self.building.enabled {
            self.command_log("Для расчётных опор включите режим здания");
        } else if self.load.is_some() {
            self.command_log("Дождитесь импорта подложки");
        } else if kind.is_load() && kind != Kind::LoadHole && !self.show_loads {
            self.command_log("Включите показ нагрузок");
        } else {
            self.begin_with_moment(kind, moment);
            if self.mode != Some(kind) {
                self.command_log(self.status.clone());
            } else {
                self.ribbon_tab = RibbonTab::Create;
            }
        }
    }

    pub(super) fn note_sketch_command(&mut self, kind: Kind, moment: bool) {
        self.note_command(if moment {
            Command::Moment
        } else {
            Command::Create(kind)
        });
    }

    fn active_sketch_command(&self) -> bool {
        self.mode.is_some_and(|kind| {
            let command = if kind == Kind::LoadPoint && self.new_load_moment {
                Command::Moment
            } else {
                Command::Create(kind)
            };
            self.command_line.last == Some(command)
        })
    }

    fn command_prompt(&self) -> &str {
        if let Some(prompt) = self.property_copy_prompt() {
            return prompt;
        }
        if self.command_line.selecting.is_some() {
            return "Выберите объекты и нажмите Enter";
        }
        if let Some(base) = self
            .command_move_base()
            .or_else(|| self.command_copy_base())
        {
            let view = self.editing_views.active.is_some();
            return match (base.is_some(), view) {
                (false, false) => "Базовая точка X,Y в мм",
                (false, true) => "Базовая точка U,V в плоскости вида, мм",
                (true, false) => "Точка назначения X,Y или @ΔX,ΔY в мм",
                (true, true) => "Точка назначения U,V или @ΔU,ΔV в мм",
            };
        }
        if self.active_sketch_command()
            || self.cad_edit.operation.is_some()
            || self.scaling_op.is_some()
        {
            return &self.status;
        }
        "Введите команду · ? — список команд"
    }

    pub(super) fn cancel_command(&mut self) {
        if self.command_line.selecting.take().is_some()
            || self.command_move_base().is_some()
            || self.command_copy_base().is_some()
            || self.property_copy.is_some()
            || self.cad_edit.operation.is_some()
            || self.scaling_op.is_some()
            || self.active_sketch_command()
        {
            self.command_log("Команда завершена");
        }
        self.property_copy = None;
    }

    pub(super) fn command_keys(&mut self, ctx: &egui::Context) {
        if (self.command_active(Command::Move)
            || self.command_active(Command::Copy)
            || self.command_active(Command::CopyProperties))
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.cancel();
        } else if (self.command_line.selecting.is_some()
            || self.command_copy_base().flatten().is_some()
            || (self.command_line.last.is_some()
                && self.command_idle()
                && ctx.memory(|m| {
                    m.focused()
                        .is_none_or(|id| Some(id) == self.command_line.canvas)
                })))
            && ctx.input_mut(|i| {
                enter_pressed(i) && i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
            })
        {
            self.submit_command(ctx, "");
        }
    }

    fn submit_command(&mut self, ctx: &egui::Context, input: &str) {
        let input = input.trim();
        if input.is_empty() {
            if let Some(command) = self.command_line.selecting {
                self.request_edit_command(command);
            } else if self.command_copy_base().flatten().is_some() {
                self.cancel_command();
                self.clipboard_op = None;
                self.editing_views.copy_delta = None;
            } else if self.cad_edit.operation.take().is_some() {
                self.command_log("Команда завершена");
            } else if self.active_sketch_command() {
                self.finish();
            } else if let Some(command) = self.command_line.last.filter(|_| self.command_idle()) {
                self.request_edit_command(command);
            }
            return;
        }
        let name = input
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if matches!(name.as_str(), "?" | "справка" | "help" | "_help") {
            self.command_help();
            return;
        }
        if let Some(base) = self.command_move_base() {
            match parse_point(input, base) {
                Ok(point) => self.accept_move_point(point),
                Err(error) => self.command_log(error),
            }
            return;
        }
        if let Some(base) = self.command_copy_base() {
            match parse_point(input, base) {
                Ok(point) => self.accept_typed_copy_point(ctx, point),
                Err(error) => self.command_log(error),
            }
            return;
        }
        if self.active_sketch_command() {
            if self.spatial.enabled {
                self.command_log("В 3D укажите точки построения на схеме");
            } else if self.axis_grid.active || self.triangulation_grid.active {
                self.command_log("Укажите базовую точку сетки на схеме");
            } else {
                match parse_point(input, self.draft.last().copied()) {
                    Ok(point) => {
                        let closes = self.draft.len() >= 3 && self.draft.first() == Some(&point);
                        self.sketch_click(point, closes);
                    }
                    Err(error) => self.command_log(error),
                }
            }
        } else if let Some(command) = Command::parse(&name) {
            self.request_edit_command(command);
        } else {
            self.command_log(format!("Неизвестная команда «{input}». Список команд: ?"));
        }
    }

    fn command_help(&mut self) {
        self.command_line.expanded = true;
        for (title, entries) in [
            ("Редактирование", EDIT),
            ("Создание", CREATE),
            ("Вид", VIEW),
        ] {
            self.command_log(title);
            for (_, en, ru) in entries {
                self.command_log(format!("{en} · {ru}"));
            }
        }
        self.command_log("Enter — повтор команды · Esc — завершение операции");
    }

    pub(super) fn command_line_panel(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        let panel_id = egui::Id::unique("fem_command_input");
        // Separate panel IDs keep the expanded height when the history is closed.
        let panel = if self.command_line.expanded {
            egui::Panel::bottom("fem_command_line_expanded")
                .resizable(true)
                .default_size(132.)
                .size_range(60. ..=(root.available_rect_before_wrap().height() * 0.7).max(60.))
        } else {
            egui::Panel::bottom("fem_command_line")
        };
        panel.show(root, |ui| {
            if self.command_line.expanded {
                let available = ui.available_height();
                ui.set_min_height(available);
                // Allow for egui's row rounding without growing the panel each frame.
                let command_row = ui.spacing().interact_size.y + ui.spacing().item_spacing.y + 2.;
                egui::ScrollArea::vertical()
                    .max_height((available - command_row).max(0.))
                    .min_scrolled_height(0.)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.command_line.history {
                            ui.label(line);
                        }
                    });
            } else if let Some(line) = self.command_line.history.back() {
                ui.add(egui::Label::new(line).truncate());
            }
            let prompt = if self.command_line.selecting.is_none() && self.command_idle() {
                self.command_line.last.map_or_else(
                    || self.command_prompt().to_owned(),
                    |last| format!("? — список команд · Enter — повторить «{}»", last.label()),
                )
            } else {
                self.command_prompt().to_owned()
            };
            ui.horizontal(|ui| {
                let hint = if self.command_line.expanded {
                    "Свернуть историю команд"
                } else {
                    "Развернуть историю команд"
                };
                let toggle = ui
                    .toggle_value(
                        &mut self.command_line.expanded,
                        "\u{a0}\u{a0}\u{a0}\u{a0}Команды",
                    )
                    .on_hover_text(hint);
                let icon_center = Pos2::new(toggle.rect.left() + 9., toggle.rect.center().y);
                let arrow = if self.command_line.expanded {
                    [[-3., -1.5], [3., -1.5], [0., 2.]]
                } else {
                    [[-1.5, -3.], [-1.5, 3.], [2., 0.]]
                };
                ui.painter().add(egui::Shape::convex_polygon(
                    arrow.map(|[x, y]| icon_center + Vec2::new(x, y)).to_vec(),
                    ui.style().interact(&toggle).fg_stroke.color,
                    Stroke::NONE,
                ));
                if toggle.changed() {
                    ui.ctx().request_repaint();
                }
                let enabled = !self.generator.open && self.pdf_choice.is_none();
                let enter = ui.input(enter_pressed);
                let response = ui.add_enabled(
                    enabled,
                    egui::TextEdit::singleline(&mut self.command_line.input)
                        .id(panel_id)
                        .desired_width(ui.available_width())
                        .hint_text(prompt),
                );
                if response.has_focus()
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    self.command_line.input.clear();
                    self.cancel();
                    response.surrender_focus();
                } else if enabled && enter && (response.lost_focus() || response.has_focus()) {
                    let input = std::mem::take(&mut self.command_line.input);
                    self.submit_command(ctx, &input);
                    if self.command_line.selecting.is_some() {
                        response.surrender_focus();
                    } else if self.command_move_base().is_some()
                        || self.command_copy_base().is_some()
                        || (self.active_sketch_command() && !self.spatial.enabled)
                    {
                        response.request_focus();
                    }
                    ctx.request_repaint();
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_accept_absolute_and_relative_inputs_and_reject_extra_components() {
        assert_eq!(parse_point("1200,500", None), Ok([1200., 500.]));
        assert_eq!(parse_point("@2,5; -3.25", Some([10., 20.])), Ok([12.5, 16.75]));
        assert_eq!(parse_point("12.5, -3", None), Ok([12.5, -3.]));
        assert_eq!(parse_point("12,5 -3,25", None), Ok([12.5, -3.25]));
        assert_eq!(parse_point("12,5; -3,25", None), Ok([12.5, -3.25]));
        assert_eq!(parse_point("@2,-3", Some([10., 20.])), Ok([12., 17.]));
        assert!(parse_point("@2,-3", None).is_err());
        assert!(parse_point("1,2 3 4", None).is_err());
        assert!(parse_point("NaN,0", None).is_err());
    }

    #[test]
    fn create_join_split_and_undo_use_the_existing_tools() {
        let mut app = App::default();
        app.repeat_sketch = false;
        let ctx = egui::Context::default();
        let _ = crate::plan_trace::headless::pass(&ctx, Default::default(), |ctx| {
            app.submit_command(ctx, "_LiNe");
            app.submit_command(ctx, "0,0");
            app.submit_command(ctx, "@1000,0");
            app.submit_command(ctx, "");
            let first = app.contours[0].id;
            app.submit_command(ctx, ""); // Repeat LINE.
            app.sketch_click([1000., 0.], false);
            app.submit_command(ctx, "1000,1000");
            app.submit_command(ctx, "");
            let second = app.contours[1].id;
            app.submit_command(ctx, "ОБЪЕДИНИТЬ"); // One object is preselected.
            assert!(app.command_active(Command::Join));
            app.select_ids([first, second], egui::Modifiers::NONE);
            app.submit_command(ctx, "");
            assert_eq!(app.contours.len(), 1);
            assert_eq!(app.contours[0].points.len(), 3);

            app.submit_command(ctx, "EXPLODE");
            assert_eq!(app.contours.len(), 2);
            app.submit_command(ctx, "UNDO");
            assert_eq!(app.contours.len(), 1);
            assert_eq!(app.contours[0].points.len(), 3);

            app.submit_command(ctx, "FILLET");
            assert!(app.command_active(Command::Fillet));
            assert_eq!(
                app.command_prompt(),
                "Фаска: выберите первый прямой сегмент"
            );
            app.submit_command(ctx, "");
            assert!(app.cad_edit.operation.is_none());

            app.submit_command(ctx, "?");
            assert!(app.command_line.expanded);
            assert!(app.command_line.last == Some(Command::Fillet));
            assert!(app
                .command_line
                .history
                .iter()
                .any(|line| line == "MOMENT · Сосредоточенный момент"));
            app.input_locked = true;
            app.submit_command(ctx, "ERASE");
            assert_eq!(app.contours.len(), 1);
            app.fit = false;
            app.submit_command(ctx, "Вписать");
            assert!(app.fit);
        });
    }

    #[test]
    fn history_keeps_the_expanded_panel_height_after_collapsing() {
        let mut app = App::default();
        let ctx = egui::Context::default();
        let mut ids = None;
        let _ = crate::plan_trace::headless::ui(&ctx, Default::default(), |root| {
            ids = Some((
                root.make_persistent_id("fem_command_line_expanded"),
                root.make_persistent_id("fem_command_line"),
            ));
        });
        let (expanded, collapsed) = ids.unwrap();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(960., 640.));
        let height = |id| egui::panel::PanelState::load(&ctx, id).unwrap().size().y;
        ctx.data_mut(|data| {
            data.insert_persisted(
                expanded,
                egui::panel::PanelState {
                    outer_rect: Rect::from_min_size(Pos2::new(0., 425.), Vec2::new(960., 215.)),
                },
            );
        });
        for show in [true; 12].into_iter().chain([false, true]) {
            app.command_line.expanded = show;
            let _ = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |root| app.command_line_panel(root),
            );
            if show {
                assert!((height(expanded) - 215.).abs() <= 2.);
            } else {
                assert!(height(collapsed) < 60.);
            }
        }
    }

    #[test]
    fn move_and_copy_share_typed_and_picked_points_and_history() {
        let mut app = App::default();
        let beam: Contour = serde_json::from_value(serde_json::json!({
            "id": 1, "kind": "Beam", "support_open": true,
            "points": [[0., 0.], [1000., 0.]], "curves": []
        }))
        .unwrap();
        app.contours = vec![beam];
        let ctx = egui::Context::default();
        let _ = crate::plan_trace::headless::pass(&ctx, Default::default(), |ctx| {
            app.submit_command(ctx, "MOVE");
            assert_eq!(app.command_prompt(), "Выберите объекты и нажмите Enter");
            app.select_only(Some(1));
            app.submit_command(ctx, "");
            app.accept_move_point([0., 0.]); // Same path as a canvas click.
            app.submit_command(ctx, "@400,500");
            assert_eq!(app.contours[0].points[0], [400., 500.]);
            assert!(app
                .command_line
                .history
                .iter()
                .any(|s| s == "Базовая точка · 0, 0 мм"));
            assert!(app
                .command_line
                .history
                .iter()
                .any(|s| s == "Перемещено в · 400, 500 мм"));

            app.select_only(Some(1));
            app.request_edit_command(Command::Copy); // Same path as the ribbon button.
            app.submit_command(ctx, "400,500");
            app.submit_command(ctx, "@0,2000");
            assert_eq!(app.contours[0].points[0], [400., 500.]);
            assert_eq!(app.contours[1].points[0], [400., 2500.]);
            assert_ne!(app.contours[0].id, app.contours[1].id);
            assert!(app
                .command_line
                .history
                .iter()
                .any(|s| s == "Точка вставки · 400, 2500 мм"));
        });
        let enter = || egui::RawInput {
            events: [false, true]
                .into_iter()
                .map(|pressed| egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect(),
            ..Default::default()
        };
        let canvas = egui::Id::unique("test_canvas");
        app.note_command_canvas(canvas);
        let _ = crate::plan_trace::headless::pass(&ctx, enter(), |ctx| {
            ctx.memory_mut(|m| m.request_focus(canvas));
            app.command_keys(ctx);
            assert!(app.clipboard_op.is_none());
            assert!(!ctx.input(|i| i.key_pressed(egui::Key::Enter)));
        });
        let _ = crate::plan_trace::headless::pass(&ctx, enter(), |ctx| {
            ctx.memory_mut(|m| m.request_focus(canvas));
            app.command_keys(ctx);
            assert_eq!(app.command_copy_base(), Some(None));
            assert_eq!(app.contours.len(), 2);
            app.cancel();
        });
        let _ = crate::plan_trace::headless::pass(&ctx, enter(), |ctx| {
            ctx.memory_mut(|m| m.request_focus(egui::Id::unique("test_sidebar_button")));
            app.command_keys(ctx);
            assert!(app.clipboard_op.is_none());
            assert!(ctx.input(|i| i.key_pressed(egui::Key::Enter)));
        });
        app.undo();
        assert_eq!(app.contours.len(), 1);
    }
}
