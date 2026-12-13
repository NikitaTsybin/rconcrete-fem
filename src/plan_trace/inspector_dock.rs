use super::*;

const MIN_COLUMN_WIDTH: f32 = 225.;

#[derive(Clone, Copy)]
pub(super) enum Inspector {
    Properties,
    DrawingFlags,
}
impl Inspector {
    const ALL: [Self; 2] = [Self::Properties, Self::DrawingFlags];
    fn title(self) -> &'static str {
        match self {
            Self::Properties => "Свойства",
            Self::DrawingFlags => "Флаги рисования",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Left,
    Right,
}
impl Side {
    const ALL: [Self; 2] = [Self::Left, Self::Right];
    fn open(self, app: &App) -> bool {
        match self {
            Self::Left => app.left_open,
            Self::Right => app.right_open,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Location {
    #[default]
    Floating,
    Beside(Side),
    Below(Side),
}

struct Drag {
    inspector: Inspector,
    point: Pos2,
    released: bool,
}

#[derive(Clone, Copy)]
struct Header {
    rect: Rect,
    layer: egui::LayerId,
    window_origin: Option<Pos2>,
}

struct Grab {
    inspector: Inspector,
    start: Pos2,
    point: Pos2,
    window_offset: Option<Vec2>,
    moved: bool,
}

#[derive(Default)]
pub(super) struct State {
    locations: [Location; 2],
    floating_positions: [Option<Pos2>; 2],
    sidebars: [Option<Rect>; 2],
    columns: [Option<Rect>; 2],
    below: [Option<Rect>; 2],
    split_ratios: [[Option<f32>; 2]; 2],
    column_widths: [f32; 2],
    headers: [Option<Header>; 2],
    grab: Option<Grab>,
    drag: Option<Drag>,
}
impl State {
    pub(super) fn column_reserve(&self) -> f32 {
        self.column_widths.iter().sum()
    }

    pub(super) fn docked(&self, inspector: Inspector) -> bool {
        self.locations[inspector as usize] != Location::Floating
    }
    pub(super) fn sidebar(&mut self, side: Side, rect: Rect) {
        self.sidebars[side as usize] = Some(rect);
    }
    pub(super) fn position_window<'a>(
        &mut self,
        inspector: Inspector,
        window: egui::Window<'a>,
    ) -> egui::Window<'a> {
        if let Some(pos) = self.floating_positions[inspector as usize].take() {
            window.current_pos(pos)
        } else {
            window
        }
    }
    pub(super) fn window_header(&mut self, inspector: Inspector, response: &egui::Response) {
        let bounds = response.rect;
        self.headers[inspector as usize] = Some(Header {
            rect: Rect::from_min_max(
                bounds.min + egui::vec2(26., 3.),
                egui::pos2(bounds.right() - 26., bounds.top() + 30.),
            ),
            layer: response.layer_id,
            window_origin: Some(bounds.min),
        });
    }

    fn docked_header(&mut self, inspector: Inspector, response: &egui::Response) {
        if response.drag_started_by(egui::PointerButton::Primary) {
            if let Some(start) = response.ctx.input(|input| input.pointer.press_origin()) {
                self.grab = Some(Grab {
                    inspector,
                    start,
                    point: start,
                    window_offset: None,
                    moved: false,
                });
                if let Some(point) = response.interact_pointer_pos() {
                    self.update_drag(point, false);
                }
            }
        }
    }

    fn detach(&mut self, inspector: Inspector, pos: Pos2) {
        let index = inspector as usize;
        self.locations[index] = Location::Floating;
        self.floating_positions[index] = Some(pos);
    }

    fn track_drag(&mut self, ctx: &egui::Context) {
        self.drag = None;
        let events = ctx.input(|input| input.events.clone());
        for event in events {
            match event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    ..
                } => {
                    self.grab = Inspector::ALL.into_iter().find_map(|inspector| {
                        let header = self.headers[inspector as usize]?;
                        (header.rect.contains(pos) && ctx.layer_id_at(pos) == Some(header.layer))
                            .then_some(Grab {
                                inspector,
                                start: pos,
                                point: pos,
                                window_offset: header.window_origin.map(|origin| pos - origin),
                                moved: false,
                            })
                    });
                }
                egui::Event::PointerMoved(pos) => self.update_drag(pos, false),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    ..
                } => {
                    self.update_drag(pos, true);
                    self.grab = None;
                }
                egui::Event::PointerGone | egui::Event::WindowFocused(false) => self.grab = None,
                _ => {}
            }
        }
        if self.drag.is_none() {
            if let Some(grab) = self.grab.as_ref().filter(|grab| grab.moved) {
                self.drag = Some(Drag {
                    inspector: grab.inspector,
                    point: grab.point,
                    released: false,
                });
            }
        }
        self.headers = [None; 2];
    }

    fn update_drag(&mut self, point: Pos2, released: bool) {
        let Some(grab) = &mut self.grab else {
            return;
        };
        grab.point = point;
        grab.moved |= grab.start.distance(point) > 4.;
        if grab.moved {
            if let Some(offset) = grab.window_offset {
                self.floating_positions[grab.inspector as usize] = Some(point - offset);
            }
            self.drag = Some(Drag {
                inspector: grab.inspector,
                point,
                released,
            });
        }
    }

    fn target(&self, point: Pos2) -> Option<(Location, Rect)> {
        for side in Side::ALL {
            let i = side as usize;
            if let Some(column) = self.columns[i].filter(|r| r.contains(point)) {
                return Some((Location::Beside(side), column));
            }
            let Some(sidebar) = self.sidebars[i] else {
                continue;
            };
            let lower = self.below[i].unwrap_or_else(|| {
                Rect::from_min_max(
                    egui::pos2(
                        sidebar.left(),
                        sidebar.bottom() - (sidebar.height() * 0.28).min(160.),
                    ),
                    sidebar.max,
                )
            });
            if lower.contains(point) {
                return Some((Location::Below(side), lower));
            }
            let edge = match side {
                Side::Left => Rect::from_min_max(
                    sidebar.min,
                    egui::pos2(sidebar.right() + 38., sidebar.bottom()),
                ),
                Side::Right => {
                    Rect::from_min_max(egui::pos2(sidebar.left() - 38., sidebar.top()), sidebar.max)
                }
            };
            if edge.contains(point) {
                let column = self.columns[i].unwrap_or_else(|| {
                    let x = if side == Side::Left {
                        sidebar.right()
                    } else {
                        sidebar.left() - MIN_COLUMN_WIDTH
                    };
                    Rect::from_min_size(
                        egui::pos2(x, sidebar.top()),
                        egui::vec2(MIN_COLUMN_WIDTH, sidebar.height()),
                    )
                });
                return Some((Location::Beside(side), column));
            }
        }
        None
    }

    pub(super) fn finish(&mut self, ctx: &egui::Context) {
        let Some(drag) = self.drag.take() else { return };
        let target = self.target(drag.point);
        if drag.released {
            let index = drag.inspector as usize;
            let previous = self.locations[index];
            self.locations[index] = target.map_or(Location::Floating, |(location, _)| location);
            if previous != Location::Floating && self.locations[index] == Location::Floating {
                self.detach(drag.inspector, drag.point - egui::vec2(38., 14.));
            }
            ctx.request_repaint();
        } else if let Some((_, rect)) = target {
            let rect = rect.intersect(ctx.content_rect()).shrink(2.);
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("inspector_dock_target"),
            ));
            let color = ctx.global_style().visuals.selection.stroke.color;
            painter.rect_filled(rect, 3., color.gamma_multiply(0.22));
            painter.rect_stroke(
                rect,
                3.,
                egui::Stroke::new(2., color),
                egui::StrokeKind::Inside,
            );
        } else if self.docked(drag.inspector) {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("inspector_dock_drag"),
            ));
            painter.text(
                drag.point + egui::vec2(12., 12.),
                egui::Align2::LEFT_TOP,
                drag.inspector.title(),
                egui::TextStyle::Button.resolve(&ctx.global_style()),
                ctx.global_style().visuals.text_color(),
            );
        }
    }
}

fn split_inspector_stack(ui: &egui::Ui, rect: Rect, saved_ratio: &mut Option<f32>) -> [Rect; 2] {
    let gap = 8.0_f32.min(rect.height());
    let content_height = rect.height() - gap;
    let min_height = 60.0_f32.min(content_height * 0.5);
    let clamp_height = |height: f32| height.clamp(min_height, content_height - min_height);
    let mut upper = clamp_height(content_height * saved_ratio.unwrap_or(0.5));
    let id = ui.make_persistent_id("inspector_splitter");
    let y = rect.top() + upper;
    let handle = Rect::from_min_max(
        egui::pos2(rect.left(), y),
        egui::pos2(rect.right(), y + gap),
    );
    let response = ui
        .interact(handle, id, egui::Sense::drag())
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical);
    if response.dragged_by(egui::PointerButton::Primary) && content_height > 0. {
        if let Some(pointer) = response.interact_pointer_pos() {
            upper = clamp_height(pointer.y - rect.top() - gap * 0.5);
            *saved_ratio = Some(upper / content_height);
        }
    }
    let y = rect.top() + upper;
    let stroke = if response.hovered() || response.dragged() {
        ui.visuals().widgets.hovered.fg_stroke
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke
    };
    ui.painter().hline(rect.x_range(), y + gap * 0.5, stroke);
    [
        Rect::from_min_max(rect.min, egui::pos2(rect.right(), y)),
        Rect::from_min_max(egui::pos2(rect.left(), y + gap), rect.max),
    ]
}

impl App {
    fn inspector_open(&self, inspector: Inspector) -> bool {
        match inspector {
            Inspector::Properties => self.properties.open,
            Inspector::DrawingFlags => self.drawing_flags_open,
        }
    }
    fn inspectors_at(&self, location: Location) -> Vec<Inspector> {
        Inspector::ALL
            .into_iter()
            .filter(|&inspector| {
                self.inspector_open(inspector)
                    && self.inspector_dock.locations[inspector as usize] == location
            })
            .collect()
    }
    pub(super) fn prepare_inspector_docks(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        self.inspector_dock.track_drag(ctx);
        self.inspector_dock.sidebars = [None; 2];
        self.inspector_dock.columns = [None; 2];
        self.inspector_dock.below = [None; 2];
        // A collapsed sidebar has no lower pane. Keep its inspectors in a
        // separate column without changing their saved docking locations.
        let required = Side::ALL.map(|side| {
            !side.open(self)
                && (!self.inspectors_at(Location::Beside(side)).is_empty()
                    || !self.inspectors_at(Location::Below(side)).is_empty())
        });
        let beside = Side::ALL
            .map(|side| side.open(self) && !self.inspectors_at(Location::Beside(side)).is_empty());
        let count = required.iter().filter(|&&v| v).count() as f32;
        let main =
            (if self.left_open { 280. } else { 36. }) + if self.right_open { 340. } else { 36. };
        let space = root.available_rect_before_wrap().width() - reserved_canvas_width(ctx);
        let fit_beside = space - main
            >= MIN_COLUMN_WIDTH * (count + beside.iter().filter(|&&v| v).count() as f32);
        let width = ((space - 72.) / count.max(1.)).clamp(0., MIN_COLUMN_WIDTH);
        self.inspector_dock.column_widths = std::array::from_fn(|i| {
            if required[i] || (beside[i] && fit_beside) {
                width
            } else {
                0.
            }
        });
    }
    pub(super) fn inspector_columns(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        let mut unallocated = self.inspector_dock.column_reserve();
        for side in Side::ALL {
            let min_width = self.inspector_dock.column_widths[side as usize];
            if min_width == 0. {
                continue;
            }
            unallocated -= min_width;
            let mut inspectors = self.inspectors_at(Location::Beside(side));
            let below = inspectors.is_empty();
            if !side.open(self) {
                inspectors.extend(self.inspectors_at(Location::Below(side)));
            }
            if inspectors.is_empty() {
                continue;
            }
            let panel = match side {
                Side::Left => egui::Panel::left("left_inspector_dock"),
                Side::Right => egui::Panel::right("right_inspector_dock"),
            };
            let available = root.available_rect_before_wrap().width()
                - reserved_canvas_width(ctx)
                - unallocated;
            let rect = panel
                .default_size(305.)
                .size_range(min_width..=available.max(min_width))
                .show(root, |ui| {
                    self.inspector_stack(ui, &inspectors, side, below)
                })
                .response
                .rect;
            self.inspector_dock.columns[side as usize] = Some(rect);
        }
    }
    pub(super) fn below_inspectors(&mut self, ui: &mut egui::Ui, side: Side) {
        let mut inspectors = self.inspectors_at(Location::Below(side));
        if self.inspector_dock.column_widths[side as usize] == 0. {
            inspectors.extend(self.inspectors_at(Location::Beside(side)));
        }
        if inspectors.is_empty() {
            return;
        }
        let available = ui.available_height();
        if available < 95. {
            return;
        }
        let id = if side == Side::Left {
            "left_inspectors_below"
        } else {
            "right_inspectors_below"
        };
        let rect = egui::Panel::bottom(id)
            .resizable(true)
            .default_size(available * 0.38)
            .size_range(65. ..=(available * 0.7).max(65.))
            .show(ui, |ui| self.inspector_stack(ui, &inspectors, side, true))
            .response
            .rect;
        self.inspector_dock.below[side as usize] = Some(rect);
    }
    fn inspector_stack(
        &mut self,
        ui: &mut egui::Ui,
        inspectors: &[Inspector],
        side: Side,
        below: bool,
    ) {
        let rect = ui.available_rect_before_wrap();
        ui.advance_cursor_after_rect(rect);
        let panes = if inspectors.len() == 2 {
            split_inspector_stack(
                ui,
                rect,
                &mut self.inspector_dock.split_ratios[side as usize][usize::from(below)],
            )
        } else {
            [rect, Rect::NOTHING]
        };
        for (&inspector, rect) in inspectors.iter().zip(panes) {
            let mut pane = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(inspector as usize)
                    .max_rect(rect),
            );
            pane.set_clip_rect(pane.clip_rect().intersect(rect));
            pane.horizontal(|ui| {
                let response = ui
                    .add(
                        egui::Label::new(egui::RichText::new(inspector.title()).strong())
                            .sense(egui::Sense::drag()),
                    )
                    .on_hover_cursor(egui::CursorIcon::Grab);
                self.inspector_dock.docked_header(inspector, &response);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").on_hover_text("Закрыть").clicked() {
                        match inspector {
                            Inspector::Properties => self.properties.open = false,
                            Inspector::DrawingFlags => self.drawing_flags_open = false,
                        }
                    }
                    if ui.small_button("Отцепить").clicked() {
                        let pos = ui.ctx().content_rect().center() - egui::vec2(180., 140.);
                        self.inspector_dock.detach(inspector, pos);
                        ui.ctx().request_repaint();
                    }
                });
            });
            pane.separator();
            egui::ScrollArea::both()
                .id_salt("inspector_scroll")
                .auto_shrink([false, false])
                .max_height(pane.available_height().max(0.))
                .show(&mut pane, |ui| match inspector {
                    Inspector::Properties => self.object_properties_controls(ui),
                    Inspector::DrawingFlags => self.drawing_flags_controls(ui),
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pointer_button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn input(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200., 800.))),
            events,
            ..Default::default()
        }
    }

    fn layout(app: &mut App, ctx: &egui::Context, width: f32) -> egui::FullOutput {
        let mut raw = input(vec![]);
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 900.)));
        crate::plan_trace::headless::ui(&ctx, raw, |root| {
            let ctx = &root.ctx().clone();
            app.prepare_inspector_docks(root);
            app.sidebar(root);
            app.right_sidebar(root);
            app.inspector_columns(root);
            assert!(root.available_rect_before_wrap().width() >= reserved_canvas_width(ctx) - 1.);
        })
    }

    #[test]
    fn collapsing_either_sidebar_keeps_both_inspectors_and_restores_their_slots() {
        for side in Side::ALL {
            let beside = Location::Beside(side);
            let below = Location::Below(side);
            for slots in [[beside, beside], [below, below], [beside, below]] {
                let ctx = egui::Context::default();
                let mut app = App::new_project();
                app.properties.open = true;
                app.drawing_flags_open = true;
                app.inspector_dock.locations = slots;
                let i = side as usize;
                for open in [true, false, true] {
                    app.left_open = side != Side::Left || open;
                    app.right_open = side != Side::Right || open;
                    layout(&mut app, &ctx, 1500.);
                    let frame = layout(&mut app, &ctx, 1500.);
                    assert!(app.inspector_dock.locations == slots);
                    assert_eq!(
                        app.inspector_dock.columns[i].is_some(),
                        !open || slots.contains(&beside)
                    );
                    assert_eq!(
                        app.inspector_dock.below[i].is_some(),
                        open && slots.contains(&below)
                    );
                    assert_eq!(
                        frame
                            .shapes
                            .iter()
                            .filter(|s| matches!(&s.shape,
                                egui::Shape::Text(t) if t.galley.text()=="Отцепить"
                            ))
                            .count(),
                        2
                    );
                }
            }
        }
    }

    #[test]
    fn narrow_view_keeps_a_collapsed_sides_dock_and_wraps_the_opposite_column() {
        let ctx = egui::Context::default();
        let mut app = App::new_project();
        app.properties.open = true;
        app.drawing_flags_open = true;
        app.inspector_dock.locations = [Location::Below(Side::Left), Location::Beside(Side::Right)];
        app.left_open = false;
        app.right_open = true;
        layout(&mut app, &ctx, 820.);
        assert!(app.inspector_dock.columns[0].is_some());
        assert!(app.inspector_dock.below[1].is_some());
        app.right_open = false;
        layout(&mut app, &ctx, 820.);
        assert!(app.inspector_dock.columns.iter().all(Option::is_some));
        app.properties.open = false;
        layout(&mut app, &ctx, 820.);
        assert!(app.inspector_dock.columns[0].is_none());
        assert!(app.inspector_dock.columns[1].is_some());
    }

    #[test]
    fn docked_headers_drag_out_of_both_kinds_of_dock() {
        for (inspector, location) in [
            (Inspector::Properties, Location::Below(Side::Left)),
            (Inspector::DrawingFlags, Location::Beside(Side::Right)),
        ] {
            let ctx = egui::Context::default();
            let mut state = State::default();
            let index = inspector as usize;
            state.locations[index] = location;
            let mut frame = |events| {
                let mut header = Rect::NOTHING;
                let _ = crate::plan_trace::headless::ui(&ctx, input(events), |root| {
                    let ctx = &root.ctx().clone();
                    state.track_drag(ctx);
                    let side = match location {
                        Location::Below(side) | Location::Beside(side) => side,
                        Location::Floating => unreachable!(),
                    };
                    let sidebar = match side {
                        Side::Left => egui::Panel::left("test_sidebar"),
                        Side::Right => egui::Panel::right("test_sidebar"),
                    };
                    let sidebar = sidebar.exact_size(260.).show(root, |ui| {
                        let mut add_header = |ui: &mut egui::Ui| {
                            let label = ui.add(
                                egui::Label::new(inspector.title()).sense(egui::Sense::drag()),
                            );
                            header = label.rect;
                            state.docked_header(inspector, &label);
                        };
                        if matches!(location, Location::Below(_)) {
                            egui::Panel::bottom("test_lower")
                                .exact_size(260.)
                                .show(ui, add_header);
                        } else {
                            add_header(ui);
                        }
                    });
                    state.sidebar(side, sidebar.response.rect);
                    egui::CentralPanel::default().show(root, |_| {});
                    state.finish(ctx);
                });
                header.center()
            };
            frame(Vec::new());
            let header = frame(Vec::new());
            let canvas = egui::pos2(600., 400.);
            frame(vec![
                egui::Event::PointerMoved(header),
                pointer_button(header, true),
            ]);
            frame(vec![egui::Event::PointerMoved(canvas)]);
            frame(vec![pointer_button(canvas, false)]);
            assert!(!state.docked(inspector));
            assert_eq!(
                state.floating_positions[index],
                Some(canvas - egui::vec2(38., 14.))
            );
        }
    }

    #[test]
    fn dragging_stack_divider_changes_and_preserves_both_pane_heights() {
        let ctx = egui::Context::default();
        let mut saved_ratio = None;
        let mut frame = |events| {
            let mut rects = [Rect::NOTHING; 2];
            let _ = crate::plan_trace::headless::ui(&ctx, input(events), |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    rects = split_inspector_stack(
                        ui,
                        ui.available_rect_before_wrap(),
                        &mut saved_ratio,
                    );
                });
            });
            rects
        };
        frame(Vec::new());
        let [upper, lower] = frame(Vec::new());
        let handle = egui::pos2(upper.center().x, (upper.bottom() + lower.top()) / 2.);
        let next = handle + egui::vec2(0., 100.);
        frame(vec![
            egui::Event::PointerMoved(handle),
            pointer_button(handle, true),
        ]);
        frame(vec![egui::Event::PointerMoved(next)]);
        let [upper_after, lower_after] = frame(vec![pointer_button(next, false)]);
        assert!((upper_after.height() - upper.height() - 100.).abs() < 0.1);
        assert!((lower_after.height() - lower.height() + 100.).abs() < 0.1);
        assert_eq!(lower_after.top() - upper_after.bottom(), 8.);
        assert_eq!(frame(Vec::new()), [upper_after, lower_after]);
    }

    #[test]
    fn detach_button_releases_only_the_clicked_inspector_from_a_shared_column() {
        let ctx = egui::Context::default();
        let mut app = App::new_project();
        app.properties.open = true;
        app.drawing_flags_open = true;
        app.inspector_dock.locations = [Location::Beside(Side::Left); 2];
        let mut frame = |events| {
            crate::plan_trace::headless::ui(&ctx, input(events), |root| {
                let inspectors = app.inspectors_at(Location::Beside(Side::Left));
                egui::Panel::left("test_inspectors")
                    .exact_size(MIN_COLUMN_WIDTH)
                    .show(root, |ui| {
                        app.inspector_stack(ui, &inspectors, Side::Left, false);
                    });
            })
        };
        frame(Vec::new());
        let mut buttons: Vec<_> = frame(Vec::new())
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(label) if label.galley.text() == "Отцепить" => {
                    Some(label.visual_bounding_rect().center())
                }
                _ => None,
            })
            .collect();
        buttons.sort_by(|a, b| a.y.total_cmp(&b.y));
        assert_eq!(buttons.len(), 2);
        let button = buttons[1];
        frame(vec![
            egui::Event::PointerMoved(button),
            pointer_button(button, true),
        ]);
        frame(vec![pointer_button(button, false)]);
        assert!(app.inspector_dock.docked(Inspector::Properties));
        assert!(!app.inspector_dock.docked(Inspector::DrawingFlags));
        assert!(app.properties.open && app.drawing_flags_open);
    }
}
