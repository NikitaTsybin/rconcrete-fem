//! View-only source diagnostics, available before the structural solve.
use super::*;
use crate::plan_trace::wall_openings::Patch;
use std::collections::HashSet;

#[path = "schema_elements.rs"]
mod elements;
#[path = "schema_analysis_icons.rs"]
mod icons;

type SchemaCenters = BTreeMap<u64, Vec<[f64; 3]>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Thickness,
    Modulus,
    Materials,
    Stiffness,
    Lengths,
    MovementLocks,
    MeshSize,
    Floors,
    ElementArea,
    BarLength,
    MinEdge,
}
impl Mode {
    const ALL: [Self; 8] = [
        Self::Thickness,
        Self::Modulus,
        Self::Materials,
        Self::Stiffness,
        Self::Lengths,
        Self::MovementLocks,
        Self::MeshSize,
        Self::Floors,
    ];

    fn ribbon_label(self) -> &'static str {
        match self {
            Self::Thickness => "Толщина",
            Self::Modulus => "Модуль E",
            Self::Materials => "Материалы",
            Self::Stiffness => "Сечения",
            Self::Lengths => "Расчёт длин",
            Self::MovementLocks => "Блокировки",
            Self::MeshSize => "Шаг сетки",
            Self::Floors => "Этажи",
            Self::ElementArea => "Площадь КЭ",
            Self::BarLength | Self::MinEdge => "Длина КЭ",
        }
    }

    pub(super) fn element_metric(self) -> bool {
        matches!(self, Self::ElementArea | Self::BarLength | Self::MinEdge)
    }
    fn scale_index(self) -> Option<usize> {
        match self {
            Self::Thickness => Some(0),
            Self::Modulus => Some(1),
            Self::Floors => Some(2),
            Self::MeshSize => Some(3),
            Self::ElementArea => Some(4),
            Self::BarLength => Some(5),
            Self::MinEdge => Some(6),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Thickness => "Мозаика толщин, мм",
            Self::Modulus => "Мозаика модулей упругости, МПа",
            Self::Materials => "Мозаика материалов",
            Self::Stiffness => "Мозаика сечений стержней",
            Self::Lengths => "Вычисление расчётных длин",
            Self::MovementLocks => "Блокировка перемещения",
            Self::MeshSize => "Шаг триангуляции, мм",
            Self::Floors => "Мозаика этажей",
            Self::ElementArea => "Площадь КЭ плит и стен, м²",
            Self::BarLength => "Длина стержневых КЭ, мм",
            Self::MinEdge => "Минимальная длина ребра КЭ плит и стен, мм",
        }
    }
}
#[derive(Default)]
pub(super) struct State {
    pub mode: Option<Mode>,
    values: BTreeMap<u64, f64>,
    range: [f64; 2],
    scales: [crate::plan_trace::result_scale::Scale; 8],
    elements: elements::Metrics,
    min_edge: bool,
    inks: BTreeMap<u64, Color32>,
    legend: Vec<(String, Color32)>,
    schema_centers: std::cell::RefCell<Option<(usize, SchemaCenters)>>,
    revision: u64,
    mesh: std::cell::RefCell<Option<(Vec<u64>, std::sync::Arc<egui::Mesh>)>>,
}
impl State {
    // Keep the interval settings intact when filtering down to a single value.
    fn active_scale(&self) -> Option<usize> {
        let mode = self.mode?;
        if mode.element_metric() && self.range[0] == self.range[1] {
            Some(7)
        } else {
            mode.scale_index()
        }
    }
}
impl App {
    pub(super) fn schema_ink(&self, id: u64) -> Option<Color32> {
        let mode = self.schema_analysis.mode?;
        if mode.element_metric() {
            return None;
        }
        if let Some(i) = mode.scale_index() {
            return self
                .schema_analysis
                .values
                .get(&id)
                .and_then(|v| self.schema_analysis.scales[i].color(*v, self.schema_range()));
        }
        self.schema_analysis.inks.get(&id).copied()
    }
    fn schema_range(&self) -> [f64; 2] {
        self.schema_analysis.range
    }
    pub(super) fn schema_hover(&self, id: u64) -> Option<String> {
        let mode = self.schema_analysis.mode?;
        if mode == Mode::Materials {
            let material = self.stiffnesses.material_id(id)?;
            return Some(format!(
                "Материал: {}",
                self.stiffnesses.elastic[&material].name
            ));
        }
        let &value = self.schema_analysis.values.get(&id)?;
        if mode == Mode::MovementLocks {
            return Some(format!("Перемещение: {}", movement_status(value != 0.)));
        }
        Some(format!(
            "{}: {}",
            mode.label(),
            self.display_text.number(value)
        ))
    }
    pub(super) fn schema_legend(&self, p: &egui::Painter, r: Rect) {
        if let Some(mode) = self.schema_analysis.mode {
            if mode.element_metric() && self.schema_analysis.elements.empty {
                return;
            }
            if let Some(i) = self.schema_analysis.active_scale() {
                self.schema_analysis.scales[i].legend_with_category_labels(
                    p,
                    r,
                    self.schema_range(),
                    self.display_text,
                    mode == Mode::Thickness || mode.element_metric(),
                );
            }
        }
    }
    pub(super) fn schema_values_visible(&self) -> bool {
        self.show_result_values && self.schema_analysis.mode.is_some()
    }
    fn schema_centers(&self) -> SchemaCenters {
        use mini_fem::geo::Centroid;
        let mut holes = BTreeMap::<u64, Vec<&Contour>>::new();
        for hole in self.contours.iter().filter(|c| c.active_hole()) {
            if let Some(slab) = hole.parent {
                holes.entry(slab).or_default().push(hole);
            }
        }
        self.contours
            .iter()
            .filter_map(|c| {
                let points = match c.kind {
                    Kind::Slab => {
                        let material = model::slab_material(
                            c,
                            holes.get(&c.id).into_iter().flatten().copied(),
                        );
                        let center = material.centroid()?;
                        vec![[center.x(), center.y(), self.source_heights(c)[0]]]
                    }
                    Kind::Support => {
                        let z = self.source_heights(c);
                        let bottom = z[0];
                        let top = *z.last()?;
                        let z = (bottom + top) * 0.5;
                        let geometry = self.wall_geometry(c).ok();
                        let mut centers = c
                            .straight_edges()
                            .into_iter()
                            .filter_map(|(_, a, b)| {
                                if let Some(geometry) = &geometry {
                                    wall_segment_centroid(a, b, &geometry.patches)
                                } else {
                                    Some([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5, z])
                                }
                            })
                            .collect::<Vec<_>>();
                        for curve in c
                            .curves
                            .iter()
                            .filter(|c| !matches!(c, model::Curve::Line(_, _)))
                        {
                            if let Ok(points) = curve.sample() {
                                let mut total = 0.;
                                let mut first_moment = [0.; 2];
                                for edge in points.windows(2) {
                                    let [a, b] = [edge[0], edge[1]];
                                    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
                                    total += length;
                                    for i in 0..2 {
                                        first_moment[i] += (a[i] + b[i]) * 0.5 * length;
                                    }
                                }
                                if total > 0. {
                                    centers.push([
                                        first_moment[0] / total,
                                        first_moment[1] / total,
                                        z,
                                    ]);
                                }
                            }
                        }
                        centers
                    }
                    Kind::Column => {
                        let &[x, y] = c.points.first()?;
                        let z = self.source_heights(c);
                        vec![[x, y, (z.first()? + z.last()?) * 0.5]]
                    }
                    Kind::Beam => self
                        .source_beam_path(c)
                        .windows(2)
                        .map(|pair| std::array::from_fn(|i| (pair[0][i] + pair[1][i]) * 0.5))
                        .collect(),
                    _ => return None,
                };
                Some((c.id, points))
            })
            .collect()
    }
    fn schema_value_text(&self, mode: Mode, v: f64) -> String {
        match mode {
            Mode::Stiffness => self
                .stiffnesses
                .entries
                .get(&(v as u64))
                .map(|e| e.name.clone())
                .unwrap_or_else(|| format!("Жёсткость {v}")),
            Mode::Lengths => {
                if v == 0. {
                    "Выключено".into()
                } else {
                    "Включено".into()
                }
            }
            Mode::MovementLocks => movement_status(v != 0.).into(),
            Mode::Floors => format!("{v:.0}"),
            Mode::MeshSize if v == 0. => self.display_text.number(self.mesh_size),
            _ => self.display_text.number(v),
        }
    }

    fn schema_caption(&self, id: u64) -> Option<String> {
        let mode = self.schema_analysis.mode?;
        if mode == Mode::Materials {
            let material = self.stiffnesses.material_id(id)?;
            return Some(self.stiffnesses.elastic.get(&material)?.name.clone());
        }
        Some(self.schema_value_text(mode, *self.schema_analysis.values.get(&id)?))
    }

    pub(super) fn paint_schema_values(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        to_screen: impl Fn([f64; 3]) -> Option<(Pos2, f64)>,
    ) {
        if !self.schema_values_visible() || self.element_mosaic() {
            return;
        }
        let revision = self.spatial.source_revision;
        let mut centers = self.schema_analysis.schema_centers.borrow_mut();
        if centers.as_ref().is_none_or(|(rev, _)| *rev != revision) {
            *centers = Some((revision, self.schema_centers()));
        }
        let centers = &centers.as_ref().unwrap().1;
        let mut labels = Vec::new();
        for c in self
            .contours
            .iter()
            .filter(|c| self.contour_visible(c) && self.schema_ink(c.id).is_some())
        {
            let Some(points) = centers.get(&c.id) else {
                continue;
            };
            for &point in points {
                if let Some((at, depth)) = to_screen(point).filter(|(at, _)| rect.contains(*at)) {
                    labels.push((at, depth, c.id));
                }
            }
        }
        labels.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut occupied = HashSet::new();
        for (at, _, id) in labels {
            if let Some(text) = self.schema_caption(id) {
                self.draw_caption_if(painter, at, text, |area| {
                    rect.contains_rect(area) && mesh_numbers::reserve_label(&mut occupied, area)
                });
            }
        }
    }
    pub(super) fn schema_legend_selection(&self, rect: Rect, pointer: Pos2) -> Option<Vec<u64>> {
        if self.element_mosaic() {
            return None;
        }
        let scale = &self.schema_analysis.scales[self.schema_analysis.mode?.scale_index()?];
        let range = self.schema_range();
        let band = scale.legend_band_at(rect, pointer, range, self.display_text.size)?;
        Some(if scale.band_enabled(band) {
            self.contours
                .iter()
                .filter(|c| self.selectable(c))
                .filter(|c| {
                    self.schema_analysis
                        .values
                        .get(&c.id)
                        .and_then(|&v| scale.value_band(v, range))
                        == Some(band)
                })
                .map(|c| c.id)
                .collect()
        } else {
            vec![]
        })
    }
    pub(super) fn schema_scale_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(mode) = self.schema_analysis.mode else {
            return false;
        };
        if mode.element_metric() && self.schema_analysis.elements.empty {
            ui.label(if self.bar_mosaic() {
                "Нет видимых стержневых КЭ"
            } else {
                "Нет видимых пластинчатых КЭ"
            });
            return true;
        }
        let Some(i) = self.schema_analysis.active_scale() else {
            egui::CollapsingHeader::new("Условные обозначения")
                .id_salt("schema_legend")
                .default_open(true)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(180.)
                        .show(ui, |ui| {
                            for (label, ink) in &self.schema_analysis.legend {
                                ui.horizontal(|ui| {
                                    let (rect, _) = ui.allocate_exact_size(
                                        egui::vec2(15., 12.),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(rect, 1., *ink);
                                    ui.label(label);
                                });
                            }
                        });
                });
            return true;
        };
        let before = self.schema_analysis.scales[i].signature();
        let range = self.schema_range();
        let text_style = self.display_text;
        egui::CollapsingHeader::new("Шкала")
            .default_open(mode == Mode::Thickness)
            .show(ui, |ui| {
                if self.schema_analysis.mode == Some(Mode::MeshSize) && range[0] == 0. {
                    ui.label(format!("0 — проектный размер ({:.0} мм)", self.mesh_size));
                }
                self.schema_analysis.scales[i].ui(ui, range, text_style);
            });
        if before != self.schema_analysis.scales[i].signature() {
            if mode.element_metric() {
                self.refresh_metric_colors();
            }
            self.invalidate_schema_colors();
        }
        true
    }

    pub(super) fn schema_refresh(&mut self) {
        let Some(mode) = self.schema_analysis.mode else {
            return;
        };
        if mode.element_metric() {
            self.refresh_element_mosaic(mode);
            return;
        }
        if mode == Mode::Materials {
            self.schema_refresh_materials();
            return;
        }
        let mut values = BTreeMap::new();
        let mut range = [f64::INFINITY, f64::NEG_INFINITY];
        let scale_index = mode.scale_index();
        let mut visible_values = Vec::new();
        let active = self.stiffnesses.for_variant(self.stiffness_variant);
        for c in &self.contours {
            if !matches!(mode, Mode::Floors | Mode::MovementLocks)
                && !matches!(
                    c.kind,
                    Kind::Slab | Kind::Support | Kind::Column | Kind::Beam
                )
            {
                continue;
            }
            let material = || active.resolved_entry(c.id).map(|e| e.material);
            let value = match mode {
                Mode::Floors => self
                    .building
                    .floors
                    .iter()
                    .position(|f| f.id == self.building.owner(c.id))
                    .map(|i| (i + 1) as f64),
                Mode::Thickness if matches!(c.kind, Kind::Slab | Kind::Support) => {
                    material().map(|m| m.thickness_mm)
                }
                Mode::Modulus => material().map(|m| m.e_mpa),
                Mode::Stiffness => self.stiffnesses.assignments.get(&c.id).map(|id| *id as f64),
                Mode::Lengths if c.kind == Kind::Support => {
                    Some(c.calculate_effective_length as u8 as f64)
                }
                Mode::Lengths if c.kind == Kind::Column => {
                    Some(c.calculate_effective_length as u8 as f64)
                }
                Mode::MovementLocks => Some(u8::from(c.placement.movement_locked) as f64),
                Mode::MeshSize if matches!(c.kind, Kind::Slab | Kind::Support) => {
                    Some(c.mesh_size_mm)
                }
                _ => None,
            };
            if let Some(v) = value.filter(|v| v.is_finite()) {
                values.insert(c.id, v);
                if self.contour_visible(c) {
                    range[0] = range[0].min(v);
                    range[1] = range[1].max(v);
                    if scale_index.is_some() {
                        visible_values.push(v);
                    }
                }
            }
        }
        self.schema_analysis.range = if range[0].is_finite() {
            range
        } else {
            [0., 1.]
        };
        let scale_changed = scale_index
            .is_some_and(|i| self.schema_analysis.scales[i].sync_discrete_values(visible_values));
        let mut unique = if scale_index.is_none() {
            values.values().copied().collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        unique.sort_by(f64::total_cmp);
        unique.dedup();
        let palette = [
            [80, 160, 245],
            [245, 185, 50],
            [95, 200, 125],
            [195, 110, 230],
            [245, 100, 90],
            [65, 210, 215],
            [170, 180, 75],
            [215, 135, 185],
            [130, 150, 225],
            [230, 160, 95],
            [90, 185, 170],
            [180, 170, 145],
        ];
        let mut legend = vec![];
        let colors = unique
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let rgb = if matches!(mode, Mode::Lengths | Mode::MovementLocks) {
                    if v == 0. {
                        [110, 115, 125]
                    } else {
                        [255, 160, 35]
                    }
                } else {
                    palette[i % palette.len()]
                };
                let ink = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                let label = self.schema_value_text(mode, v);
                legend.push((label, ink));
                (v.to_bits(), ink)
            })
            .collect::<BTreeMap<_, _>>();
        let inks = values
            .iter()
            .filter_map(|(&id, v)| colors.get(&v.to_bits()).map(|&ink| (id, ink)))
            .collect::<BTreeMap<_, _>>();
        self.update_schema_colors(values, inks, legend, scale_changed);
    }

    fn schema_refresh_materials(&mut self) {
        let library = &self.stiffnesses;
        let mut legend = BTreeMap::new();
        let inks = self
            .contours
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    Kind::Slab | Kind::Support | Kind::Column | Kind::Beam
                )
            })
            .filter_map(|c| {
                let material = library.material_id(c.id)?;
                let ink = drawing_flags::material_ink(library, material);
                if self.contour_visible(c) {
                    legend
                        .entry(material)
                        .or_insert_with(|| (library.elastic[&material].name.clone(), ink));
                }
                Some((c.id, ink))
            })
            .collect();
        self.update_schema_colors(BTreeMap::new(), inks, legend.into_values().collect(), false);
    }

    fn update_schema_colors(
        &mut self,
        values: BTreeMap<u64, f64>,
        inks: BTreeMap<u64, Color32>,
        legend: Vec<(String, Color32)>,
        scale_changed: bool,
    ) {
        if scale_changed
            || self.schema_analysis.values != values
            || self.schema_analysis.inks != inks
            || self.schema_analysis.legend != legend
        {
            self.schema_analysis.inks = inks;
            self.schema_analysis.legend = legend;
            self.schema_analysis.values = values;
            self.invalidate_schema_colors();
        }
    }
    pub(super) fn schema_analysis_ribbon(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if icons::button(ui, None, self.diagnostics.is_open()) {
                self.open_diagnostics(ui.ctx());
            }
            ui.separator();
            for mode in Mode::ALL {
                let selected = self.schema_analysis.mode == Some(mode);
                if icons::button(ui, Some(mode), selected) {
                    self.set_schema_analysis_mode((!selected).then_some(mode));
                }
            }
            ui.separator();
            let ready = self.fe_mesh.is_some();
            let length = if self.schema_analysis.min_edge {
                Mode::MinEdge
            } else {
                Mode::BarLength
            };
            for mode in [Mode::ElementArea, length] {
                let selected = self.schema_analysis.mode == Some(mode);
                let button = ui.add_enabled_ui(ready, |ui| icons::button(ui, Some(mode), selected));
                if button.inner {
                    self.set_schema_analysis_mode((!selected).then_some(mode));
                }
                if !ready {
                    button
                        .response
                        .on_disabled_hover_text("Сначала выполните триангуляцию");
                }
            }
            if self.schema_analysis.mode == Some(length) {
                ui.vertical(|ui| {
                    for (edge, label) in [(false, "Стержни"), (true, "Мин. ребро пластин")]
                    {
                        if ui
                            .selectable_label(self.schema_analysis.min_edge == edge, label)
                            .clicked()
                        {
                            self.set_schema_analysis_mode(Some(if edge {
                                Mode::MinEdge
                            } else {
                                Mode::BarLength
                            }));
                        }
                    }
                });
            }
        });
    }

    pub(super) fn set_schema_analysis_mode(&mut self, mode: Option<Mode>) {
        if self.schema_analysis.mode == mode {
            return;
        }
        if mode.is_some_and(Mode::element_metric) && self.fe_mesh.is_none() {
            return;
        }
        if matches!(mode, Some(Mode::BarLength | Mode::MinEdge)) {
            self.schema_analysis.min_edge = mode == Some(Mode::MinEdge);
        }
        self.schema_analysis.elements = Default::default();
        self.schema_analysis.mode = mode;
        if mode.is_some() {
            self.show_results = false;
            self.punching_view = None;
            self.length_view = 0;
        }
        self.invalidate_schema_colors();
    }

    fn invalidate_schema_colors(&mut self) {
        self.schema_analysis.revision = self.schema_analysis.revision.wrapping_add(1);
        self.schema_analysis.mesh.borrow_mut().take();
        self.slab_cache = None;
        self.invalidate_scene_buffers();
        // A mosaic changes the render buffers, not the physical FE topology.
        if self.fe_mesh.is_some() {
            self.spatial.visibility_reset();
        } else {
            self.spatial.cache_reset();
        }
    }
    pub(super) fn schema_surface_ink(
        &self,
        scene: &crate::plan_trace::fem::shell::Scene,
        index: usize,
        s: &crate::plan_trace::fem::shell::Surface,
    ) -> Option<Color32> {
        if self.schema_analysis.mode?.element_metric() {
            return self.element_ink(false, index);
        }
        let owner = s.support.or_else(|| {
            s.display.first().and_then(|i| {
                self.fe_mesh
                    .as_ref()?
                    .building
                    .as_ref()?
                    .element_slabs
                    .get(*i)
                    .copied()
            })
        });
        if let Some(id) = owner {
            return Some(self.schema_ink(id).unwrap_or(Color32::GRAY));
        }
        let p: [f64; 3] = std::array::from_fn(|a| {
            s.nodes.iter().map(|n| scene.xyz[*n][a]).sum::<f64>() / s.nodes.len().max(1) as f64
        });
        self.contours
            .iter()
            .filter(|c| {
                c.kind == Kind::Slab
                    && (self.source_heights(c)[0] - p[2]).abs() < 0.05
                    && geometry::inside([p[0], p[1]], &c.points)
            })
            .min_by(|a, b| {
                polygon_area(&a.points)
                    .abs()
                    .total_cmp(&polygon_area(&b.points).abs())
            })
            .and_then(|c| self.schema_ink(c.id))
            .or(Some(Color32::GRAY))
    }
    pub(super) fn paint_schema_mesh(&self, painter: &egui::Painter, rect: Rect) {
        if self.element_mosaic() {
            if !self.bar_mosaic() {
                self.paint_element_plan(painter, rect);
            }
            return;
        }
        if self
            .schema_analysis
            .mode
            .is_some_and(|m| m.scale_index().is_some())
        {
            return;
        }
        let Some(mesh) = self.fe_mesh.as_ref() else {
            return;
        };
        let key = vec![
            self.schema_analysis.revision,
            self.mesh_generation,
            self.building.active,
            self.camera.center[0].to_bits(),
            self.camera.center[1].to_bits(),
            self.camera.zoom.to_bits(),
            self.camera.angle.to_bits(),
            rect.left().to_bits() as u64,
            rect.top().to_bits() as u64,
            rect.width().to_bits() as u64,
            rect.height().to_bits() as u64,
            self.spatial.source_revision as u64,
        ];
        let rebuild = self
            .schema_analysis
            .mesh
            .borrow()
            .as_ref()
            .is_none_or(|(old, _)| old != &key);
        if rebuild {
            let mut output = egui::Mesh::default();
            for (i, e) in mesh.elements.iter().enumerate() {
                if !self.mesh_element_on_floor(i) || self.mesh_element_hidden(i) {
                    continue;
                }
                let points = e.nodes.map(|n| mesh.nodes[n].xy);
                let owner = mesh
                    .building
                    .as_ref()
                    .and_then(|b| b.element_slabs.get(i).copied())
                    .or_else(|| {
                        let center = [
                            points.iter().map(|p| p[0]).sum::<f64>() / 3.,
                            points.iter().map(|p| p[1]).sum::<f64>() / 3.,
                        ];
                        self.contours
                            .iter()
                            .filter(|c| c.kind == Kind::Slab && geometry::inside(center, &c.points))
                            .min_by(|a, b| {
                                polygon_area(&a.points)
                                    .abs()
                                    .total_cmp(&polygon_area(&b.points).abs())
                            })
                            .map(|c| c.id)
                    });
                let ink = owner
                    .and_then(|id| self.schema_ink(id))
                    .unwrap_or(Color32::GRAY);
                append_triangle(&mut output, points, self.camera, rect, ink);
            }
            *self.schema_analysis.mesh.borrow_mut() = Some((key, std::sync::Arc::new(output)));
        }
        if let Some((_, mesh)) = &*self.schema_analysis.mesh.borrow() {
            painter.add(egui::Shape::Mesh(mesh.clone()));
        }
    }
}

fn wall_segment_centroid(a: Point, b: Point, patches: &[Patch]) -> Option<[f64; 3]> {
    let tangent = [b[0] - a[0], b[1] - a[1]];
    let length = tangent[0].hypot(tangent[1]);
    if length <= 1e-6 {
        return None;
    }
    let [tx, ty] = tangent.map(|v| v / length);
    let on_segment = |p: Point| {
        let [x, y] = [p[0] - a[0], p[1] - a[1]];
        (x * ty - y * tx).abs() <= 1e-5 && (-1e-5..=length + 1e-5).contains(&(x * tx + y * ty))
    };
    let mut area = 0.;
    let mut first_moment = [0.; 3];
    for patch in patches
        .iter()
        .filter(|p| p.ends.into_iter().all(on_segment))
    {
        let [a, b] = patch.ends;
        let [lo, hi] = patch.z;
        let weight = (b[0] - a[0]).hypot(b[1] - a[1]) * (hi - lo);
        let center = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5, (lo + hi) * 0.5];
        area += weight;
        for i in 0..3 {
            first_moment[i] += center[i] * weight;
        }
    }
    (area > 0.).then(|| first_moment.map(|v| v / area))
}

fn movement_status(locked: bool) -> &'static str {
    if locked {
        "Заблокировано"
    } else {
        "Разрешено"
    }
}

fn polygon_area(p: &[Point]) -> f64 {
    p.iter()
        .zip(p.iter().cycle().skip(1))
        .take(p.len())
        .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
        .sum::<f64>()
        * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_analysis_colors_explicit_locks_including_openings() {
        let mut app = App::default();
        app.begin(Kind::Slab);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([2000., 2000.], false);
        app.cancel();
        let slab = app.contours[0].id;
        let hole = app.next_id;
        app.contours.push(Contour {
            id: hole,
            parent: Some(slab),
            kind: Kind::Hole,
            points: vec![[500., 500.], [1500., 500.], [1500., 1500.], [500., 1500.]],
            ..app.contours[0].clone()
        });
        app.contours[0].placement.movement_locked = true;
        app.schema_analysis.mode = Some(Mode::MovementLocks);
        app.schema_refresh();

        let blocked = Color32::from_rgb(255, 160, 35);
        let allowed = Color32::from_rgb(110, 115, 125);
        assert_eq!(app.object_ink(slab, Kind::Slab), blocked);
        assert_eq!(app.object_ink(hole, Kind::Hole), allowed);
        assert_eq!(
            app.schema_hover(slab).as_deref(),
            Some("Перемещение: Заблокировано")
        );
        assert_eq!(
            app.schema_hover(hole).as_deref(),
            Some("Перемещение: Разрешено")
        );

        app.contours[1].placement.movement_locked = true;
        app.schema_refresh();
        assert_eq!(app.object_ink(hole, Kind::Hole), blocked);
    }

    #[test]
    fn thickness_scale_contains_only_distinct_visible_thicknesses() {
        let mut app = App::default();
        for (i, thickness_mm) in [180., 200., 600., 180.].into_iter().enumerate() {
            let x = 2000. * i as f64;
            app.begin(Kind::Slab);
            app.choose_tool(Tool::Rectangle);
            app.sketch_click([x, 0.], false);
            app.sketch_click([x + 1000., 1000.], false);
            app.cancel();
            app.stiffnesses
                .plate_thickness_mm
                .insert(app.contours[i].id, thickness_mm);
        }
        app.schema_analysis.mode = Some(Mode::Thickness);
        app.schema_refresh();
        assert_eq!(
            app.schema_analysis.scales[0]
                .bounds()
                .unwrap()
                .discrete
                .unwrap(),
            [180., 200., 600.]
        );
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 200.));
        let out = crate::plan_trace::headless::pass(&ctx, egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique("thickness_legend"),
            ));
            app.schema_legend(&painter, rect);
        });
        let labels = out
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    Some(t)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(labels.len(), 3);
        for (i, label) in labels.iter().enumerate() {
            let center = 12. + (i as f32 + 0.5) * (976. / 3.);
            assert!((label.pos.x + label.galley.size().x * 0.5 - center).abs() < 1.);
            assert_eq!(
                label.galley.job.text,
                app.display_text.number([180., 200., 600.][i])
            );
        }
        app.view_visibility.contours.insert(app.contours[2].id);
        app.schema_refresh();
        assert_eq!(
            app.schema_analysis.scales[0]
                .bounds()
                .unwrap()
                .discrete
                .unwrap(),
            [180., 200.]
        );
    }

    #[test]
    fn values_switch_works_before_meshing_and_follows_the_active_mosaic() {
        let mut app = App::new_project();
        app.begin(Kind::Slab);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([4000., 4000.], false);
        app.sync_building_objects();
        app.sync_stiffness_sources();
        let id = app.contours[0].id;
        assert!(app.analysis.is_none() && app.fe_mesh.is_none());
        app.show_result_values = true;
        assert!(!app.schema_values_visible());
        for mode in [
            Mode::Thickness,
            Mode::Materials,
            Mode::Floors,
            Mode::MeshSize,
        ] {
            app.set_schema_analysis_mode(Some(mode));
            app.schema_refresh();
            assert!(app.schema_values_visible());
            let label = app.schema_caption(id).unwrap();
            match mode {
                Mode::Thickness => assert_eq!(
                    label,
                    app.display_text.number(app.materials[&id].thickness_mm)
                ),
                Mode::Materials => assert_eq!(
                    label,
                    app.stiffnesses.elastic[&app.stiffnesses.material_id(id).unwrap()].name
                ),
                Mode::Floors => assert_eq!(label, "1"),
                _ => assert_eq!(label, app.display_text.number(app.mesh_size)),
            }
        }
        app.show_result_values = false;
        assert!(!app.schema_values_visible());
    }

    #[test]
    fn schema_centers_follow_plate_openings_and_individual_wall_segments() {
        let mut app = App::default();
        app.begin(Kind::Slab);
        app.choose_tool(Tool::Rectangle);
        app.sketch_click([0., 0.], false);
        app.sketch_click([1000., 1000.], false);
        app.cancel();
        let plate = app.contours[0].clone();
        app.contours.push(Contour {
            id: plate.id + 1,
            kind: Kind::Hole,
            parent: Some(plate.id),
            points: vec![[100., 400.], [300., 400.], [300., 600.], [100., 600.]],
            ..plate.clone()
        });
        let wall = Contour {
            id: plate.id + 2,
            kind: Kind::Support,
            parent: None,
            support_open: true,
            points: vec![[0., 0.], [1000., 0.], [1000., 1500.]],
            ..plate.clone()
        };
        let heights = app.source_heights(&wall);
        let z = (heights[0] + heights[1]) * 0.5;
        app.contours.push(wall.clone());
        let centers = app.schema_centers();
        let [point] = centers[&plate.id].as_slice() else {
            panic!("one plate label")
        };
        assert!((point[0] - 512.5).abs() < 1e-6);
        assert!((point[1] - 500.).abs() < 1e-6);
        assert_eq!(centers[&wall.id], [[500., 0., z], [1000., 750., z]]);
    }

    #[test]
    fn modulus_floors_and_mesh_size_share_discrete_visible_values() {
        use crate::plan_trace::fem::element::Material;
        let mut app = App::default();
        for (i, (e_mpa, mesh_size_mm)) in [(23500., 0.), (31850., 350.), (50000., 200.)]
            .into_iter()
            .enumerate()
        {
            let x = 2000. * i as f64;
            app.begin(Kind::Slab);
            app.choose_tool(Tool::Rectangle);
            app.sketch_click([x, 0.], false);
            app.sketch_click([x + 1000., 1000.], false);
            app.cancel();
            let c = &mut app.contours[i];
            c.mesh_size_mm = mesh_size_mm;
            let mat = app.stiffnesses.plate_material(Material {
                e_mpa,
                ..Default::default()
            });
            app.stiffnesses.contour_materials.insert(c.id, mat);
            let floor_id = (i + 1) as u64;
            app.building.contour_floors.insert(c.id, floor_id);
            if i != 0 {
                app.building.floors.push(building::Floor {
                    id: floor_id,
                    name: format!("Этаж {floor_id}"),
                    elevation_mm: 3000. * i as f64,
                    height_mm: 3000.,
                });
            }
        }
        app.building.enabled = true;
        app.spatial.enabled = true;
        app.building.hidden_floors.insert(3);
        for (mode, expected) in [
            (Mode::Modulus, [23500., 31850.]),
            (Mode::Floors, [1., 2.]),
            (Mode::MeshSize, [0., 350.]),
        ] {
            app.schema_analysis.mode = Some(mode);
            app.schema_refresh();
            assert_eq!(
                app.schema_analysis.scales[mode.scale_index().unwrap()]
                    .bounds()
                    .unwrap()
                    .discrete
                    .unwrap(),
                expected
            );
        }
    }
}
