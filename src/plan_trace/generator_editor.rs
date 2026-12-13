//! Screen-space interaction for the source graph; structural object IDs stay outside this editor.
use super::*;

type EdgeKey = (u64, u64, usize, usize);
fn key(e: &Edge) -> EdgeKey {
    (e.from, e.to, e.input, e.output)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Port {
    Out(u64),
    OutAt(u64, usize),
    In(u64, usize),
}
impl Port {
    fn out(id: u64, output: usize) -> Self {
        if output == 0 {
            Self::Out(id)
        } else {
            Self::OutAt(id, output)
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Snapshot {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}
impl Snapshot {
    pub(super) fn restore_graph(&self, data: &mut Data) {
        data.nodes = self.nodes.clone();
        data.edges = self.edges.clone();
    }
    pub(super) fn new(data: &Data) -> Self {
        Self {
            nodes: data.nodes.clone(),
            edges: data.edges.clone(),
        }
    }
    fn bytes(&self) -> usize {
        self.nodes.len() * std::mem::size_of::<Node>()
            + self.edges.len() * std::mem::size_of::<Edge>()
            + self
                .nodes
                .iter()
                .flat_map(|n| n.layers.iter().flatten())
                .map(String::len)
                .sum::<usize>()
            + self
                .nodes
                .iter()
                .map(|n| {
                    n.value.text.len()
                        + n.target_floors.len() * 24
                        + n.layers
                            .as_ref()
                            .map_or(0, |s| s.len() * (std::mem::size_of::<String>() + 32))
                })
                .sum::<usize>()
    }
}
#[derive(Clone)]
struct Clipboard {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}
pub(super) struct Editor {
    pub(super) pan: egui::Vec2,
    fit_pending: bool,
    pub(super) zoom: f32,
    pub(super) nodes: BTreeSet<u64>,
    edges: BTreeSet<EdgeKey>,
    pending: Option<Port>,
    dragging: Option<Port>,
    pub(super) placement: Option<Node>,
    panning: bool,
    clipboard: Option<Clipboard>,
    paste_count: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pub(super) parameter_editing: bool,
    pub(super) parameter_before: Option<Snapshot>,
    pub(super) canvas_rect: egui::Rect,
    pub(super) window_rect: egui::Rect,
    pub(super) model_undo: bool,
    pub(super) request_model_undo: bool,
}
impl Default for Editor {
    fn default() -> Self {
        Self {
            pan: egui::Vec2::ZERO,
            fit_pending: true,
            zoom: 1.,
            nodes: BTreeSet::new(),
            edges: BTreeSet::new(),
            pending: None,
            dragging: None,
            placement: None,
            panning: false,
            clipboard: None,
            paste_count: 0,
            undo: vec![],
            redo: vec![],
            parameter_editing: false,
            parameter_before: None,
            canvas_rect: egui::Rect::NOTHING,
            window_rect: egui::Rect::NOTHING,
            model_undo: false,
            request_model_undo: false,
        }
    }
}
impl Editor {
    pub(super) fn max_underlay_reference(&self) -> u64 {
        self.undo
            .iter()
            .chain(self.redo.iter())
            .chain(self.parameter_before.iter())
            .flat_map(|s| s.nodes.iter())
            .chain(self.clipboard.iter().flat_map(|s| s.nodes.iter()))
            .filter_map(|n| n.underlay)
            .max()
            .unwrap_or(0)
    }
    pub(super) fn record(&mut self, before: Snapshot) {
        if self.undo.last() != Some(&before) {
            self.undo.push(before);
        }
        let mut bytes = self.undo.iter().map(Snapshot::bytes).sum::<usize>();
        while self.undo.len() > 1 && (self.undo.len() > 32 || bytes > 8 * 1024 * 1024) {
            bytes -= self.undo.remove(0).bytes();
        }
        self.redo.clear();
    }
    pub(super) fn reset_view(&mut self) {
        self.pan = egui::Vec2::ZERO;
        self.zoom = 1.;
        self.fit_pending = true;
    }
    pub(super) fn reveal_node(&mut self, data: &Data, id: u64) {
        if self.canvas_rect.is_finite() {
            if let Ok(node) = data.node(id) {
                self.pan += self.canvas_rect.center() - self.card(node).center();
                self.fit_pending = false;
            }
        }
    }
    pub(super) fn cancel_link(&mut self) {
        self.pending = None;
        self.dragging = None;
    }
    pub(super) fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
    fn screen(&self, p: [f32; 2]) -> egui::Pos2 {
        self.canvas_rect.min + self.pan + egui::vec2(p[0], p[1]) * self.zoom
    }
    fn world(&self, p: egui::Pos2) -> egui::Vec2 {
        (p - self.canvas_rect.min - self.pan) / self.zoom
    }
    pub(super) fn zoom_at(&mut self, p: egui::Pos2, zoom: f32) {
        if !zoom.is_finite() {
            return;
        }
        if !self.canvas_rect.is_finite() {
            self.zoom = zoom.clamp(0.1, 2.5);
            return;
        }
        let world = self.world(p);
        self.zoom = zoom.clamp(0.1, 2.5);
        self.pan = p - self.canvas_rect.min - world * self.zoom;
    }
    fn card(&self, n: &Node) -> egui::Rect {
        egui::Rect::from_min_size(
            self.screen(n.position),
            egui::vec2(
                if n.kind == NodeKind::InfoPanel {
                    280.
                } else {
                    200.
                },
                (64. + n.kind.visible_inputs().len().max(n.kind.outputs().len()) as f32 * 27.)
                    .max(118.),
            ) * self.zoom,
        )
    }
    fn port(&self, data: &Data, port: Port) -> Option<egui::Pos2> {
        let (id, offset) = match port {
            Port::Out(id) => (id, [200., 55.]),
            Port::OutAt(id, i) => (id, [200., 55. + i as f32 * 27.]),
            Port::In(id, i) => {
                let n = data.node(id).ok()?;
                let row = n.kind.visible_inputs().iter().position(|p| *p == i)?;
                (id, [0., 48. + row as f32 * 27.])
            }
        };
        let n = data.node(id).ok()?;
        Some(self.screen([n.position[0] + offset[0], n.position[1] + offset[1]]))
    }
    fn paste_anchor(&self, ctx: &egui::Context) -> egui::Vec2 {
        if self.canvas_rect.is_finite() {
            self.world(
                ctx.pointer_hover_pos()
                    .filter(|p| self.canvas_rect.contains(*p))
                    .unwrap_or(self.canvas_rect.center()),
            )
        } else {
            egui::vec2(80., 80.)
        }
    }
}
impl State {
    pub(super) fn checkpoint(&mut self) {
        self.editor.record(Snapshot::new(&self.data));
        self.editor.parameter_editing = false;
        self.editor.parameter_before = None;
    }
    pub(super) fn changed(&mut self) {
        self.binding.dirty = true;
        self.binding.changed_at = Some(Instant::now());
        self.inspections.clear();
        self.layer_cache.clear();
        self.preview = None;
        self.source_preview = None;
        self.message.clear();
    }
    pub(super) fn select_node(&mut self, id: u64, modifiers: egui::Modifiers) {
        if modifiers.ctrl || modifiers.command {
            self.editor.nodes.remove(&id);
        } else {
            if !modifiers.shift {
                self.editor.nodes.clear();
                self.editor.edges.clear();
            }
            self.editor.nodes.insert(id);
        }
        self.selected = if self.editor.nodes.contains(&id) {
            Some(id)
        } else {
            self.editor.nodes.last().copied()
        };
    }
    fn select_edge(&mut self, edge: EdgeKey, modifiers: egui::Modifiers) {
        if modifiers.ctrl || modifiers.command {
            self.editor.edges.remove(&edge);
        } else {
            if !modifiers.shift {
                self.editor.nodes.clear();
                self.editor.edges.clear();
            }
            self.editor.edges.insert(edge);
        }
        self.selected = self.editor.nodes.last().copied();
    }
    pub(super) fn copy_nodes(&mut self) {
        let nodes = self
            .data
            .nodes
            .iter()
            .filter(|n| self.editor.nodes.contains(&n.id) && n.kind != NodeKind::Output)
            .cloned()
            .collect::<Vec<_>>();
        if nodes.is_empty() {
            self.message = "Выберите узлы для копирования. Узел «Модель FEM» единственный.".into();
            return;
        }
        let ids = nodes.iter().map(|n| n.id).collect::<BTreeSet<_>>();
        let edges = self
            .data
            .edges
            .iter()
            .filter(|e| ids.contains(&e.from) && ids.contains(&e.to))
            .cloned()
            .collect();
        self.message = format!("Скопировано узлов: {}", nodes.len());
        self.editor.clipboard = Some(Clipboard { nodes, edges });
        self.editor.paste_count = 0;
    }
    pub(super) fn paste_nodes(&mut self, anchor: egui::Vec2) -> Result<(), String> {
        let clip = self
            .editor
            .clipboard
            .as_ref()
            .ok_or("Сначала скопируйте узлы генератора")?;
        if self.data.nodes.len() + clip.nodes.len() > MAX_NODES {
            return Err(format!(
                "В генераторе допускается не более {MAX_NODES} узлов"
            ));
        }
        let mut next = self
            .data
            .nodes
            .iter()
            .map(|n| n.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("Закончились ID узлов")?;
        let left = clip
            .nodes
            .iter()
            .map(|n| n.position[0])
            .fold(f32::INFINITY, f32::min);
        let top = clip
            .nodes
            .iter()
            .map(|n| n.position[1])
            .fold(f32::INFINITY, f32::min);
        let mut ids = BTreeMap::new();
        let mut nodes = vec![];
        for n in &clip.nodes {
            let mut n = n.clone();
            let old = n.id;
            n.id = next;
            next = next.checked_add(1).ok_or("Закончились ID узлов")?;
            n.position = [
                anchor.x + n.position[0] - left,
                anchor.y + n.position[1] - top,
            ];
            ids.insert(old, n.id);
            nodes.push(n);
        }
        let mut after = self.data.clone();
        after.nodes.extend(nodes);
        after.edges.extend(clip.edges.iter().map(|e| Edge {
            output: e.output,
            from: ids[&e.from],
            to: ids[&e.to],
            input: e.input,
        }));
        after.validate()?;
        self.checkpoint();
        self.data.nodes = after.nodes;
        self.data.edges = after.edges;
        self.editor.nodes = ids.into_values().collect();
        self.editor.edges.clear();
        self.selected = self.editor.nodes.last().copied();
        self.editor.paste_count += 1;
        self.changed();
        Ok(())
    }
    pub(super) fn duplicate_nodes(&mut self) {
        let anchor = self
            .data
            .nodes
            .iter()
            .filter(|n| self.editor.nodes.contains(&n.id) && n.kind != NodeKind::Output)
            .fold(egui::vec2(f32::INFINITY, f32::INFINITY), |p, n| {
                egui::vec2(p.x.min(n.position[0]), p.y.min(n.position[1]))
            })
            + egui::vec2(30., 30.);
        self.copy_nodes();
        if anchor.is_finite() {
            if let Err(e) = self.paste_nodes(anchor) {
                self.message = e;
            }
        }
    }
    pub(super) fn delete_selection(&mut self) {
        if self.editor.nodes.is_empty() && self.editor.edges.is_empty() {
            return;
        }
        let ids = self
            .data
            .nodes
            .iter()
            .filter(|n| self.editor.nodes.contains(&n.id) && n.kind != NodeKind::Output)
            .map(|n| n.id)
            .collect::<BTreeSet<_>>();
        let before = Snapshot::new(&self.data);
        self.data.nodes.retain(|n| !ids.contains(&n.id));
        self.data.edges.retain(|e| {
            !ids.contains(&e.from) && !ids.contains(&e.to) && !self.editor.edges.contains(&key(e))
        });
        if before == Snapshot::new(&self.data) {
            self.message = "Узел «Модель FEM» нельзя удалить.".into();
            return;
        }
        self.editor.record(before);
        self.editor.nodes.clear();
        self.editor.edges.clear();
        self.selected = None;
        self.editor.pending = None;
        self.editor.dragging = None;
        self.changed();
    }
    fn undo_graph(&mut self, redo: bool) {
        let snapshot = if redo {
            self.editor.redo.pop()
        } else {
            self.editor.undo.pop()
        };
        if let Some(snapshot) = snapshot {
            let current = Snapshot::new(&self.data);
            if redo {
                self.editor.undo.push(current);
            } else {
                self.editor.redo.push(current);
            }
            self.data.nodes = snapshot.nodes;
            self.data.edges = snapshot.edges;
            self.editor
                .nodes
                .retain(|id| self.data.nodes.iter().any(|n| n.id == *id));
            self.editor
                .edges
                .retain(|k| self.data.edges.iter().any(|e| key(e) == *k));
            self.selected = self.editor.nodes.last().copied();
            self.editor.pending = None;
            self.editor.dragging = None;
            self.changed();
        } else if !redo && self.editor.model_undo {
            self.editor.request_model_undo = true;
            self.editor.model_undo = false;
        }
    }
    fn connect_ports(&mut self, a: Port, b: Port) {
        let (from, output, to, input) = match (a, b) {
            (Port::Out(a), Port::In(b, i)) | (Port::In(b, i), Port::Out(a)) => (a, 0, b, i),
            (Port::OutAt(a, o), Port::In(b, i)) | (Port::In(b, i), Port::OutAt(a, o)) => {
                (a, o, b, i)
            }
            _ => return,
        };
        let before = Snapshot::new(&self.data);
        match self.data.connect_at(from, output, to, input) {
            Ok(()) => {
                if before != Snapshot::new(&self.data) {
                    self.editor.record(before);
                    self.changed();
                }
                self.editor.edges = BTreeSet::from([(from, to, input, output)]);
                self.editor.nodes.clear();
                self.selected = None;
            }
            Err(e) => self.message = e,
        }
    }
}

pub(super) fn keyboard(ctx: &egui::Context, state: &mut State) {
    let editing = ctx
        .memory(|m| m.focused())
        .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
    if editing {
        return;
    }
    let mut copy = false;
    let mut paste = false;
    let mut duplicate = false;
    let mut delete = false;
    let mut escape = false;
    let mut undo = false;
    let mut redo = false;
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            let mut handled = true;
            match e {
                egui::Event::Copy => copy = true,
                egui::Event::Paste(_) => paste = true,
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.alt => {
                    let command = modifiers.ctrl || modifiers.command;
                    match *key {
                        egui::Key::C if command => copy = true,
                        egui::Key::V if command => paste = true,
                        egui::Key::D if command => duplicate = true,
                        egui::Key::Z if command => {
                            if modifiers.shift {
                                redo = true;
                            } else {
                                undo = true;
                            }
                        }
                        egui::Key::Y if command => redo = true,
                        egui::Key::Delete => delete = true,
                        egui::Key::Escape => escape = true,
                        _ => handled = false,
                    }
                }
                _ => handled = false,
            }
            !handled
        })
    });
    if escape && state.editor.placement.take().is_none() {
        state.editor.pending = None;
        state.editor.dragging = None;
        state.editor.nodes.clear();
        state.editor.edges.clear();
        state.selected = None;
    }
    if copy {
        state.copy_nodes();
    }
    if duplicate {
        state.duplicate_nodes();
    }
    if paste {
        let anchor = state.editor.paste_anchor(ctx)
            + egui::Vec2::splat(24. * state.editor.paste_count as f32);
        if let Err(e) = state.paste_nodes(anchor) {
            state.message = e;
        }
    }
    if delete {
        state.delete_selection();
    }
    if undo {
        state.undo_graph(false);
    }
    if redo {
        state.undo_graph(true);
    }
}

pub(super) fn toolbar(ui: &mut egui::Ui, state: &mut State) {
    if ui
        .add_enabled(
            !state.editor.nodes.is_empty(),
            egui::Button::new("Копировать"),
        )
        .on_hover_text("Ctrl+C. Узлы и связи между ними")
        .clicked()
    {
        state.copy_nodes();
    }
    if ui
        .add_enabled(
            state.editor.clipboard.is_some(),
            egui::Button::new("Вставить"),
        )
        .on_hover_text("Ctrl+V")
        .clicked()
    {
        let anchor = state.editor.paste_anchor(ui.ctx())
            + egui::Vec2::splat(24. * state.editor.paste_count as f32);
        if let Err(e) = state.paste_nodes(anchor) {
            state.message = e;
        }
    }
    ui.menu_button("Правка", |ui| {
        if ui.button("Дублировать · Ctrl+D").clicked() {
            state.duplicate_nodes();
            ui.close();
        }
        if ui.button("Удалить выбранное · Delete").clicked() {
            state.delete_selection();
            ui.close();
        }
        if ui
            .add_enabled(
                !state.editor.undo.is_empty() || state.editor.model_undo,
                egui::Button::new("Отменить · Ctrl+Z"),
            )
            .clicked()
        {
            state.undo_graph(false);
            ui.close();
        }
        if ui
            .add_enabled(
                !state.editor.redo.is_empty(),
                egui::Button::new("Повторить · Ctrl+Shift+Z"),
            )
            .clicked()
        {
            state.undo_graph(true);
            ui.close();
        }
    });
    let center = if state.editor.canvas_rect.is_finite() {
        state.editor.canvas_rect.center()
    } else {
        egui::Pos2::ZERO
    };
    if ui.button("-").on_hover_text("Уменьшить граф").clicked() {
        state.editor.zoom_at(center, state.editor.zoom / 1.2);
    }
    ui.add_sized(
        [42., ui.spacing().interact_size.y],
        egui::Label::new(format!("{:.0}%", state.editor.zoom * 100.)),
    );
    if ui.button("+").on_hover_text("Увеличить граф").clicked() {
        state.editor.zoom_at(center, state.editor.zoom * 1.2);
    }
    if ui.button("Сбросить вид").clicked() {
        state.editor.reset_view();
    }
}

fn controls(a: egui::Pos2, b: egui::Pos2, zoom: f32) -> [egui::Pos2; 4] {
    let bend = ((b.x - a.x).abs() * 0.5).max(30. * zoom);
    [a, a + egui::vec2(bend, 0.), b - egui::vec2(bend, 0.), b]
}
fn bezier(points: [egui::Pos2; 4], t: f32) -> egui::Pos2 {
    let u = 1. - t;
    let p = points.map(|p| p.to_vec2());
    (p[0] * (u * u * u) + p[1] * (3. * u * u * t) + p[2] * (3. * u * t * t) + p[3] * (t * t * t))
        .to_pos2()
}
fn distance(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let ab = b - a;
    let t = if ab.length_sq() > 0. {
        ((p - a).dot(ab) / ab.length_sq()).clamp(0., 1.)
    } else {
        0.
    };
    p.distance(a + ab * t)
}
fn curve_distance(p: egui::Pos2, curve: [egui::Pos2; 4]) -> f32 {
    (0..32)
        .map(|i| {
            distance(
                p,
                bezier(curve, i as f32 / 32.),
                bezier(curve, (i + 1) as f32 / 32.),
            )
        })
        .fold(f32::INFINITY, f32::min)
}
fn paint_wire(
    p: &egui::Painter,
    a: egui::Pos2,
    b: egui::Pos2,
    zoom: f32,
    color: egui::Color32,
    width: f32,
) {
    p.add(egui::epaint::CubicBezierShape::from_points_stroke(
        controls(a, b, zoom),
        false,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(width, color),
    ));
}

pub(super) fn canvas(ui: &mut egui::Ui, state: &mut State, size: egui::Vec2) {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    state.editor.canvas_rect = rect;
    if state.editor.fit_pending {
        let mut bounds = egui::Rect::NOTHING;
        for n in &state.data.nodes {
            bounds = bounds.union(egui::Rect::from_min_size(
                egui::pos2(n.position[0], n.position[1]),
                egui::vec2(
                    if n.kind == NodeKind::InfoPanel {
                        280.
                    } else {
                        200.
                    },
                    (64. + n.kind.visible_inputs().len().max(n.kind.outputs().len()) as f32 * 27.)
                        .max(118.),
                ),
            ));
        }
        if bounds.is_finite() {
            let span = bounds.size() + egui::vec2(40., 40.);
            state.editor.zoom = (rect.width() / span.x)
                .min(rect.height() / span.y)
                .min(1.)
                .clamp(0.1, 2.5);
            state.editor.pan = egui::vec2(20., 20.) - bounds.min.to_vec2() * state.editor.zoom;
        }
        state.editor.fit_pending = false;
    }
    if state.editor.nodes.is_empty() && state.editor.edges.is_empty() {
        if let Some(id) = state.selected {
            state.editor.nodes.insert(id);
        }
    }
    let pointer = ui.ctx().pointer_hover_pos();
    let placing = state.editor.placement.is_some();
    let sense = |normal| {
        if placing {
            egui::Sense::hover()
        } else {
            normal
        }
    };
    let modifiers = ui.input(|i| i.modifiers);
    let above =
        pointer.is_some_and(|p| rect.contains(p) && ui.ctx().layer_id_at(p) == Some(ui.layer_id()));
    if above {
        let (scroll, pinch) = ui.input_mut(|i| {
            let v = (i.smooth_scroll_delta.y, i.zoom_delta());
            i.smooth_scroll_delta = egui::Vec2::ZERO;
            v
        });
        if scroll != 0. || pinch != 1. {
            let factor = if (pinch - 1.).abs() > f32::EPSILON {
                pinch
            } else {
                (scroll * 0.0025).exp()
            };
            state
                .editor
                .zoom_at(pointer.unwrap(), state.editor.zoom * factor);
        }
    }
    if above && ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Middle)) {
        state.editor.panning = true;
    }
    if state.editor.panning {
        state.editor.pan += ui.input(|i| i.pointer.delta());
        if !ui.input(|i| i.pointer.button_down(egui::PointerButton::Middle)) {
            state.editor.panning = false;
        }
    }
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 4., egui::Color32::from_rgb(20, 25, 31));
    let zoom = state.editor.zoom;
    let cards = state
        .data
        .nodes
        .iter()
        .map(|n| (n.id, state.editor.card(n)))
        .collect::<BTreeMap<_, _>>();
    let hovered_edge = pointer
        .filter(|p| rect.contains(*p) && !cards.values().any(|r| r.contains(*p)))
        .and_then(|p| {
            state
                .data
                .edges
                .iter()
                .rev()
                .filter_map(|e| {
                    let a = state
                        .editor
                        .port(&state.data, Port::out(e.from, e.output))?;
                    let b = state.editor.port(&state.data, Port::In(e.to, e.input))?;
                    let d = curve_distance(p, controls(a, b, zoom));
                    (d <= 6.).then_some((key(e), d))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|v| v.0)
        });
    for edge in &state.data.edges {
        let (Some(a), Some(b)) = (
            state
                .editor
                .port(&state.data, Port::out(edge.from, edge.output)),
            state
                .editor
                .port(&state.data, Port::In(edge.to, edge.input)),
        ) else {
            continue;
        };
        let selected = state.editor.edges.contains(&key(edge));
        let hover = hovered_edge == Some(key(edge));
        let color = if selected {
            egui::Color32::from_rgb(255, 208, 80)
        } else if hover {
            egui::Color32::WHITE
        } else {
            port_color(state.data.output_type(edge.from, edge.output).unwrap())
        };
        paint_wire(
            &painter,
            a,
            b,
            zoom,
            color,
            if selected {
                3.
            } else if hover {
                2.5
            } else {
                (2. * zoom).max(1.)
            },
        );
    }
    let mut ports = vec![];
    let mut click_port = None;
    let mut start_drag = None;
    let mut disconnect = None;
    let mut clicked_node = None;
    let mut focus_node = None;
    let mut movement = None;
    let mut menu_copy = false;
    let mut menu_delete = false;
    let mut toggle_node = None;
    for n in &state.data.nodes {
        let r = cards[&n.id];
        if !r.intersects(rect) {
            continue;
        }
        let selected = state.editor.nodes.contains(&n.id);
        painter.rect_filled(
            r,
            6. * zoom,
            if !n.enabled {
                egui::Color32::from_rgb(40, 40, 40)
            } else if selected {
                egui::Color32::from_rgb(43, 66, 84)
            } else {
                egui::Color32::from_rgb(38, 44, 53)
            },
        );
        painter.rect_stroke(
            r,
            6. * zoom,
            egui::Stroke::new(if selected { 2. } else { 1. }, port_color(n.kind.output())),
            egui::StrokeKind::Inside,
        );
        let body = ui.interact(
            r.intersect(rect),
            egui::Id::unique(("graph_body", n.id)),
            sense(egui::Sense::click()),
        );
        if body.clicked() {
            clicked_node = Some((n.id, false));
        }
        if body.secondary_clicked() {
            if selected {
                focus_node = Some(n.id);
            } else {
                clicked_node = Some((n.id, false));
            }
        }
        body.context_menu(|ui| {
            if n.kind.element()
                && ui
                    .button(if n.enabled {
                        "Отключить узел"
                    } else {
                        "Включить узел"
                    })
                    .clicked()
            {
                toggle_node = Some(n.id);
                ui.close();
            }
            if ui.button("Копировать").clicked() {
                menu_copy = true;
                ui.close();
            }
            if n.kind != NodeKind::Output && ui.button("Удалить узел").clicked() {
                menu_delete = true;
                ui.close();
            }
        });
        icon(
            &painter,
            n.kind,
            egui::Rect::from_min_size(
                r.min + egui::vec2(8., 6.) * zoom,
                egui::Vec2::splat(21. * zoom),
            ),
        );
        painter.text(
            r.min + egui::vec2(35., 16.) * zoom,
            egui::Align2::LEFT_CENTER,
            format!("{} · {}", n.id, n.kind.label()),
            egui::FontId::proportional(14. * zoom),
            egui::Color32::WHITE,
        );
        let header = ui
            .interact(
                egui::Rect::from_min_size(r.min, egui::vec2(r.width(), 32. * zoom)).intersect(rect),
                egui::Id::unique(("graph_node", n.id)),
                sense(egui::Sense::click_and_drag()),
            )
            .on_hover_cursor(egui::CursorIcon::Grab);
        if header.clicked() {
            clicked_node = Some((n.id, false));
        }
        if header.drag_started_by(egui::PointerButton::Primary) {
            clicked_node = Some((n.id, true));
        }
        if header.dragged_by(egui::PointerButton::Primary) {
            movement = Some((n.id, header.drag_delta() / zoom));
        }
        let desc = if !n.enabled {
            "Отключён".into()
        } else {
            match n.kind {
                NodeKind::Grid => {
                    format!("{} × {} пролёта\n{:.0} × {:.0} мм", n.nx, n.ny, n.dx, n.dy)
                }
                NodeKind::Levels => format!("{} надземных\n{} подземных", n.above, n.below),
                NodeKind::Output => "Элементы в модель".into(),
                NodeKind::InfoPanel => state.inspections.get(&n.id).map_or(
                    "Подключите вход".into(),
                    |v| {
                        v.as_ref()
                            .map_or_else(|_| "Ошибка входных данных".into(), |x| x.summary.clone())
                    },
                ),
                NodeKind::DxfImport => "DXF из проекта".into(),
                NodeKind::ParameterAccess => n
                    .parameter
                    .map_or("Подключите целевой узел".into(), |key| key.label().into()),
                NodeKind::LayerFilter => n
                    .layers
                    .as_ref()
                    .map_or("Все слои".into(), |l| format!("Слоёв: {}", l.len())),
                NodeKind::DxfWalls => format!("Высота {:.0} · t {:.0} мм", n.height, n.depth),
                _ if !n.kind.element() => n.value.caption(n.kind),
                _ => format!("h = {:.0} мм", n.depth),
            }
        };
        painter.text(
            r.min
                + egui::vec2(
                    20.,
                    (50. + n.kind.visible_inputs().len().max(n.kind.outputs().len()) as f32 * 27.)
                        .max(85.),
                ) * zoom,
            egui::Align2::LEFT_CENTER,
            desc,
            egui::FontId::proportional(12. * zoom),
            egui::Color32::LIGHT_GRAY,
        );
        for input in n.kind.visible_inputs() {
            let ty = state.data.input_type(n.id, input).unwrap();
            let port = Port::In(n.id, input);
            let p = state.editor.port(&state.data, port).unwrap();
            if !rect.contains(p) {
                continue;
            }
            ports.push((port, p));
            painter.circle_filled(p, 5. * zoom, port_color(ty));
            painter.text(
                p + egui::vec2(12. * zoom, 0.),
                egui::Align2::LEFT_CENTER,
                n.kind.input_label(input),
                egui::FontId::proportional(11. * zoom),
                port_color(ty),
            );
            let resp = ui
                .interact(
                    egui::Rect::from_center_size(p, egui::Vec2::splat((22. * zoom).max(14.)))
                        .intersect(rect),
                    egui::Id::unique(("graph_in", n.id, input)),
                    egui::Sense::click_and_drag(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                click_port = Some(port);
            }
            if resp.drag_started_by(egui::PointerButton::Primary) {
                start_drag = Some(port);
            }
            resp.on_hover_text(format!(
                "Вход: {}. Перетащите связь между портами",
                n.kind.input_label(input)
            ))
            .context_menu(|ui| {
                if ui.button("Отсоединить").clicked() {
                    disconnect = Some((n.id, input));
                    ui.close();
                }
            });
        }
        for (output, &declared_type) in n.kind.outputs().iter().enumerate() {
            let ty = state
                .data
                .output_type(n.id, output)
                .unwrap_or(declared_type);
            let port = Port::out(n.id, output);
            let p = state.editor.port(&state.data, port).unwrap();
            if !rect.contains(p) {
                continue;
            }
            ports.push((port, p));
            painter.circle_filled(
                p,
                if state.editor.pending == Some(port) {
                    7. * zoom
                } else {
                    5. * zoom
                },
                port_color(ty),
            );
            if n.kind.outputs().len() > 1 {
                painter.text(
                    p - egui::vec2(10. * zoom, 0.),
                    egui::Align2::RIGHT_CENTER,
                    n.kind.output_label(output),
                    egui::FontId::proportional(11. * zoom),
                    port_color(ty),
                );
            }
            let resp = ui
                .interact(
                    egui::Rect::from_center_size(p, egui::Vec2::splat((22. * zoom).max(14.)))
                        .intersect(rect),
                    egui::Id::unique(("graph_out", n.id, output)),
                    egui::Sense::click_and_drag(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "Выход: {}. Перетащите к входу другого узла",
                    if n.kind.outputs().len() > 1 {
                        n.kind.output_label(output)
                    } else {
                        ty.label()
                    }
                ));
            if resp.clicked() {
                click_port = Some(port);
            }
            if resp.drag_started_by(egui::PointerButton::Primary) {
                start_drag = Some(port);
            }
        }
    }
    if placing {
        if let Some(p) = pointer.filter(|_| above) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            let mut preview = state.editor.placement.clone().unwrap();
            let position = state.editor.world(p);
            preview.position = [position.x, position.y];
            let r = state.editor.card(&preview);
            let ink = port_color(preview.kind.output());
            painter.rect_filled(
                r,
                6. * zoom,
                egui::Color32::from_rgba_unmultiplied(35, 53, 71, 220),
            );
            painter.rect_stroke(
                r,
                6. * zoom,
                egui::Stroke::new(1.5, ink),
                egui::StrokeKind::Inside,
            );
            icon(
                &painter,
                preview.kind,
                egui::Rect::from_min_size(
                    r.min + egui::vec2(8., 6.) * zoom,
                    egui::Vec2::splat(21. * zoom),
                ),
            );
            painter.text(
                r.min + egui::vec2(35., 16.) * zoom,
                egui::Align2::LEFT_CENTER,
                preview.kind.label(),
                egui::FontId::proportional(14. * zoom),
                egui::Color32::WHITE,
            );
            if ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Secondary)) {
                state.editor.placement = None;
            } else if !state.editor.panning
                && ui.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary))
            {
                state.editor.placement = None;
                if state.data.nodes.len() < MAX_NODES {
                    if let Some(id) = state
                        .data
                        .nodes
                        .iter()
                        .map(|n| n.id)
                        .max()
                        .unwrap_or(0)
                        .checked_add(1)
                    {
                        state.checkpoint();
                        preview.id = id;
                        state.data.nodes.push(preview);
                        state.select_node(id, egui::Modifiers::NONE);
                        state.changed();
                    }
                }
            }
        }
        return;
    }
    if let Some((id, drag)) = clicked_node {
        if !drag || !state.editor.nodes.contains(&id) || modifiers.ctrl || modifiers.command {
            state.select_node(id, modifiers);
        } else {
            state.selected = Some(id);
        }
        if drag && state.editor.nodes.contains(&id) {
            state.checkpoint();
        }
    }
    if let Some(id) = focus_node {
        state.selected = Some(id);
    }
    if let Some((id, delta)) = movement {
        if state.editor.nodes.contains(&id) {
            for n in &mut state.data.nodes {
                if state.editor.nodes.contains(&n.id) {
                    n.position[0] = (n.position[0] + delta.x).clamp(-1e6, 1e6);
                    n.position[1] = (n.position[1] + delta.y).clamp(-1e6, 1e6);
                }
            }
        }
    }
    if menu_copy {
        state.copy_nodes();
    }
    if let Some(id) = toggle_node {
        state.set_node_enabled(id, !state.data.node(id).unwrap().enabled);
    }
    if menu_delete {
        state.delete_selection();
    }
    if response.clicked() {
        if let Some(edge) = hovered_edge {
            state.select_edge(edge, modifiers);
        } else {
            state.editor.pending = None;
        }
    }
    if hovered_edge.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.secondary_clicked() {
        if let Some(edge) = hovered_edge {
            if !state.editor.edges.contains(&edge) {
                state.select_edge(edge, modifiers);
            }
        }
    }
    response.context_menu(|ui| {
        if ui
            .add_enabled(
                state.editor.clipboard.is_some(),
                egui::Button::new("Вставить узлы"),
            )
            .clicked()
        {
            let anchor = state.editor.paste_anchor(ui.ctx());
            if let Err(e) = state.paste_nodes(anchor) {
                state.message = e;
            }
            ui.close();
        }
        if ui
            .add_enabled(
                !state.editor.edges.is_empty() || !state.editor.nodes.is_empty(),
                egui::Button::new("Удалить выделенное"),
            )
            .clicked()
        {
            state.delete_selection();
            ui.close();
        }
    });
    if let Some(port) = start_drag {
        state.editor.dragging = Some(port);
        state.editor.pending = None;
    }
    if let Some(port) = click_port {
        if let Some(from) = state.editor.pending.take() {
            if from != port {
                state.connect_ports(from, port);
            }
        } else {
            state.editor.pending = Some(port);
        }
    }
    if let Some((id, input)) = disconnect {
        state.checkpoint();
        state.data.edges.retain(|e| e.to != id || e.input != input);
        state.editor.edges.retain(|k| k.1 != id || k.2 != input);
        state.changed();
    }
    if ui.input(|i| i.pointer.button_released(egui::PointerButton::Primary)) {
        if let Some(from) = state.editor.dragging.take() {
            if let Some(p) = pointer.filter(|p| rect.contains(*p)) {
                let front = state
                    .data
                    .nodes
                    .iter()
                    .rev()
                    .find(|n| cards[&n.id].contains(p))
                    .map(|n| n.id);
                if let Some((to, _)) = ports
                    .iter()
                    .filter(|(port, _)| {
                        front.is_none_or(|id| {
                            id == match port {
                                Port::Out(id) | Port::OutAt(id, _) | Port::In(id, _) => *id,
                            }
                        })
                    })
                    .filter(|(_, q)| q.distance(p) < (12. * zoom).max(9.))
                    .min_by(|(_, a), (_, b)| a.distance_sq(p).total_cmp(&b.distance_sq(p)))
                {
                    state.connect_ports(from, *to);
                }
            }
        }
    }
    if let Some(from) = state.editor.dragging.or(state.editor.pending) {
        if let (Some(a), Some(p)) = (
            state.editor.port(&state.data, from),
            pointer.filter(|p| rect.contains(*p)),
        ) {
            let (a, b) = if matches!(from, Port::Out(_) | Port::OutAt(_, _)) {
                (a, p)
            } else {
                (p, a)
            };
            paint_wire(&painter, a, b, zoom, egui::Color32::WHITE, 2.);
        }
    }
}

pub(super) fn palette_button(ui: &mut egui::Ui, kind: NodeKind, active: bool) -> egui::Response {
    let (r, response) = ui.allocate_exact_size(egui::vec2(184., 32.), egui::Sense::click());
    let color = if active {
        ui.visuals().selection.bg_fill
    } else if response.hovered() {
        ui.visuals().widgets.hovered.bg_fill
    } else {
        ui.visuals().widgets.inactive.bg_fill
    };
    ui.painter().rect_filled(r, 3., color);
    icon(
        ui.painter(),
        kind,
        egui::Rect::from_min_size(r.min + egui::vec2(5., 5.), egui::Vec2::splat(22.)),
    );
    ui.painter().text(
        r.min + egui::vec2(34., 16.),
        egui::Align2::LEFT_CENTER,
        kind.label(),
        egui::FontId::proportional(12.),
        ui.visuals().text_color(),
    );
    response
}

pub(super) fn menu_item(ui: &mut egui::Ui, kind: NodeKind) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(210.), 27.),
        egui::Sense::click(),
    );
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, 3., ui.visuals().widgets.hovered.bg_fill);
    }
    icon(
        ui.painter(),
        kind,
        egui::Rect::from_min_size(rect.min + egui::vec2(3., 3.), egui::Vec2::splat(21.)),
    );
    ui.painter().text(
        rect.min + egui::vec2(31., 13.5),
        egui::Align2::LEFT_CENTER,
        kind.label(),
        egui::FontId::proportional(14.),
        ui.visuals().text_color(),
    );
    response
}

/// The same vector glyphs serve cards and the node palette at any graph zoom.
fn icon(p: &egui::Painter, kind: NodeKind, r: egui::Rect) {
    let at = |[x, y]: [f32; 2]| egui::pos2(r.left() + x * r.width(), r.top() + y * r.height());
    let width = (r.width() / 18.).max(0.65);
    let blue = egui::Color32::from_rgb(92, 187, 226);
    let green = egui::Color32::from_rgb(121, 218, 130);
    let line = |a, b, c: egui::Color32| {
        p.line_segment([at(a), at(b)], egui::Stroke::new(width, c));
    };
    let face = |pts: &[[f32; 2]], color: egui::Color32| {
        p.add(egui::Shape::convex_polygon(
            pts.iter().map(|p| at(*p)).collect(),
            color.gamma_multiply(0.3),
            egui::Stroke::new(width, color),
        ));
    };
    match kind {
        NodeKind::Integer
        | NodeKind::Float
        | NodeKind::Boolean
        | NodeKind::Text
        | NodeKind::List
        | NodeKind::Point
        | NodeKind::Vector
        | NodeKind::Components
        | NodeKind::Move
        | NodeKind::Rotate
        | NodeKind::Reverse
        | NodeKind::Explode
        | NodeKind::Merge
        | NodeKind::Select
        | NodeKind::GeometryFilter
        | NodeKind::Length => {
            let text = match kind {
                NodeKind::Integer => "123",
                NodeKind::Float => "1.2",
                NodeKind::Boolean => "T/F",
                NodeKind::Text => "Aa",
                NodeKind::List => "[ ]",
                NodeKind::Point => "P",
                NodeKind::Vector => "V",
                NodeKind::Components => "XYZ",
                NodeKind::Move => "->",
                NodeKind::Rotate => "R",
                NodeKind::Reverse => "<->",
                NodeKind::Explode => "/ /",
                NodeKind::Merge => "+",
                NodeKind::Select => "[i]",
                NodeKind::GeometryFilter => "F",
                _ => "L",
            };
            p.rect_stroke(
                r.shrink(width),
                3.,
                egui::Stroke::new(width, blue),
                egui::StrokeKind::Inside,
            );
            p.text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(r.width() * 0.52),
                green,
            );
        }
        NodeKind::ExtendWalls | NodeKind::TrimWalls => {
            line([0.65, 0.15], [0.65, 0.85], blue);
            line([0.1, 0.5], [0.4, 0.5], green);
            if kind == NodeKind::ExtendWalls {
                line([0.4, 0.5], [0.65, 0.5], green);
                line([0.53, 0.39], [0.65, 0.5], green);
                line([0.53, 0.61], [0.65, 0.5], green);
            } else {
                line([0.4, 0.5], [0.65, 0.5], green);
                line([0.77, 0.5], [0.91, 0.5], egui::Color32::GRAY);
                line([0.57, 0.34], [0.73, 0.66], green);
            }
        }
        NodeKind::ParameterAccess => {
            line([0.1, 0.5], [0.9, 0.5], blue);
            p.circle_stroke(
                at([0.65, 0.5]),
                r.width() * 0.22,
                egui::Stroke::new(width, green),
            );
            line([0.1, 0.2], [0.4, 0.2], green);
            line([0.4, 0.2], [0.4, 0.8], green);
            line([0.1, 0.8], [0.4, 0.8], green);
        }
        NodeKind::DxfImport => {
            face(
                &[
                    [0.16, 0.05],
                    [0.65, 0.05],
                    [0.9, 0.3],
                    [0.9, 0.95],
                    [0.16, 0.95],
                ],
                egui::Color32::LIGHT_GRAY,
            );
            line([0.65, 0.05], [0.65, 0.3], blue);
            line([0.65, 0.3], [0.9, 0.3], blue);
            line([0.24, 0.77], [0.43, 0.45], blue);
            line([0.43, 0.45], [0.72, 0.79], blue);
            line([0.24, 0.77], [0.72, 0.79], blue);
        }
        NodeKind::LayerFilter => {
            for y in [0.08, 0.25, 0.42] {
                face(
                    &[
                        [0.06, y + 0.12],
                        [0.4, y],
                        [0.82, y + 0.12],
                        [0.46, y + 0.25],
                    ],
                    blue,
                );
            }
            let c = egui::Color32::from_rgb(255, 193, 82);
            for (a, b) in [
                ([0.44, 0.48], [0.97, 0.48]),
                ([0.97, 0.48], [0.77, 0.71]),
                ([0.77, 0.71], [0.77, 0.96]),
                ([0.77, 0.96], [0.64, 0.96]),
                ([0.64, 0.96], [0.64, 0.71]),
                ([0.64, 0.71], [0.44, 0.48]),
            ] {
                line(a, b, c);
            }
        }
        NodeKind::Slabs => {
            face(
                &[[0.08, 0.68], [0.42, 0.25], [0.95, 0.25], [0.62, 0.68]],
                green,
            );
            line([0.08, 0.68], [0.08, 0.8], green);
            line([0.08, 0.8], [0.62, 0.8], green);
            line([0.62, 0.8], [0.95, 0.37], green);
        }
        NodeKind::DxfWalls | NodeKind::Walls => {
            face(
                &[[0.13, 0.86], [0.13, 0.22], [0.7, 0.08], [0.7, 0.72]],
                blue,
            );
            face(&[[0.7, 0.08], [0.87, 0.2], [0.87, 0.84], [0.7, 0.72]], blue);
            if kind == NodeKind::Walls {
                line([0.13, 0.86], [0.45, 0.98], blue);
                line([0.45, 0.98], [0.95, 0.85], blue);
            }
        }
        NodeKind::Beams | NodeKind::Columns => {
            let (x0, y0, x1, y1, c) = if kind == NodeKind::Columns {
                (
                    0.32,
                    0.12,
                    0.65,
                    0.83,
                    egui::Color32::from_rgb(190, 147, 238),
                )
            } else {
                (0.08, 0.4, 0.79, 0.66, egui::Color32::from_rgb(237, 202, 75))
            };
            face(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], c);
            face(
                &[
                    [x0, y0],
                    [x0 + 0.14, y0 - 0.1],
                    [x1 + 0.14, y0 - 0.1],
                    [x1, y0],
                ],
                c,
            );
            face(
                &[
                    [x1, y0],
                    [x1 + 0.14, y0 - 0.1],
                    [x1 + 0.14, y1 - 0.1],
                    [x1, y1],
                ],
                c,
            );
        }
        NodeKind::InfoPanel => {
            line([0.08, 0.12], [0.92, 0.12], blue);
            line([0.92, 0.12], [0.92, 0.88], blue);
            line([0.92, 0.88], [0.08, 0.88], blue);
            line([0.08, 0.88], [0.08, 0.12], blue);
            p.circle_filled(at([0.25, 0.33]), width, egui::Color32::WHITE);
            for y in [0.33, 0.53, 0.73] {
                line([0.4, y], [0.78, y], green);
            }
        }
        NodeKind::Grid => {
            for t in [0.15, 0.4, 0.65, 0.9] {
                line([t, 0.1], [t, 0.9], blue);
                line([0.1, t], [0.9, t], blue);
            }
            p.circle_filled(at([0.4, 0.4]), width * 1.5, egui::Color32::WHITE);
        }
        NodeKind::Levels => {
            for y in [0.1, 0.37, 0.64] {
                face(
                    &[[0.12, y + 0.16], [0.4, y], [0.9, y], [0.62, y + 0.16]],
                    blue,
                );
            }
            line([0.1, 0.15], [0.1, 0.94], egui::Color32::LIGHT_GRAY);
        }
        NodeKind::Output => {
            face(
                &[[0.13, 0.92], [0.13, 0.18], [0.72, 0.06], [0.72, 0.8]],
                blue,
            );
            for y in [0.36, 0.59, 0.82] {
                line([0.13, y], [0.72, y - 0.12], blue);
            }
            line([0.38, 0.13], [0.38, 0.87], blue);
            p.circle_filled(
                at([0.78, 0.78]),
                r.width() * 0.23,
                egui::Color32::from_rgb(30, 62, 42),
            );
            line([0.62, 0.78], [0.73, 0.9], green);
            line([0.73, 0.9], [0.97, 0.63], green);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (App, egui::Context) {
        let mut app = App::default();
        app.generator.open = true;
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        (app, ctx)
    }
    fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
        let modifiers = events
            .iter()
            .rev()
            .find_map(|e| match e {
                egui::Event::Key { modifiers, .. }
                | egui::Event::PointerButton { modifiers, .. }
                | egui::Event::MouseWheel { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let output = crate::plan_trace::headless::pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1600., 1200.),
                )),
                events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                    .chain(events)
                    .collect(),
                ..Default::default()
            },
            |ctx| app.generator_window(ctx),
        );
        assert!(!output.shapes.is_empty());
    }
    fn pointer(p: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            },
        ]
    }
    fn click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, modifiers: egui::Modifiers) {
        frame(app, ctx, pointer(p, true, modifiers));
        frame(app, ctx, pointer(p, false, modifiers));
    }
    fn drag(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
        frame(app, ctx, pointer(from, true, egui::Modifiers::NONE));
        frame(
            app,
            ctx,
            vec![egui::Event::PointerMoved(from + (to - from) * 0.25)],
        );
        frame(app, ctx, vec![egui::Event::PointerMoved(to)]);
        frame(app, ctx, pointer(to, false, egui::Modifiers::NONE));
    }
    #[test]
    fn palette_placement_waits_for_the_canvas_click_and_supports_cancel_and_undo() {
        let (mut app, ctx) = fixture();
        let before = app.generator.data.clone();
        let canvas = app.generator.editor.canvas_rect;
        let position = canvas.center();
        app.generator.editor.placement = Some(Node::new(0, NodeKind::Integer, [0.; 2]));
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(position)]);
        assert_eq!(app.generator.data, before);
        frame(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(app.generator.editor.placement.is_none());
        assert_eq!(app.generator.data, before);

        app.generator.editor.placement = Some(Node::new(0, NodeKind::Integer, [0.; 2]));
        click(&mut app, &ctx, position, egui::Modifiers::NONE);
        let node = app.generator.data.nodes.last().unwrap();
        assert_eq!(node.kind, NodeKind::Integer);
        assert_eq!(app.generator.selected, Some(node.id));
        assert!(
            app.generator
                .editor
                .screen(node.position)
                .distance(position)
                < 0.01
        );
        assert_eq!(app.generator.data.nodes.len(), before.nodes.len() + 1);
        assert!(app.generator.editor.placement.is_none());
        app.generator.undo_graph(false);
        assert_eq!(app.generator.data, before);
    }
    #[test]
    fn property_divider_changes_value_column_position() {
        let ctx = egui::Context::default();
        let mut frame = |events| {
            let mut split = egui::Pos2::ZERO;
            let mut value_x = 0.;
            let _ = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(450., 300.),
                    )),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        ui.set_width(292.);
                        split = ui.next_widget_position()
                            + egui::vec2(
                                property_width(ui) + ui.spacing().item_spacing.x * 0.5,
                                9.,
                            );
                        property_table(ui, |ui| {
                            property_row(ui, "Шаг X, мм", |ui| {
                                value_x = ui.label("1000").rect.left();
                            });
                        });
                    });
                },
            );
            (split, value_x)
        };
        frame(vec![]);
        let (split, initial_x) = frame(vec![]);
        let next = split + egui::vec2(32., 0.);
        frame(pointer(split, true, egui::Modifiers::NONE));
        frame(vec![egui::Event::PointerMoved(next)]);
        frame(pointer(next, false, egui::Modifiers::NONE));
        let (_, value_x) = frame(vec![]);
        assert!((value_x - initial_x - 32.).abs() < 1.);
    }
    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }
    #[test]
    fn graph_copy_paste_remaps_internal_links_keeps_ownership_and_is_atomic_at_limit() {
        let mut state = State::default();
        state.data.owned.insert("manual-proof".into(), 900);
        state.editor.nodes = BTreeSet::from([1, 2, 3, 5]);
        state.copy_nodes();
        state.paste_nodes(egui::vec2(800., 500.)).unwrap();
        assert_eq!(state.editor.nodes, BTreeSet::from([6, 7, 8]));
        assert!(state.data.edges.iter().any(|e| key(e) == (6, 8, 0, 0)));
        assert!(state.data.edges.iter().any(|e| key(e) == (7, 8, 1, 0)));
        assert!(!state.data.edges.iter().any(|e| e.from == 8 && e.to == 5));
        assert_eq!(state.data.owned["manual-proof"], 900);
        assert_eq!(
            state
                .data
                .nodes
                .iter()
                .filter(|n| n.kind == NodeKind::Output)
                .count(),
            1
        );
        state.undo_graph(false);
        assert_eq!(state.data.nodes, Data::default().nodes);
        state.undo_graph(true);
        assert_eq!(state.data.nodes.len(), 8);
        for id in 9..=(MAX_NODES as u64 - 1) {
            state
                .data
                .nodes
                .push(Node::new(id, NodeKind::LayerFilter, [0., 0.]));
        }
        let before = state.data.clone();
        assert!(state.paste_nodes(egui::Vec2::ZERO).is_err());
        assert_eq!(state.data, before);
    }
    #[test]
    fn nonzero_output_drag_copy_and_undo_keep_selected_component() {
        let (mut app, ctx) = fixture();
        app.generator.data.nodes = vec![
            Node::new(1, NodeKind::Vector, [20., 30.]),
            Node::new(2, NodeKind::Components, [260., 30.]),
            Node::new(3, NodeKind::ParameterAccess, [500., 30.]),
            Node::new(4, NodeKind::Point, [500., 220.]),
            Node::new(5, NodeKind::Output, [20., 240.]),
        ];
        app.generator.data.edges.clear();
        app.generator.data.nodes[0].value.xyz = [10., 20., 30.];
        app.generator.data.nodes[2].parameter = Some(ParameterKey::X);
        app.generator.data.connect(1, 2, 0).unwrap();
        app.generator.data.connect(3, 4, 3).unwrap();
        frame(&mut app, &ctx, vec![]);
        let a = app
            .generator
            .editor
            .port(&app.generator.data, Port::OutAt(2, 2))
            .unwrap();
        let b = app
            .generator
            .editor
            .port(&app.generator.data, Port::In(3, 0))
            .unwrap();
        drag(&mut app, &ctx, a, b);
        assert!(app
            .generator
            .data
            .edges
            .iter()
            .any(|e| e.from == 2 && e.to == 3 && e.output == 2));
        assert!(
            matches!(app.generator.data.payload(4,0,&[]).unwrap(),Value::Points(p) if p[0][0]==30.)
        );
        app.generator.editor.nodes = BTreeSet::from([1, 2, 3, 4]);
        app.generator.copy_nodes();
        app.generator.paste_nodes(egui::vec2(50., 350.)).unwrap();
        assert!(app
            .generator
            .data
            .edges
            .iter()
            .any(|e| e.from == 7 && e.to == 8 && e.output == 2));
        app.generator.undo_graph(false);
        assert_eq!(app.generator.data.nodes.len(), 5);
    }
    #[test]
    fn copied_and_undoable_sources_reserve_underlay_ids_after_node_removal() {
        let mut app = App::default();
        let mut n = Node::new(6, NodeKind::DxfImport, [0., 0.]);
        n.underlay = Some(77);
        app.generator.data.nodes.push(n);
        app.generator.select_node(6, egui::Modifiers::NONE);
        app.generator.copy_nodes();
        app.generator.delete_selection();
        assert_eq!(app.generator.max_underlay_reference(), 77);
        app.append_dxf(Drawing {
            unit_mm: 1.,
            name: "Другой.dxf".into(),
            ..Default::default()
        });
        assert_eq!(app.underlays[0].id, 78);
        app.generator.undo_graph(false);
        assert_eq!(app.generator.data.node(6).unwrap().underlay, Some(77));
        assert!(app.generator.data.dxf_geometry(6, &app.underlays).is_err());
    }
    #[test]
    fn graph_zoom_keeps_cursor_anchor_and_node_positions_and_stops_at_limits() {
        let (mut app, ctx) = fixture();
        let p = app.generator.editor.canvas_rect.center();
        let anchor = app.generator.editor.world(p);
        let nodes = app.generator.data.nodes.clone();
        let initial_zoom = app.generator.editor.zoom;
        frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Wheel,
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., 100.),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(app.generator.editor.zoom > initial_zoom);
        assert!((app.generator.editor.world(p) - anchor).length() < 1e-3);
        assert_eq!(app.generator.data.nodes, nodes);
        app.generator.editor.zoom_at(p, 100.);
        assert_eq!(app.generator.editor.zoom, 2.5);
        app.generator.editor.zoom_at(p, 0.001);
        assert_eq!(app.generator.editor.zoom, 0.1);
        assert!((app.generator.editor.world(p) - anchor).length() < 1e-3);
    }
    #[test]
    fn graph_connects_by_drag_in_both_directions_and_cancels_bad_drop() {
        let (mut app, ctx) = fixture();
        app.generator.data.edges.retain(|e| key(e) != (1, 3, 0, 0));
        let out = app
            .generator
            .editor
            .port(&app.generator.data, Port::Out(1))
            .unwrap();
        let input = app
            .generator
            .editor
            .port(&app.generator.data, Port::In(3, 0))
            .unwrap();
        drag(&mut app, &ctx, out, input);
        assert!(app
            .generator
            .data
            .edges
            .iter()
            .any(|e| key(e) == (1, 3, 0, 0)));
        app.generator.data.edges.retain(|e| key(e) != (1, 3, 0, 0));
        frame(&mut app, &ctx, vec![]);
        drag(&mut app, &ctx, input, out);
        assert!(app
            .generator
            .data
            .edges
            .iter()
            .any(|e| key(e) == (1, 3, 0, 0)));
        let edges = app.generator.data.edges.clone();
        let wrong = app
            .generator
            .editor
            .port(&app.generator.data, Port::In(3, 5))
            .unwrap();
        drag(&mut app, &ctx, out, wrong);
        assert_eq!(app.generator.data.edges, edges);
        let outside = app.generator.editor.canvas_rect.max + egui::vec2(30., 30.);
        drag(&mut app, &ctx, out, outside);
        assert_eq!(app.generator.data.edges, edges);
        assert!(app.generator.editor.dragging.is_none());
        app.generator.data.edges.retain(|e| key(e) != (1, 3, 0, 0));
        let position = app.generator.data.node(3).unwrap().position;
        let blocker = app.generator.data.nodes.iter().map(|n| n.id).max().unwrap() + 1;
        app.generator.data.nodes.push(Node::new(
            blocker,
            NodeKind::Grid,
            [position[0] - 10., position[1]],
        ));
        frame(&mut app, &ctx, vec![]);
        drag(&mut app, &ctx, out, input);
        assert!(
            !app.generator
                .data
                .edges
                .iter()
                .any(|e| key(e) == (1, 3, 0, 0)),
            "covered ports must not be drop targets"
        );
    }
    #[test]
    fn graph_selects_multiple_wires_deletes_and_undoes_them_without_touching_model() {
        let (mut app, ctx) = fixture();
        let contours = app.contours.clone();
        let midpoint = |state: &State, e: &Edge| {
            bezier(
                controls(
                    state
                        .editor
                        .port(&state.data, Port::out(e.from, e.output))
                        .unwrap(),
                    state
                        .editor
                        .port(&state.data, Port::In(e.to, e.input))
                        .unwrap(),
                    state.editor.zoom,
                ),
                0.5,
            )
        };
        let first = app.generator.data.edges[0].clone();
        let second = app.generator.data.edges[3].clone();
        let p = midpoint(&app.generator, &first);
        click(&mut app, &ctx, p, egui::Modifiers::NONE);
        assert!(app.generator.editor.edges.contains(&key(&first)));
        let p = midpoint(&app.generator, &second);
        click(&mut app, &ctx, p, egui::Modifiers::SHIFT);
        assert_eq!(app.generator.editor.edges.len(), 2);
        let before = app.generator.data.edges.clone();
        frame(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Delete, egui::Modifiers::NONE)],
        );
        assert_eq!(app.generator.data.edges.len(), before.len() - 2);
        assert_eq!(app.contours, contours);
        frame(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Z, egui::Modifiers::CTRL)],
        );
        assert_eq!(app.generator.data.edges, before);
    }
    #[test]
    fn graph_header_group_drag_copy_and_escape_are_real_input_operations() {
        let (mut app, ctx) = fixture();
        for (id, mods) in [(1, egui::Modifiers::NONE), (2, egui::Modifiers::SHIFT)] {
            let p = app
                .generator
                .editor
                .card(app.generator.data.node(id).unwrap())
                .min
                + egui::vec2(50., 16.);
            click(&mut app, &ctx, p, mods);
        }
        assert_eq!(app.generator.editor.nodes, BTreeSet::from([1, 2]));
        let before = app.generator.data.nodes.clone();
        let p = app
            .generator
            .editor
            .card(app.generator.data.node(1).unwrap())
            .min
            + egui::vec2(50., 16.);
        drag(&mut app, &ctx, p, p + egui::vec2(30., 25.));
        for id in [1, 2] {
            let old = before.iter().find(|n| n.id == id).unwrap();
            let new = app.generator.data.node(id).unwrap();
            assert!(
                (new.position[0] - old.position[0] - 30. / app.generator.editor.zoom).abs() < 1e-3
            );
        }
        frame(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::C, egui::Modifiers::CTRL)],
        );
        frame(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::V, egui::Modifiers::CTRL)],
        );
        assert_eq!(app.generator.data.nodes.len(), before.len() + 2);
        frame(
            &mut app,
            &ctx,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        assert!(app.generator.editor.nodes.is_empty());
        assert!(app.generator.editor.pending.is_none());
    }
    #[test]
    fn graph_window_height_and_canvas_follow_vertical_resize_in_both_directions() {
        let (mut app, ctx) = fixture();
        let before = app.generator.editor.window_rect;
        let canvas = app.generator.editor.canvas_rect;
        let corner = before.max - egui::vec2(3., 3.);
        drag(&mut app, &ctx, corner, corner + egui::vec2(0., 120.));
        frame(&mut app, &ctx, vec![]);
        let grown = app.generator.editor.window_rect;
        assert!(
            grown.height() > before.height() + 70.,
            "before={before:?}, after={grown:?}"
        );
        assert!(app.generator.editor.canvas_rect.height() > canvas.height() + 70.);
        let corner = grown.max - egui::vec2(3., 3.);
        drag(&mut app, &ctx, corner, corner - egui::vec2(0., 100.));
        frame(&mut app, &ctx, vec![]);
        assert!(app.generator.editor.window_rect.height() < grown.height() - 60.);
    }
    #[test]
    fn graph_typed_connection_failure_and_output_deletion_preserve_graph() {
        let mut state = State::default();
        let before = state.data.clone();
        state.connect_ports(Port::Out(1), Port::In(3, 1));
        assert_eq!(state.data, before);
        state.editor.nodes.insert(5);
        state.delete_selection();
        assert_eq!(state.data, before);
        state.data.dxf_template(Some(1), 1);
        state
            .data
            .nodes
            .push(Node::new(5, NodeKind::LayerFilter, [0., 0.]));
        state.connect_ports(Port::Out(2), Port::In(5, 0));
        let before = state.data.clone();
        state.connect_ports(Port::Out(5), Port::In(2, 0));
        assert_eq!(state.data, before);
    }
    #[test]
    fn graph_middle_pan_and_click_connections_work_after_zoom() {
        let (mut app, ctx) = fixture();
        let p = app.generator.editor.canvas_rect.center();
        let anchor = app
            .generator
            .editor
            .port(&app.generator.data, Port::Out(1))
            .unwrap();
        app.generator
            .editor
            .zoom_at(anchor, app.generator.editor.zoom * 1.2);
        frame(&mut app, &ctx, vec![]);
        let before = app.generator.editor.pan;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Middle,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(p), button(p, true)],
        );
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(p + egui::vec2(35., 20.))],
        );
        frame(
            &mut app,
            &ctx,
            vec![button(p + egui::vec2(35., 20.), false)],
        );
        assert!((app.generator.editor.pan - before - egui::vec2(35., 20.)).length() < 1e-3);
        app.generator.data.edges.retain(|e| key(e) != (1, 3, 0, 0));
        let out = app
            .generator
            .editor
            .port(&app.generator.data, Port::Out(1))
            .unwrap();
        let input = app
            .generator
            .editor
            .port(&app.generator.data, Port::In(3, 0))
            .unwrap();
        assert!(app.generator.editor.canvas_rect.contains(out));
        assert!(app.generator.editor.canvas_rect.contains(input));
        click(&mut app, &ctx, out, egui::Modifiers::NONE);
        click(&mut app, &ctx, input, egui::Modifiers::NONE);
        assert!(app
            .generator
            .data
            .edges
            .iter()
            .any(|e| key(e) == (1, 3, 0, 0)));
    }
}
