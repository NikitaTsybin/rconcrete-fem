//! Named orthographic working views. Geometry keeps its original normal coordinate.
use super::*;
use std::f64::consts::PI;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Definition {
    pub id: u64,
    pub plane: sections::Plane,
    pub depth_mm: f64,
}
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Data {
    pub items: Vec<Definition>,
}
impl Data {
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = std::collections::BTreeSet::new();
        if self.items.len() > 128 {
            return Err("Слишком много видов (до 128)".into());
        }
        for d in &self.items {
            let p = &d.plane;
            if d.id == 0
                || d.id == u64::MAX
                || !ids.insert(d.id)
                || p.name.trim().is_empty()
                || p.name.chars().count() > 64
                || !d.depth_mm.is_finite()
                || !(0.001..=1e9).contains(&d.depth_mm)
                || !p.offset_mm.is_finite()
                || p.offset_mm.abs() > 1e9
                || !p.alpha_deg.is_finite()
                || p.alpha_deg.abs() > 360.
                || p.base_xy
                    .is_some_and(|p| p.iter().any(|v| !v.is_finite() || v.abs() > 1e9))
            {
                return Err(
                    "Проверьте параметры вида: имя, положение, угол и положительную глубину".into(),
                );
            }
        }
        Ok(())
    }
}
struct Session {
    enabled: bool,
    yaw: f64,
    pitch: f64,
    zoom: f64,
    pan: Vec2,
    selection_all_floors: bool,
}
#[derive(Default)]
pub(super) struct State {
    pub data: Data,
    pub active: Option<u64>,
    session: Option<Session>,
    editor: Option<u64>,
    pub copy_delta: Option<[f64; 3]>,
    pub pick_origin: Option<u64>,
}
impl State {
    pub fn from_data(data: Data) -> Self {
        Self {
            data,
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub u: [f64; 3],
    pub v: [f64; 3],
    pub n: [f64; 3],
    pub origin: [f64; 3],
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
impl Definition {
    pub fn angles(&self) -> (f64, f64) {
        let reverse = if self.plane.positive { 0. } else { PI };
        match self.plane.kind(0) {
            sections::Kind::Xoy => (0., if self.plane.positive { -PI } else { 0. }),
            sections::Kind::Xoz => (reverse, -PI / 2.),
            sections::Kind::Yoz => (PI / 2. + reverse, -PI / 2.),
            sections::Kind::VerticalAngle => {
                (-self.plane.alpha_deg.to_radians() + reverse, -PI / 2.)
            }
        }
    }
    pub fn frame(&self) -> Frame {
        let (yaw, pitch) = self.angles();
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        // Remove trig roundoff on the canonical planes: a locked coordinate is exact.
        let clean = |v: f64| {
            if v.abs() < 1e-14 {
                0.
            } else if (v.abs() - 1.).abs() < 1e-14 {
                v.signum()
            } else {
                v
            }
        };
        let n = self.plane.normal(0);
        Frame {
            u: [cy, -sy, 0.].map(clean),
            v: [cp * sy, cp * cy, -sp].map(clean),
            n: [sp * sy, sp * cy, cp].map(clean),
            origin: n.map(|v| v * self.plane.offset(0)),
        }
    }
    pub fn clips(&self) -> [sections::Plane; 2] {
        let mut near = self.plane.clone();
        near.kind = Some(near.kind(0));
        near.enabled = true;
        let mut far = near.clone();
        far.positive = !near.positive;
        let sign = if near.positive { 1. } else { -1. };
        let normal = near.normal(0);
        let origin = normal.map(|v| v * (near.offset(0) + sign * self.depth_mm));
        far.set_origin(0, origin);
        [near, far]
    }
}
impl Frame {
    pub fn point(self, p: Point) -> [f64; 3] {
        let delta = self.vector(p);
        std::array::from_fn(|i| self.origin[i] + delta[i])
    }
    pub fn coords(self, p: [f64; 3]) -> Point {
        let q = std::array::from_fn(|i| p[i] - self.origin[i]);
        [dot(q, self.u), dot(q, self.v)]
    }
    pub fn vector(self, p: Point) -> [f64; 3] {
        std::array::from_fn(|i| self.u[i] * p[0] + self.v[i] * p[1])
    }
    pub fn constrain(self, anchor: [f64; 3], target: [f64; 3]) -> [f64; 3] {
        let d = std::array::from_fn(|i| target[i] - anchor[i]);
        let delta = self.vector([dot(d, self.u), dot(d, self.v)]);
        std::array::from_fn(|i| anchor[i] + delta[i])
    }
    pub fn camera(self, project: &impl Fn([f64; 3]) -> (Pos2, f64)) -> Option<Camera> {
        self.camera_at(project, self.origin)
    }
    pub fn camera_at(
        self,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        anchor: [f64; 3],
    ) -> Option<Camera> {
        let o = project(anchor).0;
        let axes = [self.u, self.v].map(|axis| {
            (project(std::array::from_fn(|i| anchor[i] + 1000. * axis[i])).0 - o) / 1000.
        });
        let [x, y] = axes;
        let uv = self.coords(anchor);
        if (x.x * y.y - x.y * y.x).abs() < 1e-20 {
            return None;
        }
        Some(Camera {
            center: [0.; 2],
            zoom: f64::from(x.length().min(y.length())),
            angle: 0.,
            plane: Some([
                [
                    o.x as f64 - f64::from(x.x) * uv[0] - f64::from(y.x) * uv[1],
                    o.y as f64 - f64::from(x.y) * uv[0] - f64::from(y.y) * uv[1],
                ],
                [x.x as f64, x.y as f64],
                [y.x as f64, y.y as f64],
            ]),
        })
    }
    pub fn at(
        self,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        anchor: [f64; 3],
        pointer: Pos2,
        rect: Rect,
    ) -> Option<[f64; 3]> {
        let uv = self.camera_at(project, anchor)?.world(pointer, rect);
        let old = self.coords(anchor);
        let delta = self.vector([uv[0] - old[0], uv[1] - old[1]]);
        Some(std::array::from_fn(|i| anchor[i] + delta[i]))
    }
}

impl App {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn smoke_editing_views(&mut self, back: bool, editor: bool) {
        self.editing_views.data.items = (1..=2)
            .map(|id| Definition {
                id,
                plane: sections::Plane {
                    name: if id == 1 {
                        "Фасад · XZ"
                    } else {
                        "Фасад · обратная сторона"
                    }
                    .into(),
                    kind: Some(sections::Kind::Xoz),
                    offset_mm: if id == 1 { -5000. } else { 5000. },
                    positive: id == 1,
                    ..Default::default()
                },
                depth_mm: 10000.,
            })
            .collect();
        self.open_editing_view(if back { 2 } else { 1 });
        if editor {
            self.editing_views.editor = Some(1);
        }
    }
    pub(super) fn editing_view_origin_pick(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
    ) -> bool {
        let Some(id) = self.editing_views.pick_origin else {
            return false;
        };
        let picked = response
            .hover_pos()
            .and_then(|p| self.spatial_vertex_snap(p, project, projected, rect, None))
            .map(|s| s.1);
        if let Some(world) = picked {
            ui.painter()
                .circle_stroke(project(world).0, 6., Stroke::new(2_f32, Color32::YELLOW));
            if response.clicked_by(egui::PointerButton::Primary) {
                if let Some(v) = self
                    .editing_views
                    .data
                    .items
                    .iter_mut()
                    .find(|v| v.id == id)
                {
                    v.plane.set_origin(0, world);
                }
                self.editing_views.pick_origin = None;
                self.update_editing_view();
            }
        }
        self.status = if self.editing_views.pick_origin.is_some() {
            "Укажите видимую вершину для плоскости вида. Esc — отмена"
        } else {
            "Плоскость вида задана"
        }
        .into();
        true
    }
    pub(super) fn move_in_editing_view(
        &self,
        c: &Contour,
        delta: [f64; 3],
        parent_moves: bool,
    ) -> Result<Contour, String> {
        let mut out = c.clone();
        out.translate([delta[0], delta[1]])?;
        self.shift_editing_view_z(&mut out, delta[2], parent_moves)?;
        Ok(out)
    }
    pub(super) fn shift_editing_view_z(
        &self,
        c: &mut Contour,
        dz: f64,
        parent_moves: bool,
    ) -> Result<(), String> {
        if dz.abs() < 1e-9 {
            return Ok(());
        }
        if !dz.is_finite() {
            return Err("Некорректное смещение по высоте".into());
        }
        if !self.building.enabled {
            return Err("Для перемещения по высоте нужен режим здания".into());
        }
        if parent_moves && c.parent.is_some() {
            return Ok(());
        }
        match c.kind {
            Kind::Support | Kind::Column | Kind::RigidLink => {
                c.placement.bottom.offset_mm += dz;
                c.placement.top.offset_mm += dz;
            }
            Kind::WallOpening => c.placement.wall_opening_bottom_mm += dz,
            Kind::Hole | Kind::LoadHole | Kind::MeshRegion | Kind::Punching
                if c.parent.is_some() =>
            {
                return Err("Высота вложенного объекта определяется родителем; выберите родительский элемент".into());
            }
            Kind::Axis => return Err("Высота общих осей определяется текущим этажом".into()),
            _ => {
                if let Some(z) = c.placement.beam_z_mm.as_mut() {
                    for z in z {
                        *z += dz;
                    }
                } else {
                    c.placement.slab.offset_mm += dz;
                    if let Some(top) = &mut c.placement.space_top {
                        top.offset_mm += dz;
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn editing_view_body_anchor(
        &self,
        c: &Contour,
        pointer: Pos2,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
    ) -> Option<[f64; 3]> {
        let heights = self.source_heights(c);
        let low = *heights.first()?;
        let top = *heights.last()?;
        let mut faces = Vec::<[[f64; 3]; 3]>::new();
        if c.kind == Kind::Slab && self.drawing_visibility.fill {
            for poly in model::slab_material(
                c,
                self.contours
                    .iter()
                    .filter(|h| h.active_hole() && h.parent == Some(c.id)),
            )
            .0
            {
                faces.extend(
                    model::polygon_triangles(&poly)
                        .into_iter()
                        .map(|t| t.map(|p| [p[0], p[1], low])),
                );
            }
        }
        let mut quads = Vec::new();
        if c.kind == Kind::Support {
            if let Ok(patches) = crate::plan_trace::wall_openings::patches_from_path(
                c,
                &self.contours,
                [low, top],
                &c.points,
            ) {
                for p in patches {
                    let [a, b] = p.ends;
                    quads.push([
                        [a[0], a[1], p.z[0]],
                        [b[0], b[1], p.z[0]],
                        [b[0], b[1], p.z[1]],
                        [a[0], a[1], p.z[1]],
                    ]);
                }
            }
        }
        if c.kind == Kind::Column && self.drawing_visibility.columns {
            if let Some(s) = self.support_height.columns.get(&c.id) {
                let p = crate::plan_trace::columns::section_corners(c, s);
                for i in 0..4 {
                    let a = p[i];
                    let b = p[(i + 1) % 4];
                    quads.push([
                        [a[0], a[1], low],
                        [b[0], b[1], low],
                        [b[0], b[1], top],
                        [a[0], a[1], top],
                    ]);
                }
                for z in [low, top] {
                    quads.push(p.map(|p| [p[0], p[1], z]));
                }
            }
        }
        for q in quads {
            faces.extend([[q[0], q[1], q[2]], [q[0], q[2], q[3]]]);
        }
        if let Some((_, point)) = faces
            .into_iter()
            .filter_map(|world| {
                let (w, depth) = spatial_results::pick_triangle(pointer, world.map(project))?;
                let point = std::array::from_fn(|a| (0..3).map(|i| w[i] * world[i][a]).sum());
                self.sections.contains(point).then_some((depth, point))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
        {
            return Some(point);
        }
        let mut edges = Vec::new();
        if c.kind == Kind::Column {
            if self.drawing_visibility.columns {
                let p = c.points.first()?;
                edges.push([[p[0], p[1], low], [p[0], p[1], top]]);
            } else {
                for (_, z, outline) in self
                    .column_rigid_outlines()
                    .into_iter()
                    .filter(|(id, _, _)| *id == c.id)
                {
                    for (a, b) in outline
                        .iter()
                        .zip(outline.iter().cycle().skip(1))
                        .take(outline.len())
                    {
                        edges.push([[a[0], a[1], z], [b[0], b[1], z]]);
                    }
                }
            }
        } else if c.is_free_beam() {
            edges.extend(self.source_beam_path(c).windows(2).map(|e| [e[0], e[1]]));
        } else {
            for &z in &heights {
                edges.extend(
                    c.points
                        .windows(2)
                        .map(|e| [[e[0][0], e[0][1], z], [e[1][0], e[1][1], z]]),
                );
                if c.closed() && c.points.len() > 1 {
                    let a = c.points[0];
                    let b = *c.points.last()?;
                    edges.push([[b[0], b[1], z], [a[0], a[1], z]]);
                }
            }
            if heights.len() > 1 {
                for p in &c.points {
                    edges.push([[p[0], p[1], low], [p[0], p[1], top]]);
                }
            }
            if c.points.len() == 1 {
                let p = c.points[0];
                edges.push([[p[0], p[1], low]; 2]);
            }
        }
        edges
            .into_iter()
            .filter_map(|[a, b]| {
                let [lo, hi] = self.sections.segment_interval([a, b]).unwrap_or([0., 1.]);
                let qa = project(a).0;
                let qb = project(b).0;
                let d = qb - qa;
                let t = if d.length_sq() > 1e-12 {
                    f64::from((pointer - qa).dot(d) / d.length_sq()).clamp(lo, hi)
                } else {
                    lo
                };
                let world = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
                let distance = project(world).0.distance(pointer);
                (distance < 9. && self.sections.contains(world)).then_some((distance, world))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, p)| p)
    }
    pub(super) fn active_editing_view(&self) -> Option<&Definition> {
        self.editing_views
            .active
            .and_then(|id| self.editing_views.data.items.iter().find(|v| v.id == id))
    }
    pub(super) fn editing_view_frame(&self) -> Option<Frame> {
        self.active_editing_view().map(Definition::frame)
    }
    pub(super) fn open_editing_view(&mut self, id: u64) {
        let Some(view) = self
            .editing_views
            .data
            .items
            .iter()
            .find(|v| v.id == id)
            .cloned()
        else {
            return;
        };
        self.cancel();
        if self.editing_views.session.is_none() {
            self.editing_views.session = Some(Session {
                enabled: self.spatial.enabled,
                yaw: self.spatial.yaw,
                pitch: self.spatial.pitch,
                zoom: self.spatial.zoom,
                pan: self.spatial.pan,
                selection_all_floors: self.selection_all_floors,
            });
        }
        self.editing_views.active = Some(id);
        self.selection_all_floors = true;
        self.editing_views.copy_delta = None;
        self.spatial.enabled = true;
        self.soil_view.open = false;
        self.update_editing_view();
        self.spatial.fit_view();
        self.status = format!(
            "Вид «{}»: перемещение в плоскости вида, глубина {} мм",
            view.plane.name, view.depth_mm
        );
    }
    pub(super) fn close_editing_view(&mut self) {
        if self.editing_views.active.is_none() {
            return;
        }
        self.cancel();
        self.editing_views.active = None;
        self.sections.view = None;
        self.editing_views.copy_delta = None;
        if let Some(s) = self.editing_views.session.take() {
            self.spatial.enabled = s.enabled;
            self.spatial.yaw = s.yaw;
            self.spatial.pitch = s.pitch;
            self.spatial.zoom = s.zoom;
            self.spatial.pan = s.pan;
            self.selection_all_floors = s.selection_all_floors;
        }
        self.section_view_changed();
        self.prune_selection();
    }
    fn update_editing_view(&mut self) {
        if let Some(v) = self.active_editing_view().cloned() {
            let (yaw, pitch) = v.angles();
            self.spatial.yaw = yaw;
            self.spatial.pitch = pitch;
            self.sections.view = Some(v.clips());
            self.section_view_changed();
            self.prune_selection();
        }
    }
    pub(super) fn persistent_selection_all_floors(&self) -> bool {
        self.editing_views
            .session
            .as_ref()
            .map_or(self.selection_all_floors, |s| s.selection_all_floors)
    }
    pub(super) fn editing_views_tree(&mut self, ui: &mut egui::Ui) {
        let mut open = None;
        let mut edit = None;
        let mut remove = None;
        egui::CollapsingHeader::new("Виды")
            .id_salt("editing_views_tree")
            .show(ui, |ui| {
                if ui.button("+ Добавить вид").clicked()
                    && self.editing_views.data.items.len() < 128
                {
                    let id = self
                        .editing_views
                        .data
                        .items
                        .iter()
                        .map(|v| v.id)
                        .max()
                        .unwrap_or(0)
                        + 1;
                    self.editing_views.data.items.push(Definition {
                        id,
                        plane: sections::Plane {
                            name: format!("Вид {id}"),
                            kind: Some(sections::Kind::Xoz),
                            positive: true,
                            ..Default::default()
                        },
                        depth_mm: 2000.,
                    });
                    edit = Some(id);
                }
                if self.editing_views.active.is_some() && ui.button("Закрыть вид").clicked()
                {
                    self.close_editing_view();
                }
                for v in &self.editing_views.data.items {
                    let r =
                        ui.selectable_label(self.editing_views.active == Some(v.id), &v.plane.name);
                    if r.double_clicked() {
                        open = Some(v.id);
                    }
                    r.context_menu(|ui| {
                        if ui.button("Открыть вид").clicked() {
                            open = Some(v.id);
                            ui.close();
                        }
                        if ui.button("Свойства").clicked() {
                            edit = Some(v.id);
                            ui.close();
                        }
                        if ui.button("Удалить вид").clicked() {
                            remove = Some(v.id);
                            ui.close();
                        }
                    });
                }
            });
        if let Some(id) = remove {
            if self.editing_views.active == Some(id) {
                self.close_editing_view();
            }
            self.editing_views.data.items.retain(|v| v.id != id);
            let attached = self
                .building
                .underlay_views
                .iter()
                .filter_map(|(&u, &v)| (v == id).then_some(u))
                .collect::<Vec<_>>();
            for u in attached {
                self.building.underlay_views.remove(&u);
                self.building.underlay_offsets.insert(u, 0.);
            }
            self.invalidate_scene_buffers();
        }
        if let Some(id) = edit {
            self.editing_views.editor = Some(id);
        }
        if let Some(id) = open {
            self.open_editing_view(id);
        }
    }
    pub(super) fn editing_view_properties(&mut self, ctx: &egui::Context) {
        let Some(id) = self.editing_views.editor else {
            return;
        };
        let Some(index) = self
            .editing_views
            .data
            .items
            .iter()
            .position(|v| v.id == id)
        else {
            self.editing_views.editor = None;
            return;
        };
        let before = self.editing_views.data.items[index].clone();
        let mut opened = true;
        let mut activate = false;
        let mut underlay_changes = vec![];
        egui::Window::new("Свойства вида")
            .id(egui::Id::unique("editing_view_properties"))
            .open(&mut opened)
            .resizable(false)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let v = &mut self.editing_views.data.items[index];
                let p = &mut v.plane;
                egui::Grid::new("editing_view_fields")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("Имя");
                        ui.add(
                            egui::TextEdit::singleline(&mut p.name)
                                .char_limit(64)
                                .desired_width(200.),
                        );
                        ui.end_row();
                        ui.label("Ориентация");
                        let mut k = p.kind(0);
                        egui::ComboBox::from_id_salt("view_orientation")
                            .selected_text(k.label())
                            .show_ui(ui, |ui| {
                                for item in sections::Kind::ALL {
                                    ui.selectable_value(&mut k, item, item.label());
                                }
                            });
                        p.kind = Some(k);
                        ui.end_row();
                        if k == sections::Kind::VerticalAngle {
                            ui.label("Угол, °");
                            ui.add(
                                mini_fem::numeric::drag(&mut p.alpha_deg)
                                    .range(-360. ..=360.)
                                    .update_while_editing(false),
                            );
                            ui.end_row();
                            let xy = p.base_xy.get_or_insert([0.; 2]);
                            for (i, label) in ["База X, мм", "База Y, мм"].iter().enumerate()
                            {
                                ui.label(*label);
                                ui.add(
                                    mini_fem::numeric::drag(&mut xy[i])
                                        .range(-1e9..=1e9)
                                        .update_while_editing(false),
                                );
                                ui.end_row();
                            }
                        } else {
                            ui.label(match k {
                                sections::Kind::Xoy => "Z, мм",
                                sections::Kind::Xoz => "Y, мм",
                                _ => "X, мм",
                            });
                            ui.add(
                                mini_fem::numeric::drag(&mut p.offset_mm)
                                    .range(-1e9..=1e9)
                                    .speed(100.)
                                    .update_while_editing(false),
                            );
                            ui.end_row();
                        }
                        ui.label("Сторона взгляда");
                        egui::ComboBox::from_id_salt("view_side")
                            .selected_text(if p.positive { "+" } else { "−" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut p.positive, true, "+");
                                ui.selectable_value(&mut p.positive, false, "−");
                            });
                        ui.end_row();
                        ui.label("Глубина, мм");
                        ui.add(
                            mini_fem::numeric::drag(&mut v.depth_mm)
                                .range(0.001..=1e9)
                                .speed(100.)
                                .update_while_editing(false),
                        );
                        ui.end_row();
                    });
                ui.small("Смотрим от плоскости в выбранную сторону на заданную глубину.");
                activate = ui.button("Открыть вид").clicked();
                if ui
                    .add_enabled(
                        self.spatial.enabled,
                        egui::Button::new("Указать точку плоскости"),
                    )
                    .on_disabled_hover_text("Перейдите в 3D для выбора вершины")
                    .clicked()
                {
                    self.editing_views.pick_origin = Some(id);
                }
                if !self.underlays.is_empty() {
                    ui.collapsing("Подложки вида", |ui| {
                        ui.small("Выберите импортированные DXF, DWG, PDF или изображения");
                        ui.add_enabled_ui(!self.input_locked && !self.underlays_locked, |ui| {
                            for u in &self.underlays {
                                let mut attached =
                                    self.building.underlay_views.get(&u.id) == Some(&id);
                                let response = ui
                                    .push_id(u.id, |ui| ui.checkbox(&mut attached, &u.name))
                                    .inner;
                                if response.changed() {
                                    underlay_changes.push((u.id, attached, response.id));
                                }
                            }
                        });
                    });
                }
            });
        for (underlay, attached, widget) in underlay_changes {
            self.property_apply(
                &[object_properties::Item::Underlay(underlay)],
                object_properties::Change::UnderlayView(attached.then_some(id)),
                widget,
            );
        }
        if !opened {
            self.editing_views.editor = None;
        }
        // Permit a temporarily empty name while typing, but never persist it.
        if self.editing_views.data.items[index]
            .plane
            .name
            .trim()
            .is_empty()
        {
            self.editing_views.data.items[index].plane.name = before.plane.name.clone();
        }
        if self.editing_views.data.items[index] != before && self.editing_views.active == Some(id) {
            if self.drag.is_some()
                || self.scaling_op.is_some()
                || self.clipboard_op.is_some()
                || self.arc_placement.is_some()
            {
                self.cancel();
            }
            self.update_editing_view();
        }
        if activate {
            self.open_editing_view(id);
        }
    }
}

#[cfg(test)]
#[path = "editing_views_tests.rs"]
mod tests;
