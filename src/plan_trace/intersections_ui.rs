use super::*;
use crate::plan_trace::{
    columns,
    intersections::{self, Graph, PreviewLine, Segment},
};
use std::collections::BTreeSet;

const INTERSECTION_INK: Color32 = Color32::from_rgb(25, 110, 255);
const ENDPOINT_INK: Color32 = Color32::from_rgb(136, 224, 255);

fn endpoint_cross(p: Pos2) -> [[Pos2; 2]; 2] {
    [egui::vec2(3.5, 3.5), egui::vec2(3.5, -3.5)].map(|d| [p - d, p + d])
}

fn paint_segment_number(painter: &egui::Painter, rect: Rect, number: usize, at: Pos2) {
    if !rect.contains(at) {
        return;
    }
    let galley = painter.layout_no_wrap(
        number.to_string(),
        egui::FontId::proportional(11.),
        Color32::WHITE,
    );
    let area = Rect::from_center_size(at, galley.size());
    painter.rect_filled(area.expand(2.), 2., Color32::from_rgb(12, 43, 86));
    painter.galley(area.min, galley, Color32::WHITE);
}

#[derive(Default)]
struct PlanCache {
    world_key: Vec<u64>,
    lines: Vec<[Point; 2]>,
    points: Vec<Point>,
    segments: Vec<(usize, [Point; 2])>,
    numbers: Vec<(usize, Pos2)>,
    screen_key: Vec<u64>,
    mesh: std::sync::Arc<egui::Mesh>,
}
struct SpatialIntersections {
    key: Vec<u64>,
    vertices: std::sync::Arc<Vec<spatial_depth::Vertex>>,
    numbers: Vec<(usize, Pos2, f64)>,
}
type PreviewResult = Result<(Graph, Result<Option<Vec<PreviewLine>>, String>), String>;
type IntersectionJob = mpsc::Receiver<PreviewResult>;

// Diagnostics and «Пересечь» must use the same geometric cuts and numbering.
pub(super) fn build_preview(
    source: &[Contour],
    layout: Option<&crate::plan_trace::building_mesh::Layout>,
    settings: &crate::plan_trace::fem::shell::Settings,
    align: bool,
) -> PreviewResult {
    let filtered;
    let source = if settings.independent_cuts {
        filtered = source
            .iter()
            .filter(|c| !crate::plan_trace::fem::cut_forces::is_cut(c))
            .cloned()
            .collect::<Vec<_>>();
        filtered.as_slice()
    } else {
        source
    };
    let graph = intersections::build(source, layout, settings.extent())?;
    let rigid = (|| {
        if !settings.rigid_columns
            && !source
                .iter()
                .any(|c| c.kind == Kind::Support && c.placement.wall_rigid_zones)
        {
            return Ok(None);
        }
        let alignment = match layout {
            Some(layout) if align => boundary_alignment::prepare_for_preview(source, layout)?,
            _ => Default::default(),
        };
        let source = alignment.sources(source)?;
        let rigid = columns::rigid_intersection_segments(&source, settings, layout, align)?;
        if rigid.is_empty() {
            return Ok(None);
        }
        intersections::preview_with_rigid(&graph, rigid).map(Some)
    })();
    Ok((graph, rigid))
}

pub(super) fn numbered_segments<'a>(
    graph: &'a Graph,
    preview: Option<&'a [PreviewLine]>,
) -> impl Iterator<Item = (usize, Option<u64>, &'a Segment)> {
    preview
        .is_none()
        .then_some(graph.lines.as_slice())
        .into_iter()
        .flatten()
        .map(|line| (None, line))
        .chain(
            preview
                .into_iter()
                .flatten()
                .map(|(floor, line)| (*floor, line)),
        )
        .enumerate()
        .map(|(i, (floor, line))| (i + 1, floor, line))
}

pub(super) struct State {
    plan: std::cell::RefCell<PlanCache>,
    spatial: std::cell::RefCell<Option<SpatialIntersections>>,
    revision: u64,
    pub show: bool,
    pub numbers: bool,
    pub tolerance: f64,
    pub graph: Graph,
    preview_lines: Option<Vec<PreviewLine>>,
    rigid_signature: Option<(column_render::MeshSections, bool)>,
    pub current: bool,
    source: Vec<Contour>,
    layout: Option<crate::plan_trace::building_mesh::Layout>,
    legacy: [f64; 2],
    job: Option<IntersectionJob>,
    ready: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            plan: Default::default(),
            spatial: Default::default(),
            revision: 0,
            show: false,
            numbers: false,
            tolerance: 10.,
            graph: Graph::default(),
            preview_lines: None,
            rigid_signature: None,
            current: false,
            source: vec![],
            layout: None,
            legacy: [0.; 2],
            job: None,
            ready: false,
        }
    }
}
impl State {
    pub(super) fn with_tolerance(tolerance: f64) -> Self {
        Self {
            tolerance,
            ..Default::default()
        }
    }
}
impl App {
    pub(super) fn refresh_intersection_state(&mut self) {
        self.intersections.current = self.intersections.ready
            && self.intersections.legacy == self.support_height.extent()
            && self.intersections.layout == self.building_layout()
            && model::same_mesh_input(&self.intersections.source, &self.operation_sources());
        if self.intersections.preview_lines.is_some()
            && self.intersections.rigid_signature.as_ref()
                != Some(&(self.column_signature(), self.mesh_options.align_joints))
        {
            self.intersections.preview_lines = None;
            self.intersections.rigid_signature = None;
            self.intersections.revision = self.intersections.revision.wrapping_add(1);
        }
    }

    pub(super) fn poll_intersections(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.intersections.job {
            match rx.try_recv() {
                Ok(result) => {
                    self.intersections.job = None;
                    match result {
                        Ok((graph, rigid_preview)) => {
                            let (preview_lines, warning) = match rigid_preview {
                                Ok(segments) => (segments, String::new()),
                                Err(error) => {
                                    self.intersections.rigid_signature = None;
                                    (None, format!(" · Контуры АЖТ: {error}"))
                                }
                            };
                            self.status = format!(
                                "Найдены пересечения: линий {}, точек {}{warning}",
                                preview_lines.as_ref().map_or(graph.lines.len(), Vec::len),
                                graph.points.len()
                            );
                            self.intersections.revision =
                                self.intersections.revision.wrapping_add(1);
                            self.intersections.graph = graph;
                            self.intersections.preview_lines = preview_lines;
                            self.intersections.ready = true;
                            self.intersections.show = true;
                            ctx.request_repaint();
                        }
                        Err(e) => self.status = e,
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.intersections.job = None;
                    self.status = "Построение пересечений прервано".into();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(50));
                }
            }
        }
        if self.intersections.show {
            self.refresh_intersection_state();
        }
    }

    pub(super) fn intersections_running(&self) -> bool {
        self.intersections.job.is_some()
    }
    pub(super) fn start_intersections(&mut self, ctx: &egui::Context) {
        self.sync_stiffness_sources();
        let source = self.operation_sources();
        let layout = self.building_layout();
        let legacy = self.support_height.extent();
        let settings = self.support_height.clone();
        let align = self.mesh_options.align_joints;
        self.intersections.rigid_signature = Some((self.column_signature(), align));
        self.intersections.source = source.clone();
        self.intersections.layout = layout.clone();
        self.intersections.legacy = legacy;
        self.intersections.ready = false;
        self.intersections.current = false;
        self.intersections.preview_lines = None;
        let (tx, rx) = mpsc::channel();
        self.intersections.job = Some(rx);
        let ctx = ctx.clone();
        crate::plan_trace::platform::spawn(move || {
            let result = build_preview(&source, layout.as_ref(), &settings, align);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    pub(super) fn intersection_controls(&mut self, ui: &mut egui::Ui) {
        if !self.intersections.show {
            self.refresh_intersection_state();
        }
        if ui
            .add_enabled(
                !self.input_locked
                    && self.intersections.job.is_none()
                    && self.mode.is_none()
                    && !self.contours.is_empty(),
                egui::Button::new("Пересечь"),
            )
            .clicked()
        {
            self.start_intersections(ui.ctx());
        }
        ui.checkbox(&mut self.intersections.show, "Показать пересечения");
        ui.add_enabled(
            self.intersections.show,
            egui::Checkbox::new(
                &mut self.intersections.numbers,
                "Номера сегментов пересечений",
            ),
        );
        if self.intersections.job.is_some() {
            ui.spinner();
        }
    }
    pub(super) fn intersection_segments(
        &self,
        spatial: bool,
    ) -> impl Iterator<Item = (usize, &Segment)> {
        numbered_segments(
            &self.intersections.graph,
            self.intersections.preview_lines.as_deref(),
        )
        .filter_map(move |(number, floor, line)| {
            (spatial || !self.building.enabled || floor.is_none_or(|id| id == self.building.active))
                .then_some((number, line))
        })
    }

    pub(super) fn full_preview_matches(&self) -> bool {
        let state = &self.intersections;
        state.ready
            && state.source == self.contours
            && state.legacy == self.support_height.extent()
            && state.layout == self.building_layout()
            && state.rigid_signature.as_ref()
                == Some(&(self.column_signature(), self.mesh_options.align_joints))
    }
    pub(super) fn intersection_owner_visible(&self, id: u64) -> bool {
        self.view_contour(id)
            .is_some_and(|c| !self.object_hidden(c) && self.on_view_floor(c))
    }
    pub(super) fn paint_intersections(&self, painter: &egui::Painter, rect: Rect, camera: Camera) {
        if self.fe_isolated() || !self.intersections.show || !self.intersections.current {
            return;
        }
        let world_key = vec![
            self.intersections.revision,
            self.intersections.graph.lines.as_ptr() as u64,
            self.intersections.graph.lines.len() as u64,
            self.intersections.graph.points.len() as u64,
            self.view_visibility.revision as u64,
            self.building.active,
            self.building.enabled as u64,
            self.drawing_visibility.support_storeys as u64,
        ];
        let mut cache = self.intersections.plan.borrow_mut();
        if cache.world_key != world_key {
            let visible = self
                .contours
                .iter()
                .filter(|c| !self.object_hidden(c) && self.on_view_floor(c))
                .map(|c| c.id)
                .collect::<std::collections::BTreeSet<_>>();
            let mut groups = BTreeMap::<[i64; 3], ([f64; 2], f64, Vec<[f64; 2]>)>::new();
            let mut points = BTreeMap::<[i64; 2], Point>::new();
            cache.segments.clear();
            for (number, line) in self.intersection_segments(false) {
                if !line.owners.iter().any(|id| visible.contains(id)) {
                    continue;
                }
                let e = line.ends.map(|p| [p[0], p[1]]);
                cache.segments.push((number, e));
                let d = [e[1][0] - e[0][0], e[1][1] - e[0][1]];
                let length = d[0].hypot(d[1]);
                if length < 1e-5 {
                    points
                        .entry(e[0].map(|v| (v * 1e5).round() as i64))
                        .or_insert(e[0]);
                    continue;
                }
                let mut axis = d.map(|v| v / length);
                if axis[0] < -1e-10 || axis[0].abs() < 1e-10 && axis[1] < 0. {
                    axis = axis.map(|v| -v);
                }
                let offset = -axis[1] * e[0][0] + axis[0] * e[0][1];
                let key = [
                    (axis[0] * 1e9).round() as i64,
                    (axis[1] * 1e9).round() as i64,
                    (offset * 1e4).round() as i64,
                ];
                let group = groups.entry(key).or_insert((axis, offset, vec![]));
                let mut interval = e.map(|p| p[0] * group.0[0] + p[1] * group.0[1]);
                interval.sort_by(f64::total_cmp);
                group.2.push(interval);
            }
            let mut lines = vec![];
            for (_, (axis, offset, mut intervals)) in groups {
                intervals.sort_by(|a, b| a[0].total_cmp(&b[0]));
                let mut merged = Vec::<[f64; 2]>::new();
                for v in intervals {
                    if let Some(last) = merged.last_mut().filter(|last| v[0] <= last[1] + 1e-5) {
                        last[1] = last[1].max(v[1]);
                    } else {
                        merged.push(v);
                    }
                }
                for v in merged {
                    lines.push(v.map(|t| {
                        [
                            axis[0] * t - axis[1] * offset,
                            axis[1] * t + axis[0] * offset,
                        ]
                    }));
                }
            }
            for (p, ids) in &self.intersections.graph.points {
                if ids.iter().any(|id| visible.contains(id)) {
                    points
                        .entry([p[0], p[1]].map(|v| (v * 1e5).round() as i64))
                        .or_insert([p[0], p[1]]);
                }
            }
            cache.lines = lines;
            cache.points = points.into_values().collect();
            cache.world_key = world_key;
            cache.screen_key.clear();
        }
        let ppp = painter.ctx().pixels_per_point();
        let mut screen_key = vec![
            camera.center[0].to_bits(),
            camera.center[1].to_bits(),
            camera.zoom.to_bits(),
            camera.angle.to_bits(),
            rect.min.x.to_bits() as u64,
            rect.min.y.to_bits() as u64,
            rect.max.x.to_bits() as u64,
            rect.max.y.to_bits() as u64,
            ppp.to_bits() as u64,
            self.intersections.numbers as u64,
        ];
        if let Some(plane) = camera.plane {
            screen_key.extend(plane.iter().flatten().map(|v| v.to_bits()));
        }
        if cache.screen_key != screen_key {
            let mut mesh = egui::Mesh::default();
            let ink = INTERSECTION_INK;
            let dot = |mesh: &mut egui::Mesh, p: Pos2| {
                if !rect.expand(3.).contains(p) {
                    return;
                }
                let center = mesh.vertices.len() as u32;
                mesh.colored_vertex(p, ink);
                for i in 0..12 {
                    let a = i as f32 * std::f32::consts::TAU / 12.;
                    mesh.colored_vertex(p + egui::vec2(a.cos(), a.sin()) * 3., ink);
                }
                for i in 0..12 {
                    mesh.add_triangle(center, center + 1 + i, center + 1 + (i + 1) % 12);
                }
            };
            for e in &cache.lines {
                if let Some(e) = clip_line(
                    camera.screen64(e[0], rect),
                    camera.screen64(e[1], rect),
                    rect.expand(3.),
                ) {
                    if e[0].distance(e[1]) < 1. {
                        dot(&mut mesh, e[0]);
                    } else {
                        crate::plan_trace::render_cache::line(&mut mesh, e[0], e[1], 5., ink, ppp);
                    }
                }
            }
            for &p in &cache.points {
                dot(&mut mesh, camera.screen(p, rect));
            }
            let mut numbers = Vec::new();
            if self.intersections.numbers {
                for &(number, e) in &cache.segments {
                    let [a, b] = e.map(|p| camera.screen(p, rect));
                    for p in [a, b].into_iter().filter(|p| rect.expand(4.).contains(*p)) {
                        for [a, b] in endpoint_cross(p) {
                            crate::plan_trace::render_cache::line(
                                &mut mesh,
                                a,
                                b,
                                1.5,
                                ENDPOINT_INK,
                                ppp,
                            );
                        }
                    }
                    let at = a.lerp(b, 0.5);
                    if rect.contains(at) {
                        numbers.push((number, at));
                    }
                }
            }
            cache.numbers = numbers;
            cache.mesh = std::sync::Arc::new(mesh);
            cache.screen_key = screen_key;
        }
        crate::plan_trace::render_cache::paint(painter, rect, cache.mesh.clone());
        for &(number, at) in &cache.numbers {
            paint_segment_number(painter, rect, number, at);
        }
    }
    pub(super) fn spatial_intersections(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
        occlusion: Option<&spatial_results::Occlusion>,
    ) {
        if self.fe_isolated() || !self.intersections.show || !self.intersections.current {
            return;
        }
        let mut key = vec![
            self.intersections.revision,
            self.view_visibility.revision as u64,
            self.spatial.source_revision as u64,
            self.building.active,
            self.intersections.numbers as u64,
        ];
        for p in [
            [0., 0., 0.],
            [1000., 0., 0.],
            [0., 1000., 0.],
            [0., 0., 1000.],
        ] {
            let q = project(p);
            key.extend([
                q.0.x.to_bits() as u64,
                q.0.y.to_bits() as u64,
                q.1.to_bits(),
            ]);
        }
        key.extend([
            rect.left().to_bits() as u64,
            rect.top().to_bits() as u64,
            rect.width().to_bits() as u64,
            rect.height().to_bits() as u64,
        ]);
        for (i, p) in self.sections.active_planes() {
            key.extend(p.normal(i).map(f64::to_bits));
            key.extend([p.offset(i).to_bits(), p.positive as u64]);
        }
        if !self
            .intersections
            .spatial
            .borrow()
            .as_ref()
            .is_some_and(|cache| cache.key == key)
        {
            *self.intersections.spatial.borrow_mut() =
                Some(self.build_spatial_intersections(rect, project, projected, key));
        }
        let spatial = self.intersections.spatial.borrow();
        let cache = spatial.as_ref().unwrap();
        spatial_depth::paint_layer(
            painter,
            rect,
            cache.vertices.clone(),
            spatial_depth::Layer::Intersections,
        );
        for &(number, point, depth) in &cache.numbers {
            if occlusion.is_none_or(|o| o.visible(point, depth)) {
                paint_segment_number(painter, rect, number, point);
            }
        }
    }

    fn build_spatial_intersections(
        &self,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
        key: Vec<u64>,
    ) -> SpatialIntersections {
        let visible = self
            .contours
            .iter()
            .filter(|c| !self.object_hidden(c) && self.on_view_floor(c))
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        let mut b = spatial_depth::Builder::new(rect, projected);
        let mut numbers = Vec::new();
        // A shared vertex needs one cross. Use world coordinates so points at
        // different depths still participate in the depth test independently.
        let mut marked = std::collections::HashSet::new();
        let viewport = rect.expand(5.);
        for (number, line) in self.intersection_segments(true) {
            if !line.owners.iter().any(|id| visible.contains(id)) {
                continue;
            }
            let Some(interval) = self.sections.segment_interval(line.ends) else {
                continue;
            };
            let [a, c] = line.ends;
            let at = |t: f64| std::array::from_fn(|i| a[i] + t * (c[i] - a[i]));
            let endpoints = interval.map(|t| project(at(t)));
            if !Rect::from_two_pos(endpoints[0].0, endpoints[1].0).intersects(viewport) {
                continue;
            }
            let start = b.vertices.len();
            b.line(endpoints, 5., INTERSECTION_INK);
            if b.vertices.len() > start {
                b.anchor_recent(
                    6,
                    &[
                        endpoints[0],
                        endpoints[1],
                        endpoints[1],
                        endpoints[0],
                        endpoints[1],
                        endpoints[0],
                    ],
                    0.0015,
                );
            }
            if self.intersections.numbers {
                for p in line.ends.into_iter().filter(|&p| self.sections.contains(p)) {
                    let anchor = project(p);
                    if !viewport.contains(anchor.0) || !marked.insert(p.map(f64::to_bits)) {
                        continue;
                    }
                    for stroke in endpoint_cross(anchor.0) {
                        b.line(stroke.map(|p| (p, anchor.1)), 1.5, ENDPOINT_INK);
                        b.anchor_recent(6, &[anchor], 0.002);
                    }
                }
                if interval[0] <= 0.5 && interval[1] >= 0.5 {
                    let (point, depth) = project(at(0.5));
                    if rect.contains(point) {
                        numbers.push((number, point, depth));
                    }
                }
            }
        }
        for (p, ids) in &self.intersections.graph.points {
            if self.sections.contains(*p) && ids.iter().any(|id| visible.contains(id)) {
                let p = project(*p);
                if !viewport.contains(p.0) {
                    continue;
                }
                let corners = [
                    Vec2::new(-2., -2.),
                    Vec2::new(2., -2.),
                    Vec2::new(2., 2.),
                    Vec2::new(-2., 2.),
                ]
                .map(|d| (p.0 + d, p.1));
                for i in [[0, 1, 2], [0, 2, 3]] {
                    b.triangle(i.map(|i| corners[i]), INTERSECTION_INK, 0.);
                }
            }
        }
        SpatialIntersections {
            key,
            vertices: std::sync::Arc::new(b.vertices),
            numbers,
        }
    }
    pub(super) fn wall_connection_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Порог, мм");
            ui.add(
                mini_fem::numeric::drag(&mut self.intersections.tolerance)
                    .update_while_editing(false)
                    .range(0.001..=10000.),
            );
            let ready = !self.input_locked
                && !self.is_kind_locked(Kind::Support)
                && self.mode.is_none()
                && self.drag.is_none();
            for (trim, label) in [(false, "Дотянуть"), (true, "Подрезать")] {
                if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                    if let Err(e) = self.connect_wall_ends(trim) {
                        self.status = e;
                    }
                }
            }
            let beams_ready=!self.input_locked && !self.is_kind_locked(Kind::Beam) && self.mode.is_none() && self.drag.is_none();
            if ui.add_enabled(beams_ready,egui::Button::new("Балки к плитам")).on_hover_text("Привязать вершины балок к ближайшей границе плиты на той же отметке в пределах порога. Выделите также смежные балки, чтобы сохранить общие вершины. Ctrl+Z — отмена.").clicked() {
                if let Err(e)=self.snap_beams_to_slabs(){self.status=e;}
            }
        });
    }
    fn snap_beams_to_slabs(&mut self) -> Result<usize, String> {
        if self.input_locked || self.is_kind_locked(Kind::Beam) {
            return Err("Снимите блокировку балок и исходных данных".into());
        }
        let tolerance = self.intersections.tolerance;
        if !tolerance.is_finite() || tolerance <= 0. {
            return Err("Порог должен быть положительным".into());
        }
        let mut boundaries = vec![];
        for c in self.contours.iter().filter(|c| c.kind == Kind::Slab) {
            let mut path = c.mesh_boundary(self.mesh_size)?;
            if path.len() < 3 {
                continue;
            }
            path.push(path[0]);
            let z = self.source_heights(c)[0];
            for e in path.windows(2) {
                boundaries.push((z, [e[0], e[1]]));
            }
        }
        let mut next = self.contours.clone();
        let mut changed = BTreeSet::new();
        let mut count = 0;
        let movement_locked = self.movement_locked_contours();
        for (i, c) in self.contours.iter().enumerate().filter(|(_, c)| {
            c.kind == Kind::Beam
                && !c.is_free_beam()
                && self.operation_target(c.id)
                && !movement_locked.contains(&c.id)
                && c.curves.is_empty()
        }) {
            let z = self.source_heights(c)[0];
            for (j, &p) in c.points.iter().enumerate() {
                let nearest = boundaries
                    .iter()
                    .filter(|(h, _)| (*h - z).abs() < 1e-5)
                    .filter_map(|(_, [a, b])| {
                        let d = [b[0] - a[0], b[1] - a[1]];
                        let l = d[0] * d[0] + d[1] * d[1];
                        if l <= 1e-12 {
                            return None;
                        }
                        let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l).clamp(0., 1.);
                        let q = [a[0] + t * d[0], a[1] + t * d[1]];
                        let distance = (p[0] - q[0]).hypot(p[1] - q[1]);
                        (distance <= tolerance).then_some((distance, q))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                let Some((distance, q)) = nearest else {
                    continue;
                };
                if distance <= 1e-5 {
                    continue;
                }
                if let Some(other) = self.contours.iter().find(|b| {
                    b.id != c.id
                        && b.kind == Kind::Beam
                        && !b.is_free_beam()
                        && (!self.operation_target(b.id) || movement_locked.contains(&b.id))
                        && (self.source_heights(b)[0] - z).abs() < 1e-5
                        && b.points
                            .iter()
                            .any(|r| (p[0] - r[0]).hypot(p[1] - r[1]) < 1e-5)
                }) {
                    if movement_locked.contains(&other.id) {
                        continue;
                    }
                    return Err(format!(
                        "Для сохранения общей вершины выделите также балку {}",
                        other.id
                    ));
                }
                next[i].points[j] = q;
                changed.insert(i);
                count += 1;
            }
        }
        for &i in &changed {
            model::validate_candidate(&next, &next[i])
                .map_err(|e| format!("Балка {}: {e}", next[i].id))?;
        }
        if count > 0 {
            self.history.push(self.contours.clone());
            self.contours = next;
            self.clear_mesh();
            self.spatial.cache_reset();
            self.rebuild_index();
            self.intersections.current = false;
        }
        self.status = format!("Привязано вершин балок к плитам: {count}. Ctrl+Z — отменить");
        Ok(count)
    }
    pub(super) fn connect_wall_ends(&mut self, trim: bool) -> Result<usize, String> {
        if self.input_locked || self.is_kind_locked(Kind::Support) {
            return Err("Снимите блокировку стен и исходных данных".into());
        }
        let h = self.intersections.tolerance;
        if !h.is_finite() || h <= 0. {
            return Err("Порог должен быть положительным".into());
        }
        let layout = self.building_layout();
        let legacy = self.support_height.extent();
        let original = &self.contours;
        let movement_locked = self.movement_locked_contours();
        let movable = |id| self.operation_target(id) && !movement_locked.contains(&id);
        let mut candidates = vec![];
        for (i, c) in original.iter().enumerate().filter(|(_, c)| {
            movable(c.id)
                && c.kind == Kind::Support
                && !c.closed()
                && c.curves.is_empty()
                && c.points.len() >= 2
        }) {
            let hc = intersections::height(c, layout.as_ref(), legacy);
            for end in [0, c.points.len() - 1] {
                let near = if end == 0 { 1 } else { end - 1 };
                let p = c.points[end];
                let a = c.points[near];
                let d = [p[0] - a[0], p[1] - a[1]];
                let len = d[0].hypot(d[1]);
                if len < 1e-5 {
                    continue;
                }
                for (j, other) in original
                    .iter()
                    .enumerate()
                    .filter(|(j, v)| *j != i && v.kind == Kind::Support)
                {
                    let ho = intersections::height(other, layout.as_ref(), legacy);
                    if hc[1].min(ho[1]) - hc[0].max(ho[0]) < 1e-5 {
                        continue;
                    }
                    let mut path = other.points.clone();
                    if other.closed() {
                        path.push(path[0]);
                    }
                    for (k, e) in path.windows(2).enumerate() {
                        let v = [e[1][0] - e[0][0], e[1][1] - e[0][1]];
                        let det = d[0] * v[1] - d[1] * v[0];
                        if det.abs() < 1e-12 * len * v[0].hypot(v[1]) {
                            continue;
                        }
                        let r = [e[0][0] - p[0], e[0][1] - p[1]];
                        let t = (r[0] * v[1] - r[1] * v[0]) / det;
                        let u = (r[0] * d[1] - r[1] * d[0]) / det;
                        let distance = t * len;
                        if (if trim {
                            distance >= -1e-5 || distance < -h || -distance >= len - 1e-5
                        } else {
                            distance <= 1e-5 || distance > h
                        }) {
                            continue;
                        }
                        let point = [p[0] + t * d[0], p[1] + t * d[1]];
                        let mut partner = None;
                        if !(-1e-9..=1. + 1e-9).contains(&u) {
                            if trim || other.closed() || !other.curves.is_empty() {
                                continue;
                            }
                            let endpoint = if u < 0. && k == 0 {
                                0
                            } else if u > 1. && k + 1 == other.points.len() - 1 {
                                other.points.len() - 1
                            } else {
                                continue;
                            };
                            let q = other.points[endpoint];
                            let gap = (q[0] - point[0]).hypot(q[1] - point[1]);
                            if gap > h {
                                continue;
                            }
                            partner = Some((j, endpoint));
                        }
                        candidates.push((distance.abs(), i, end, point, partner));
                    }
                }
            }
        }
        candidates.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        let mut edits = BTreeMap::new();
        for (_, i, end, p, partner) in candidates {
            if edits.contains_key(&(i, end)) || partner.is_some_and(|v| edits.contains_key(&v)) {
                continue;
            }
            if partner.is_some_and(|(j, _)| !movable(original[j].id)) {
                continue;
            }
            edits.insert((i, end), p);
            if let Some(v) = partner {
                edits.insert(v, p);
            }
        }
        if edits.is_empty() {
            self.status = "Подходящих концов стен в пределах порога не найдено".into();
            return Ok(0);
        }
        let mut next = self.contours.clone();
        let mut changed = std::collections::BTreeSet::new();
        for (&(i, end), &p) in &edits {
            next[i].points[end] = p;
            changed.insert(i);
        }
        for &i in &changed {
            let c = &next[i];
            if c.points.len() == 2 {
                let a = &original[i].points;
                if (c.points[1][0] - c.points[0][0]) * (a[1][0] - a[0][0])
                    + (c.points[1][1] - c.points[0][1]) * (a[1][1] - a[0][1])
                    <= 0.
                {
                    return Err(format!(
                        "Стена {}: подрезка удаляет весь участок; уменьшите порог",
                        c.id
                    ));
                }
            }
            model::validate_candidate(&next, c).map_err(|e| format!("Стена {}: {e}", c.id))?;
        }
        self.history.push(self.contours.clone());
        self.contours = next;
        self.clear_mesh();
        self.spatial.cache_reset();
        self.rebuild_index();
        self.intersections.current = false;
        self.status = format!(
            "{} концов стен: {}. Ctrl+Z — отменить",
            if trim {
                "Подрезано"
            } else {
                "Дотянуто"
            },
            edits.len()
        );
        Ok(edits.len())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires MINI_FEM_INTERSECTION_PROJECT and MINI_FEM_INTERSECTION_REPORT"]
    fn export_numbered_intersection_diagnostics() {
        let mut app = App::default();
        let input = std::env::var_os("MINI_FEM_INTERSECTION_PROJECT").unwrap();
        app.load_project_path(input.into()).unwrap();
        let ctx = egui::Context::default();
        app.start_intersections(&ctx);
        let start = std::time::Instant::now();
        while app.intersections.job.is_some() {
            assert!(start.elapsed() < Duration::from_secs(180));
            app.poll_intersections(&ctx);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.intersections.current, "{}", app.status);
        let rows = app
            .intersection_segments(true)
            .map(|(number, line)| (number, line.ends, &line.owners))
            .collect::<Vec<_>>();
        println!(
            "{} (align_joints={})",
            app.status, app.mesh_options.align_joints
        );
        let path = std::env::var_os("MINI_FEM_INTERSECTION_REPORT").unwrap();
        let file = std::fs::File::create_new(path).unwrap();
        serde_json::to_writer(file, &rows).unwrap();
    }

    #[test]
    fn intersection_preview_keeps_geometric_segments_at_any_mesh_size() {
        let mut app = App::default();
        app.begin(Kind::Slab);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([2400., 1800.], false);
        app.cancel();
        let first = wall(&mut app, &[[0., 900.], [2400., 900.]]);
        let second = wall(&mut app, &[[900., 900.], [900., 1800.]]);
        app.mesh_size = 400.;
        let ctx = egui::Context::default();
        app.start_intersections(&ctx);
        let start = std::time::Instant::now();
        while app.intersections.job.is_some() {
            assert!(start.elapsed() < Duration::from_secs(5));
            app.poll_intersections(&ctx);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(app.intersections.current, "{}", app.status);
        let span_x = |graph: &Graph| {
            let mut spans = graph
                .lines
                .iter()
                .filter(|line| {
                    line.owners.contains(&first)
                        && line.ends.iter().all(|p| p[1] == 900. && p[2] == 0.)
                })
                .map(|line| {
                    let [a, b] = line.ends.map(|p| p[0]);
                    [a.min(b), a.max(b)]
                })
                .collect::<Vec<_>>();
            spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
            spans
        };
        let expected = [[0., 900.], [900., 2400.]];
        assert_eq!(span_x(&app.intersections.graph), expected);
        assert!(app.intersections.graph.lines.iter().any(|line| {
            line.owners.contains(&second) && line.ends.contains(&[900., 900., 0.])
        }));
        for size in [400., 800.] {
            app.mesh_size = size;
            app.poll_intersections(&ctx);
            assert!(app.intersections.current);
            assert_eq!(span_x(&app.intersections.graph), expected);
            let sampled = intersections::build_sampled(
                &app.operation_sources(),
                app.building_layout().as_ref(),
                app.support_height.extent(),
                size,
            )
            .unwrap();
            let spans = span_x(&sampled);
            assert_eq!(spans.len(), if size == 400. { 7 } else { 4 });
            assert_eq!(spans[0][0], 0.);
            assert_eq!(spans.last().unwrap()[1], 2400.);
            assert!(spans.iter().any(|span| span[1] == 900.));
            assert!(spans.iter().all(|span| span[1] - span[0] <= size));
        }
    }

    #[test]
    fn snapping_beam_to_plate_boundary_is_explicit_and_undoable() {
        let mut a = App::default();
        let c = |id, kind, p| {
            serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"points":p,"support_open":kind=="Beam","curves":[]})).unwrap()
        };
        a.contours = vec![
            c(
                1,
                "Slab",
                vec![[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]],
            ),
            c(2, "Beam", vec![[100., -2.], [900., -2.]]),
        ];
        a.rebuild_index();
        a.select_only(Some(2));
        a.intersections.tolerance = 20.;
        let before = a.contours.clone();
        assert_eq!(a.snap_beams_to_slabs().unwrap(), 2);
        assert_eq!(a.contours[1].points, vec![[100., 0.], [900., 0.]]);
        assert_eq!(a.contours[0], before[0]);
        a.undo();
        assert_eq!(a.contours, before);
    }
    fn wall(a: &mut App, p: &[Point]) -> u64 {
        a.begin(Kind::Support);
        for &p in p {
            a.sketch_click(p, false);
        }
        a.finish();
        a.cancel();
        a.contours.last().unwrap().id
    }
    #[test]
    fn extend_repairs_two_gapped_ends_atomically_and_trimming_has_one_undo() {
        let mut a = App::default();
        let x = wall(&mut a, &[[0., 0.], [990., 0.]]);
        let y = wall(&mut a, &[[1000., 10.], [1000., 1000.]]);
        let original = a.contours.clone();
        a.select_only(None);
        a.intersections.tolerance = 20.;
        assert_eq!(a.connect_wall_ends(false).unwrap(), 2);
        assert_eq!(
            a.contours.iter().find(|c| c.id == x).unwrap().points[1],
            [1000., 0.]
        );
        assert_eq!(
            a.contours.iter().find(|c| c.id == y).unwrap().points[0],
            [1000., 0.]
        );
        a.undo();
        assert_eq!(a.contours, original);
        let mut a = App::default();
        let x = wall(&mut a, &[[0., 0.], [1010., 0.]]);
        wall(&mut a, &[[1000., -500.], [1000., 500.]]);
        let original = a.contours.clone();
        a.select_only(None);
        a.intersections.tolerance = 20.;
        assert_eq!(a.connect_wall_ends(true).unwrap(), 1);
        assert_eq!(
            a.contours.iter().find(|c| c.id == x).unwrap().points[1],
            [1000., 0.]
        );
        a.undo();
        assert_eq!(a.contours, original);
    }

    #[test]
    fn wall_extension_can_meet_locked_wall_but_cannot_move_it() {
        for (start, expected) in [(-10., 1), (10., 0)] {
            let mut app = App::default();
            wall(&mut app, &[[0., 0.], [990., 0.]]);
            wall(&mut app, &[[1000., start], [1000., 1000.]]);
            app.contours[1].placement.movement_locked = true;
            app.intersections.tolerance = 20.;
            let before = app.contours.clone();
            assert_eq!(app.connect_wall_ends(false).unwrap(), expected);
            assert_eq!(app.contours[1], before[1]);
            assert_eq!(
                app.contours[0].points[1],
                [990. + 10. * expected as f64, 0.]
            );
        }
    }
    #[test]
    fn intersection_graph_clips_wall_trace_by_its_slabs_hole() {
        let mut a = App::default();
        a.begin(Kind::Slab);
        a.choose_tool(Tool::Rectangle);
        a.sketch_click([0., 0.], false);
        a.sketch_click([1000., 1000.], false);
        a.cancel();
        a.select_only(Some(a.contours[0].id));
        a.begin(Kind::Hole);
        a.choose_tool(Tool::Rectangle);
        a.sketch_click([400., 400.], false);
        a.sketch_click([600., 600.], false);
        a.cancel();
        assert_eq!(
            a.contours.iter().filter(|c| c.kind == Kind::Hole).count(),
            1
        );
        wall(&mut a, &[[500., 0.], [500., 1000.]]);
        let graph = intersections::build(&a.contours, None, [-3000., 0.]).unwrap();
        let length: f64 = graph
            .lines
            .iter()
            .filter(|l| l.ends.iter().all(|p| p[2].abs() < 1e-8))
            .map(|l| (l.ends[1][0] - l.ends[0][0]).hypot(l.ends[1][1] - l.ends[0][1]))
            .sum();
        assert!((length - 800.).abs() < 1e-6, "{length}");
    }
}

#[cfg(test)]
mod plan_cache_regression {
    use super::*;

    #[test]
    fn diagnostic_numbers_follow_segments_even_when_the_blue_line_is_merged() {
        let mut app = App::default();
        app.begin(Kind::Slab);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([1000., 1000.], false);
        app.cancel();
        let owner = app.contours[0].id;
        let segment = |a, b, y| Segment {
            ends: [[a, y, 0.], [b, y, 0.]],
            owners: vec![owner],
        };
        app.intersections.show = true;
        app.intersections.current = true;
        app.intersections.graph.lines = vec![segment(0., 100., 0.), segment(100., 200., 0.)];
        app.intersections.preview_lines = Some(vec![
            (None, segment(0., 100., 0.)),
            (None, segment(100., 200., 0.)),
            (Some(1), segment(0., 100., 50.)),
        ]);
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(600., 400.));
        let paint = |app: &App| {
            let _ = crate::plan_trace::headless::pass(&ctx, egui::RawInput::default(), |ctx| {
                app.paint_intersections(
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    app.camera,
                );
            });
        };
        paint(&app);
        let base_vertices = app.intersections.plan.borrow().mesh.vertices.len();
        assert!(app.intersections.plan.borrow().numbers.is_empty());
        app.intersections.numbers = true;
        paint(&app);
        let plan = app.intersections.plan.borrow();
        assert_eq!(plan.lines.len(), 2);
        assert_eq!(plan.numbers.len(), 3);
        for (i, (&(number, at), midpoint)) in plan
            .numbers
            .iter()
            .zip([[50., 0.], [150., 0.], [50., 50.]])
            .enumerate()
        {
            assert_eq!(number, i + 1);
            assert!(at.distance(app.camera.screen(midpoint, rect)) < 1e-3);
        }
        assert!(plan.mesh.vertices.len() > base_vertices);
        let project = |[x, y, z]: [f64; 3]| (Pos2::new(x as f32 + 50., y as f32 + 50.), z);
        let spatial = app.build_spatial_intersections(rect, &project, &[(Pos2::ZERO, 0.)], vec![]);
        assert_eq!(
            spatial.numbers,
            vec![
                (1, Pos2::new(100., 50.), 0.),
                (2, Pos2::new(200., 50.), 0.),
                (3, Pos2::new(100., 100.), 0.)
            ]
        );
        assert_eq!(spatial.vertices.len(), 3 * 6 + 5 * 2 * 6);
        // At high zoom both ends may be outside even though the segment
        // crosses the whole view. Its midpoint keeps the original number.
        let close = |[x, y, z]: [f64; 3]| {
            (
                Pos2::new((x as f32 - 150.) * 100. + 300., y as f32 * 100. + 200.),
                z,
            )
        };
        let zoomed = app.build_spatial_intersections(rect, &close, &[(Pos2::ZERO, 0.)], vec![]);
        assert_eq!(zoomed.vertices.len(), 6);
        assert_eq!(zoomed.numbers, vec![(2, Pos2::new(300., 200.), 0.)]);
    }

    #[test]
    fn sampled_intersections_are_merged_and_reused_between_frames() {
        let mut app = App::default();
        app.begin(Kind::Slab);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([1000., 1000.], false);
        app.cancel();
        let id = app.contours[0].id;
        app.intersections.show = true;
        app.intersections.current = true;
        app.intersections.graph.lines = (0..10000)
            .map(|i| intersections::Segment {
                ends: [[i as f64, 0., 0.], [(i + 1) as f64, 0., 0.]],
                owners: vec![id],
            })
            .collect();
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(600., 400.));
        for _ in 0..2 {
            let _ = crate::plan_trace::headless::pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ctx| {
                    let painter = ctx.layer_painter(egui::LayerId::background());
                    app.paint_intersections(&painter, rect, app.camera);
                },
            );
        }
        assert_eq!(app.intersections.plan.borrow().lines.len(), 1);
        let mesh = app.intersections.plan.borrow().mesh.clone();
        assert!(!mesh.vertices.is_empty());
        let _ = crate::plan_trace::headless::pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                app.paint_intersections(
                    &ctx.layer_painter(egui::LayerId::background()),
                    rect,
                    app.camera,
                );
            },
        );
        assert!(std::sync::Arc::ptr_eq(
            &mesh,
            &app.intersections.plan.borrow().mesh
        ));
    }
}
