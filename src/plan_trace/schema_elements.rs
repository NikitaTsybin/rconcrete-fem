//! Metrics use the same physical surface and member indices as FE properties.
use super::*;
use crate::plan_trace::fem::shell;

#[derive(Default)]
pub(super) struct Metrics {
    key: Vec<u64>,
    // Each mode covers one family. Hidden elements have no value.
    values: Vec<Option<f64>>,
    colors: Vec<Option<Color32>>,
    filtered: bool,
    hidden_plan: Vec<bool>,
    pub(super) empty: bool,
}

fn min_edge_mm(scene: &shell::Scene, nodes: &[usize]) -> f64 {
    nodes
        .iter()
        .zip(nodes.iter().cycle().skip(1))
        .map(|(&a, &b)| fe_properties::distance_mm(scene.xyz[a], scene.xyz[b]))
        .fold(f64::INFINITY, f64::min)
}

impl App {
    pub(in crate::plan_trace::app) fn element_mosaic(&self) -> bool {
        self.schema_analysis.mode.is_some_and(Mode::element_metric)
    }
    pub(in crate::plan_trace::app) fn bar_mosaic(&self) -> bool {
        self.schema_analysis.mode == Some(Mode::BarLength)
    }
    fn element_values(&self, scene: &shell::Scene, mode: Mode) -> Vec<Option<f64>> {
        // Recompute the full range independently of the previous band filter.
        let draw = self.unscaled_draw_list(scene);
        if mode == Mode::BarLength {
            let mut values = vec![None; scene.beams.len()];
            for &i in &draw.beams {
                let beam = &scene.beams[i];
                let ends = beam.nodes.map(|n| scene.xyz[n]);
                if self.spatial.enabled {
                    if self.sections.segment_interval(ends).is_none() {
                        continue;
                    }
                } else if self.building.enabled
                    && self
                        .view_contour(beam.id)
                        .is_some_and(|c| !self.on_active_floor(c))
                {
                    continue;
                }
                values[i] = Some(fe_properties::distance_mm(ends[0], ends[1]));
            }
            return values;
        }
        let mut values = vec![None; scene.surfaces.len()];
        for &i in &draw.surfaces {
            let s = &scene.surfaces[i];
            if !self.spatial.enabled
                && (s.support.is_some()
                    || !s
                        .display
                        .first()
                        .is_some_and(|&d| self.mesh_element_on_floor(d)))
            {
                continue;
            }
            let value = if mode == Mode::ElementArea {
                fe_properties::surface_area_m2(scene, s)
            } else {
                min_edge_mm(scene, &s.nodes)
            };
            values[i] = value.is_finite().then_some(value);
        }
        values
    }
    pub(super) fn refresh_element_mosaic(&mut self, mode: Mode) {
        if self.fe_mesh.is_none() {
            self.set_schema_analysis_mode(None);
            return;
        }
        let mut key = self.fe_scene_key();
        key.extend([
            mode as u64,
            self.view_visibility.revision as u64,
            self.spatial.enabled as u64,
            self.building.active,
            self.spatial_style_key(),
        ]);
        if self.schema_analysis.elements.key == key {
            return;
        }
        let values = match self.with_numbering_scene(|scene| self.element_values(scene, mode)) {
            Ok(values) => values,
            Err(e) => {
                self.set_schema_analysis_mode(None);
                self.status = e;
                return;
            }
        };
        let mut visible = values.iter().flatten().copied();
        let first = visible.next();
        let empty = first.is_none();
        let range = first.map_or([0., 1.], |first| {
            let [lo, hi] = visible.fold([first, first], |[lo, hi], v| [lo.min(v), hi.max(v)]);
            if hi - lo <= 64. * f64::EPSILON * hi.abs() {
                [lo, lo]
            } else {
                [lo, hi]
            }
        });
        let state = &mut self.schema_analysis;
        state.values.clear();
        state.inks.clear();
        state.legend.clear();
        state.range = range;
        if range[0] == range[1] {
            let index = state.active_scale().unwrap();
            state.scales[index].sync_discrete_values(vec![range[0]]);
        }
        state.elements = Metrics {
            key,
            values,
            empty,
            ..Default::default()
        };
        self.refresh_metric_colors();
        self.invalidate_schema_colors();
    }

    pub(super) fn refresh_metric_colors(&mut self) {
        let state = &self.schema_analysis;
        let Some(index) = state.active_scale() else {
            return;
        };
        let scale = &state.scales[index];
        let mut filtered = false;
        let colors = state
            .elements
            .values
            .iter()
            .map(|value| {
                let ink = scale.color((*value)?, state.range);
                filtered |= ink.is_none();
                ink
            })
            .collect::<Vec<_>>();
        let mut hidden_plan = Vec::new();
        if filtered && !self.spatial.enabled && !self.bar_mosaic() {
            let _ = self.with_numbering_scene(|scene| {
                hidden_plan.resize(self.fe_mesh.as_ref().map_or(0, |m| m.elements.len()), false);
                for (surface, color) in scene.surfaces.iter().zip(&colors) {
                    if color.is_none() {
                        for &d in &surface.display {
                            if let Some(hidden) = hidden_plan.get_mut(d) {
                                *hidden = true;
                            }
                        }
                    }
                }
            });
        }
        let metrics = &mut self.schema_analysis.elements;
        metrics.colors = colors;
        metrics.filtered = filtered;
        metrics.hidden_plan = hidden_plan;
    }

    pub(in crate::plan_trace::app) fn metric_filter_key(&self) -> Option<u64> {
        self.schema_analysis
            .elements
            .filtered
            .then_some(self.schema_analysis.revision)
    }

    pub(in crate::plan_trace::app) fn hidden_metric_displays(&self) -> &[bool] {
        &self.schema_analysis.elements.hidden_plan
    }

    pub(in crate::plan_trace::app) fn metric_visible(&self, index: usize) -> bool {
        self.schema_analysis
            .elements
            .colors
            .get(index)
            .is_some_and(Option::is_some)
    }
    fn metric(&self, bar: bool, index: usize) -> Option<f64> {
        if !self.element_mosaic() || self.bar_mosaic() != bar {
            return None;
        }
        self.schema_analysis
            .elements
            .values
            .get(index)
            .copied()
            .flatten()
    }
    pub(in crate::plan_trace::app) fn element_ink(
        &self,
        bar: bool,
        index: usize,
    ) -> Option<Color32> {
        if self.bar_mosaic() != bar {
            return None;
        }
        self.schema_analysis
            .elements
            .colors
            .get(index)
            .copied()
            .flatten()
    }
    pub(in crate::plan_trace::app) fn element_caption(
        &self,
        bar: bool,
        index: usize,
    ) -> Option<String> {
        self.element_ink(bar, index)?;
        Some(self.display_text.number(self.metric(bar, index)?))
    }
    pub(in crate::plan_trace::app) fn element_band_items(
        &self,
        rect: Rect,
        pointer: Pos2,
    ) -> Option<Vec<(u8, usize)>> {
        if !self.element_mosaic() || self.schema_analysis.elements.empty {
            return None;
        }
        let state = &self.schema_analysis;
        let scale = &state.scales[state.active_scale()?];
        let band = scale.legend_band_at(rect, pointer, state.range, self.display_text.size)?;
        if !scale.band_enabled(band) {
            return Some(vec![]);
        }
        self.with_numbering_scene(|scene| {
            let in_filter = |id| {
                !self.spatial.enabled
                    || self.selection_all_floors
                    || self
                        .view_contour(id)
                        .is_none_or(|c| self.on_active_floor(c))
            };
            state
                .elements
                .values
                .iter()
                .enumerate()
                .filter_map(|(i, value)| {
                    if scale.value_band((*value)?, state.range) != Some(band) {
                        return None;
                    }
                    if self.bar_mosaic() {
                        return in_filter(scene.beams.get(i)?.id).then_some((1, i));
                    }
                    let surface = scene.surfaces.get(i)?;
                    let display = surface.display.first();
                    let owner = surface.support.or_else(|| {
                        self.fe_mesh
                            .as_ref()?
                            .building
                            .as_ref()?
                            .element_slabs
                            .get(*display?)
                            .copied()
                    });
                    if owner.is_some_and(|id| !in_filter(id)) {
                        return None;
                    }
                    Some(display.map_or((2, i), |&d| (0, d)))
                })
                .collect()
        })
        .ok()
    }
    pub(in crate::plan_trace::app) fn paint_element_plan(
        &self,
        painter: &egui::Painter,
        rect: Rect,
    ) {
        let key = vec![
            self.schema_analysis.revision,
            self.camera.center[0].to_bits(),
            self.camera.center[1].to_bits(),
            self.camera.zoom.to_bits(),
            self.camera.angle.to_bits(),
            rect.left().to_bits() as u64,
            rect.top().to_bits() as u64,
            rect.width().to_bits() as u64,
            rect.height().to_bits() as u64,
        ];
        let mut cache = self.schema_analysis.mesh.borrow_mut();
        if cache.as_ref().is_none_or(|(old, _)| *old != key) {
            let mut output = egui::Mesh::default();
            let _ = self.with_numbering_scene(|scene| {
                let xy = |n: usize| [scene.xyz[n][0], scene.xyz[n][1]];
                let bar = self.bar_mosaic();
                for (i, value) in self.schema_analysis.elements.values.iter().enumerate() {
                    if value.is_none() {
                        continue;
                    }
                    let Some(color) = self.element_ink(bar, i) else {
                        continue;
                    };
                    if bar {
                        let [a, b] = scene.beams[i]
                            .nodes
                            .map(|n| self.camera.screen(xy(n), rect));
                        if !rect.expand(4.).intersects(Rect::from_two_pos(a, b)) {
                            continue;
                        }
                        let d = b - a;
                        let [u, v] = if d.length_sq() < 1. {
                            [egui::vec2(4., 0.), egui::vec2(0., 4.)]
                        } else {
                            [egui::Vec2::ZERO, d.normalized().rot90() * 3.]
                        };
                        let start = output.vertices.len() as u32;
                        for p in [a - u - v, b + u - v, b + u + v, a - u + v] {
                            output.colored_vertex(p, color);
                        }
                        output.add_triangle(start, start + 1, start + 2);
                        output.add_triangle(start, start + 2, start + 3);
                    } else {
                        let nodes = &scene.surfaces[i].nodes;
                        for pair in nodes.get(1..).unwrap_or_default().windows(2) {
                            append_triangle(
                                &mut output,
                                [nodes[0], pair[0], pair[1]].map(xy),
                                self.camera,
                                rect,
                                color,
                            );
                        }
                    }
                }
            });
            *cache = Some((key, std::sync::Arc::new(output)));
        }
        if let Some((_, mesh)) = &*cache {
            painter.add(egui::Shape::Mesh(mesh.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_top_band_drops_fill_edges_and_labels_without_changing_range() {
        let mut app = App::default();
        app.spatial.enabled = true;
        app.building.enabled = false;
        app.show_mesh = true;
        let face = |start| shell::Surface {
            rigid_z_mm: 0.,
            nodes: vec![start, start + 1, start + 2],
            material: Default::default(),
            display: vec![start / 3],
            support: None,
        };
        let scene = shell::Scene {
            xyz: vec![
                [0., 0., 0.],
                [500., 0., 0.],
                [0., 500., 0.],
                [0., 0., 1000.],
                [1000., 0., 1000.],
                [0., 1000., 1000.],
            ],
            surfaces: vec![face(0), face(3)],
            ..Default::default()
        };
        app.fe_mesh = Some(crate::plan_trace::meshing::Mesh {
            building: None,
            nodes: vec![],
            quads: vec![],
            constrained_nodes: Default::default(),
            constrained_edges: Default::default(),
            elements: vec![],
            edges: vec![],
            support_boundary: Default::default(),
        });
        let mode = Mode::ElementArea;
        app.set_schema_analysis_mode(Some(mode));
        let values = app.element_values(&scene, mode);
        app.schema_analysis.elements.values = values.clone();
        app.schema_analysis.range = [0.125, 0.5];
        let scale = mode.scale_index().unwrap();
        app.schema_analysis.scales[scale].set_band_visibility(7, false);
        app.refresh_metric_colors();
        app.invalidate_schema_colors();
        assert_eq!(app.spatial_draw_list(&scene).surfaces, [0]);
        assert!(app.element_caption(false, 1).is_none());
        let world = spatial_world::geometry(&app, &scene, [0.; 3], 1000., None, vec![1]);
        assert_eq!(world.faces.len(), 3);
        assert_eq!(world.mesh_edges.len(), 3);
        assert_eq!(app.element_values(&scene, mode), values);
        app.schema_analysis.scales[scale].set_band_visibility(7, true);
        app.refresh_metric_colors();
        app.invalidate_schema_colors();
        assert_eq!(app.spatial_draw_list(&scene).surfaces, [0, 1]);
        assert!(app.element_caption(false, 1).is_some());
    }

    #[test]
    fn vertical_cells_use_xyz_and_ignore_a_short_display_diagonal() {
        let mut app = App::default();
        app.spatial.enabled = true;
        app.building.enabled = false;
        app.drawing_visibility.contours[2] = true;
        app.drawing_visibility.beam = true;
        let mut scene = shell::Scene {
            xyz: vec![
                [0., 0., 0.],
                [400., 0., -300.],
                [0., 0., 100.],
                [-400., 0., 400.],
            ],
            surfaces: vec![shell::Surface {
                rigid_z_mm: 0.,
                nodes: vec![0, 1, 2, 3],
                material: Default::default(),
                display: vec![],
                support: Some(42),
            }],
            beams: vec![shell::BeamGeometry {
                nodes: [0, 1],
                id: 44,
                roll_angle_rad: 0.,
                rigid_offset_mm: [0.; 2],
                end_releases: [0; 2],
                section: crate::plan_trace::fem::beam::Section {
                    material: Default::default(),
                    width_mm: 200.,
                },
            }],
            ..Default::default()
        };
        assert!((app.element_values(&scene, Mode::ElementArea)[0].unwrap() - 0.04).abs() < 1e-12);
        assert_eq!(app.element_values(&scene, Mode::MinEdge), [Some(500.)]);
        assert_eq!(app.element_values(&scene, Mode::BarLength), [Some(500.)]);
        app.schema_analysis.mode = Some(Mode::BarLength);
        let world = spatial_world::geometry(&app, &scene, [0.; 3], 500., None, vec![12]);
        assert!(
            world.faces.is_empty(),
            "A solid wall hides the member mosaic"
        );
        scene.surfaces[0].nodes.pop();
        assert_eq!(app.element_values(&scene, Mode::MinEdge), [Some(100.)]);
        assert!((app.element_values(&scene, Mode::ElementArea)[0].unwrap() - 0.02).abs() < 1e-12);
        app.drawing_visibility.contours[2] = false;
        assert_eq!(app.element_values(&scene, Mode::ElementArea), [None]);
    }
}
