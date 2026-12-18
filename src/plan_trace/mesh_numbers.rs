//! Labels share the physical FE numbering used by the properties window.
use super::*;
use crate::plan_trace::fem::shell;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum KindLabel {
    Metric,
    Element,
    Node,
}
struct Label {
    kind: KindLabel,
    number: usize,
    at: Pos2,
    depth: f64,
}

pub(super) fn reserve_label(occupied: &mut HashSet<(i32, i32)>, area: Rect) -> bool {
    let bin = |p: Pos2| ((p.x / 12.).floor() as i32, (p.y / 12.).floor() as i32);
    let [lo, hi] = [bin(area.min), bin(area.max)];
    if (lo.0..=hi.0).any(|x| (lo.1..=hi.1).any(|y| occupied.contains(&(x, y)))) {
        return false;
    }
    for x in lo.0..=hi.0 {
        for y in lo.1..=hi.1 {
            occupied.insert((x, y));
        }
    }
    true
}

fn mean(points: &[[f64; 3]]) -> Option<[f64; 3]> {
    (!points.is_empty()).then(|| {
        std::array::from_fn(|a| points.iter().map(|p| p[a]).sum::<f64>() / points.len() as f64)
    })
}
fn anchor(mut points: Vec<[f64; 3]>, sections: Option<&sections::State>) -> Option<[f64; 3]> {
    let Some(sections) = sections.filter(|s| s.active()) else {
        return mean(&points);
    };
    if points.len() == 2 {
        let [a, b] = [points[0], points[1]];
        let range = sections.segment_interval([a, b])?;
        let t = (range[0] + range[1]) * 0.5;
        return Some(std::array::from_fn(|i| a[i] + t * (b[i] - a[i])));
    }
    for (i, plane) in sections.active_planes() {
        let mut clipped = Vec::new();
        let mut a = *points.last()?;
        let mut da = plane.distance(i, a);
        for &b in &points {
            let db = plane.distance(i, b);
            if (da < 0.) != (db < 0.) {
                let t = da / (da - db);
                clipped.push(std::array::from_fn(|i| a[i] + t * (b[i] - a[i])));
            }
            if db >= 0. {
                clipped.push(b);
            }
            a = b;
            da = db;
        }
        points = clipped;
        if points.len() < 3 {
            return None;
        }
    }
    mean(&points)
}

fn element_anchor(
    scene: &shell::Scene,
    nodes: &[usize],
    sections: Option<&sections::State>,
) -> Option<[f64; 3]> {
    if nodes.is_empty() {
        return None;
    }
    if sections.is_none_or(|s| !s.active()) {
        return Some(std::array::from_fn(|a| {
            nodes.iter().map(|&n| scene.xyz[n][a]).sum::<f64>() / nodes.len() as f64
        }));
    }
    anchor(nodes.iter().map(|&n| scene.xyz[n]).collect(), sections)
}

impl App {
    fn metric_labels(&self) -> bool {
        self.element_mosaic() && self.show_result_values
    }

    fn mesh_number_labels(
        &self,
        rect: Rect,
        scene: &shell::Scene,
        project: impl Fn([f64; 3]) -> (Pos2, f64),
        visible: impl Fn(Pos2, f64) -> bool,
        spatial: bool,
    ) -> Vec<Label> {
        let flags = self.drawing_visibility;
        let metrics = self.metric_labels();
        if !flags.node_numbers && !flags.element_numbers && !metrics {
            return vec![];
        }
        let draw = self.spatial_draw_list(scene);
        // Bound text layout work by the viewport, rather than the model size.
        // One frontmost candidate per screen cell and label kind is retained.
        let mut cells = BTreeMap::<(KindLabel, i32, i32), Vec<Label>>::new();
        let width = (self.display_text.size * 6.).max(48.);
        let height = self.display_text.size + 7.;
        let mut include = |kind, number, xyz| {
            let (at, depth) = project(xyz);
            if !depth.is_finite() || !at.x.is_finite() || !at.y.is_finite() || !rect.contains(at) {
                return;
            }
            let key = (
                kind,
                ((at.x - rect.left()) / width) as i32,
                ((at.y - rect.top()) / height) as i32,
            );
            cells.entry(key).or_default().push(Label {
                kind,
                number,
                at,
                depth,
            });
        };
        let mut nodes = vec![
            false;
            if flags.node_numbers {
                scene.xyz.len()
            } else {
                0
            }
        ];
        let sections = spatial.then_some(&self.sections);
        for &i in &draw.surfaces {
            let surface = &scene.surfaces[i];
            if !spatial && self.building.enabled {
                let on_floor = if let Some(id) = surface.support {
                    self.building.owner(id) == self.building.active
                } else {
                    surface
                        .display
                        .first()
                        .is_none_or(|&i| self.mesh_element_on_floor(i))
                };
                if !on_floor {
                    continue;
                }
            }
            if flags.node_numbers {
                for &n in &surface.nodes {
                    nodes[n] = true;
                }
            }
            let metric = metrics && !self.bar_mosaic() && self.metric_visible(i);
            if flags.element_numbers || metric {
                if let Some(p) = element_anchor(scene, &surface.nodes, sections) {
                    include(
                        if metric {
                            KindLabel::Metric
                        } else {
                            KindLabel::Element
                        },
                        i + 1,
                        p,
                    );
                }
            }
        }
        for &i in &draw.beams {
            let beam = &scene.beams[i];
            if !spatial
                && self.building.enabled
                && self
                    .view_contour(beam.id)
                    .is_some_and(|c| !self.on_active_floor(c))
            {
                continue;
            }
            if flags.node_numbers {
                for n in beam.nodes {
                    nodes[n] = true;
                }
            }
            let metric = metrics && self.bar_mosaic() && self.metric_visible(i);
            if flags.element_numbers || metric {
                if let Some(mut p) = element_anchor(scene, &beam.nodes, sections) {
                    if metric && spatial {
                        if let Ok(arm) = beam.rigid_arm(&scene.xyz) {
                            p = std::array::from_fn(|k| p[k] + arm[k]);
                        }
                    }
                    include(
                        if metric {
                            KindLabel::Metric
                        } else {
                            KindLabel::Element
                        },
                        scene.surfaces.len() + i + 1,
                        p,
                    );
                }
            }
        }
        if flags.node_numbers {
            for n in nodes
                .iter()
                .enumerate()
                .filter_map(|(n, &visible)| visible.then_some(n))
            {
                let p = scene.xyz[n];
                if !spatial || self.sections.contains(p) {
                    include(KindLabel::Node, n + 1, p);
                }
            }
        }
        // Test the nearest candidates first. Once a label is visible, nothing
        // behind it in this cell can win, even on a densely overlaid building.
        let mut labels = cells
            .into_values()
            .filter_map(|mut candidates| {
                candidates.sort_unstable_by(|a, b| {
                    b.depth.total_cmp(&a.depth).then(a.number.cmp(&b.number))
                });
                candidates.into_iter().find(|l| visible(l.at, l.depth))
            })
            .collect::<Vec<_>>();
        labels.sort_by(|a, b| {
            b.depth
                .total_cmp(&a.depth)
                .then(a.kind.cmp(&b.kind))
                .then(a.number.cmp(&b.number))
        });
        labels
    }
    fn paint_mesh_number_labels(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        labels: Vec<Label>,
        surface_count: usize,
    ) {
        let mut occupied = HashSet::new();
        let font = egui::FontId::proportional(self.display_text.size);
        let ink = self.display_text.ink();
        let bg = self.canvas_background();
        for label in labels {
            let text = match label.kind {
                KindLabel::Metric => {
                    let bar = self.bar_mosaic();
                    let index = label.number - 1 - if bar { surface_count } else { 0 };
                    let Some(text) = self.element_caption(bar, index) else {
                        continue;
                    };
                    if self.drawing_visibility.element_numbers {
                        format!("КЭ {} · {text}", label.number)
                    } else {
                        text
                    }
                }
                KindLabel::Node => format!("У{}", label.number),
                KindLabel::Element => format!("КЭ {}", label.number),
            };
            let galley = painter.layout_no_wrap(text, font.clone(), ink);
            let at = if label.kind == KindLabel::Metric && self.bar_mosaic() {
                label.at + egui::vec2(6., -galley.size().y * 0.5)
            } else if label.kind == KindLabel::Node {
                label.at + egui::vec2(4., -galley.size().y - 3.)
            } else {
                label.at - galley.size() * 0.5
            };
            let area = Rect::from_min_size(at, galley.size()).expand(2.);
            if !rect.contains_rect(area) {
                continue;
            }
            if !reserve_label(&mut occupied, area) {
                continue;
            }
            painter.rect_filled(
                area,
                2.,
                Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 230),
            );
            painter.galley(at, galley, ink);
        }
    }
    pub(super) fn paint_mesh_numbers_2d(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        camera: Camera,
    ) {
        if !self.drawing_visibility.node_numbers
            && !self.drawing_visibility.element_numbers
            && !self.metric_labels()
        {
            return;
        }
        if self.fe_mesh.is_none()
            || !model::same_mesh_input(&self.mesh_input, &self.contours)
            || self.mesh_built_size != self.mesh_size
        {
            return;
        }
        let z = if self.building.enabled {
            self.building.floor(self.building.active).elevation_mm
        } else {
            0.
        };
        let _ = self.with_numbering_scene(|scene| {
            let labels = self.mesh_number_labels(
                rect,
                scene,
                |p| (camera.screen([p[0], p[1]], rect), -(p[2] - z).abs()),
                |_, _| true,
                false,
            );
            self.paint_mesh_number_labels(painter, rect, labels, scene.surfaces.len());
        });
    }
    pub(super) fn paint_mesh_numbers_3d(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        scene: &shell::Scene,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        occlusion: Option<&spatial_results::Occlusion>,
    ) {
        if !self.drawing_visibility.node_numbers
            && !self.drawing_visibility.element_numbers
            && !self.metric_labels()
        {
            return;
        }
        let labels = self.mesh_number_labels(
            rect,
            scene,
            project,
            |p, d| occlusion.is_none_or(|o| o.visible(p, d)),
            true,
        );
        self.paint_mesh_number_labels(painter, rect, labels, scene.surfaces.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_trace::meshing::{Element, Mesh, Node, Quad};
    fn fixture() -> (App, shell::Scene) {
        let mut app = App::default();
        app.building.enabled = false;
        app.contours = vec![serde_json::from_value(serde_json::json!({"id":1,"kind":"Slab","points":[[0,0],[1000,0],[1000,1000],[0,1000]],"support_open":false,"parent":null,"load":null,"refinement":null,"curves":[]})).unwrap()];
        app.next_id = 2;
        app.mesh_generation = 1;
        app.mesh_size = 500.;
        app.mesh_built_size = 500.;
        app.mesh_input = app.contours.clone();
        app.materials.insert(1, Default::default());
        let xyz = vec![
            [0., 0., 0.],
            [1000., 0., 0.],
            [1000., 1000., 0.],
            [0., 1000., 0.],
        ];
        app.fe_mesh = Some(Mesh {
            building: None,
            nodes: xyz
                .iter()
                .enumerate()
                .map(|(i, p)| Node {
                    id: i as u64 + 1,
                    xy: [p[0], p[1]],
                })
                .collect(),
            quads: vec![Quad {
                id: 1,
                nodes: [0, 1, 2, 3],
                display_triangles: [1, 2],
                diagonal: [0, 2],
            }],
            elements: vec![
                Element {
                    id: 1,
                    nodes: [0, 1, 2],
                    supports: vec![],
                },
                Element {
                    id: 2,
                    nodes: [0, 2, 3],
                    supports: vec![],
                },
            ],
            edges: vec![[0, 1], [1, 2], [2, 3], [3, 0], [0, 2]],
            constrained_nodes: Default::default(),
            constrained_edges: Default::default(),
            support_boundary: Default::default(),
        });
        let scene = shell::Scene {
            xyz,
            plan: (0..4).collect(),
            surfaces: vec![shell::Surface {
                rigid_z_mm: 0.,
                nodes: vec![0, 1, 2, 3],
                material: Default::default(),
                display: vec![0, 1],
                support: None,
            }],
            beams: vec![shell::BeamGeometry {
                end_releases: [0; 2],
                rigid_offset_mm: [0.; 2],
                roll_angle_rad: 0.,
                id: 99,
                nodes: [0, 1],
                section: crate::plan_trace::fem::beam::Section {
                    material: Default::default(),
                    width_mm: 200.,
                },
            }],
            ..Default::default()
        };
        (app, scene)
    }
    fn rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, egui::vec2(1200., 1200.))
    }
    fn project(p: [f64; 3]) -> (Pos2, f64) {
        (Pos2::new(p[0] as f32 + 50., p[1] as f32 + 50.), p[2])
    }
    fn elements(labels: &[Label]) -> Vec<usize> {
        labels
            .iter()
            .filter(|l| l.kind == KindLabel::Element)
            .map(|l| l.number)
            .collect()
    }
    #[test]
    fn mesh_numbers_use_one_physical_quad_and_then_beam_numbers_with_independent_flags() {
        let (mut app, scene) = fixture();
        assert!(app
            .mesh_number_labels(rect(), &scene, project, |_, _| true, true)
            .is_empty());
        app.drawing_visibility.element_numbers = true;
        assert_eq!(
            elements(&app.mesh_number_labels(rect(), &scene, project, |_, _| true, true)),
            [1, 2]
        );
        app.drawing_visibility.element_numbers = false;
        app.drawing_visibility.node_numbers = true;
        let labels = app.mesh_number_labels(rect(), &scene, project, |_, _| true, true);
        assert!(elements(&labels).is_empty());
        assert_eq!(labels.len(), 4);
        assert_eq!(
            labels.iter().map(|l| l.number).collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
    }
    #[test]
    fn mesh_numbers_respect_fe_fragment_and_hidden_source_without_renumbering() {
        let (mut app, scene) = fixture();
        app.drawing_visibility.element_numbers = true;
        app.drawing_visibility.node_numbers = true;
        app.fe_selection.items.insert((1, 0));
        app.fragment_selected_fe(true);
        let labels = app.mesh_number_labels(rect(), &scene, project, |_, _| true, true);
        assert_eq!(elements(&labels), [2]);
        assert_eq!(
            labels
                .iter()
                .filter(|l| l.kind == KindLabel::Node)
                .map(|l| l.number)
                .collect::<Vec<_>>(),
            [1, 2]
        );
        let (mut app, scene) = fixture();
        app.drawing_visibility.element_numbers = true;
        app.view_visibility.contours.insert(1);
        app.view_visibility_changed();
        assert_eq!(
            elements(&app.mesh_number_labels(rect(), &scene, project, |_, _| true, true)),
            [2]
        );
    }
    #[test]
    fn labels_stop_at_the_first_visible_candidate_in_each_cell() {
        let (mut app, mut scene) = fixture();
        app.spatial.enabled = true;
        app.drawing_visibility.element_numbers = true;
        app.drawing_visibility.node_numbers = false;
        scene.beams.clear();
        for i in 1..100 {
            let start = scene.xyz.len();
            scene.xyz.extend([
                [0., 0., i as f64],
                [1000., 0., i as f64],
                [1000., 1000., i as f64],
                [0., 1000., i as f64],
            ]);
            let mut face = scene.surfaces[0].clone();
            face.nodes = (start..start + 4).collect();
            scene.surfaces.push(face);
        }
        let calls = std::cell::Cell::new(0);
        let labels = app.mesh_number_labels(
            rect(),
            &scene,
            project,
            |_, z| {
                calls.set(calls.get() + 1);
                z < 99.
            },
            true,
        );
        assert_eq!(elements(&labels), [99]);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn mesh_numbers_hide_occluded_nodes_and_label_clipped_parts() {
        let (mut app, mut scene) = fixture();
        app.spatial.enabled = true;
        app.drawing_visibility.element_numbers = true;
        app.drawing_visibility.node_numbers = true;
        scene.xyz.extend([
            [0., 0., 100.],
            [1000., 0., 100.],
            [1000., 1000., 100.],
            [0., 1000., 100.],
        ]);
        scene.surfaces.push(shell::Surface {
            rigid_z_mm: 0.,
            nodes: vec![4, 5, 6, 7],
            material: Default::default(),
            display: vec![],
            support: None,
        });
        let projected = scene.xyz.iter().copied().map(project).collect::<Vec<_>>();
        let occlusion = spatial_results::Occlusion::new_visible(rect(), &scene, &projected, &app);
        let labels = app.mesh_number_labels(
            rect(),
            &scene,
            project,
            |p, d| occlusion.visible(p, d),
            true,
        );
        assert_eq!(elements(&labels), [2]);
        assert!(labels
            .iter()
            .filter(|l| l.kind == KindLabel::Node)
            .all(|l| l.number >= 5));
        let (mut app, scene) = fixture();
        app.spatial.enabled = true;
        app.drawing_visibility.element_numbers = true;
        app.drawing_visibility.node_numbers = true;
        app.sections.planes[2].enabled = true;
        app.sections.planes[2].offset_mm = 750.;
        let labels = app.mesh_number_labels(rect(), &scene, project, |_, _| true, true);
        assert_eq!(elements(&labels), [1, 2]);
        assert!(labels
            .iter()
            .filter(|l| l.kind == KindLabel::Element)
            .all(|l| (l.at.x - 925.).abs() < 1e-4));
        assert_eq!(
            labels
                .iter()
                .filter(|l| l.kind == KindLabel::Node)
                .map(|l| l.number)
                .collect::<Vec<_>>(),
            [2, 3]
        );
    }
    #[test]
    fn mesh_numbers_flags_roundtrip_default_off_and_do_not_invalidate_geometry_style() {
        let (mut app, _) = fixture();
        let key = app.spatial_style_key();
        app.drawing_visibility.element_numbers = true;
        app.drawing_visibility.node_numbers = true;
        assert_eq!(key, app.spatial_style_key());
        let mut json = serde_json::to_value(app.project_snapshot()).unwrap();
        let mut other = App::default();
        other
            .apply_project(
                serde_json::from_value(json.clone()).unwrap(),
                PathBuf::from("numbers.slab.zip"),
            )
            .unwrap();
        assert!(other.drawing_visibility.node_numbers && other.drawing_visibility.element_numbers);
        let flags = json["settings"]["drawing_visibility"]
            .as_object_mut()
            .unwrap();
        flags.remove("node_numbers");
        flags.remove("element_numbers");
        other
            .apply_project(
                serde_json::from_value(json).unwrap(),
                PathBuf::from("numbers.slab.zip"),
            )
            .unwrap();
        assert!(
            !other.drawing_visibility.node_numbers && !other.drawing_visibility.element_numbers
        );
    }
    #[test]
    fn element_mosaics_use_one_physical_quad_without_solving_and_reset_with_mesh() {
        use schema_analysis::Mode;
        let (mut app, _) = fixture();
        app.spatial.enabled = false;
        app.camera.center = [500., 500.];
        app.camera.zoom = 0.8;
        app.show_result_values = true;
        app.display_text.decimals = 3;
        app.set_schema_analysis_mode(Some(Mode::ElementArea));
        app.schema_refresh();
        assert!(app.element_ink(false, 0).is_some());
        assert!(app.element_ink(false, 1).is_none());
        assert!(app.element_ink(true, 0).is_none());
        let ctx = egui::Context::default();
        let out = crate::plan_trace::headless::pass(&ctx, egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique("element_plan"),
            ));
            app.paint_analysis(&painter, rect());
            app.paint_mesh_numbers_2d(&painter, rect(), app.camera);
        });
        assert!(out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Mesh(m) if m.indices.len()==6)));
        assert!(out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.job.text=="1.000")));
        app.set_schema_analysis_mode(Some(Mode::MinEdge));
        app.schema_refresh();
        assert_eq!(
            app.element_caption(false, 0),
            Some(app.display_text.number(1000.))
        );
        app.clear_mesh();
        app.schema_refresh();
        assert!(!app.element_mosaic());
        app.set_schema_analysis_mode(Some(Mode::BarLength));
        assert!(app.schema_analysis.mode.is_none());
    }
    #[test]
    fn mesh_numbers_plan_paint_reuses_scene_and_clear_is_safe() {
        let (mut app, _) = fixture();
        app.drawing_visibility.element_numbers = true;
        app.drawing_visibility.node_numbers = true;
        app.with_numbering_scene(|_| ()).unwrap();
        let camera = Camera {
            center: [500., 500.],
            zoom: 0.8,
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let out = crate::plan_trace::headless::pass(&ctx, egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique("mesh_numbers"),
            ));
            app.paint_mesh_numbers_2d(&painter, rect(), camera);
        });
        let text = out
            .shapes
            .iter()
            .filter_map(|s| {
                if let egui::Shape::Text(t) = &s.shape {
                    Some(t.galley.job.text.as_str())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert!(text.contains(&"КЭ 1"));
        assert!(text.iter().any(|s| s.starts_with('У')));
        let first = app
            .with_numbering_scene(|scene| scene.xyz.as_ptr())
            .unwrap();
        assert_eq!(
            first,
            app.with_numbering_scene(|scene| scene.xyz.as_ptr())
                .unwrap()
        );
        app.clear_mesh();
        assert!(app.with_numbering_scene(|_| ()).is_err());
        let out = crate::plan_trace::headless::pass(&ctx, egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::unique("empty_mesh_numbers"),
            ));
            app.paint_mesh_numbers_2d(&painter, rect(), camera);
        });
        assert!(out.shapes.is_empty());
    }
    #[test]
    fn mesh_numbers_plan_follows_current_storey_and_retains_global_ids() {
        let (mut app, _) = fixture();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let mut upper = app.contours[0].clone();
        upper.id = 2;
        app.contours.push(upper);
        app.next_id = 3;
        app.building.contour_floors.insert(2, 2);
        app.sync_building_objects();
        let mesh = crate::plan_trace::building_mesh::generate(
            &app.contours,
            500.,
            app.building_layout().unwrap(),
            Default::default(),
        )
        .unwrap();
        let scene = shell::scene(
            &mesh,
            &vec![Default::default(); mesh.elements.len()],
            &app.support_height,
            500.,
            &app.contours,
        )
        .unwrap();
        app.fe_mesh = Some(mesh);
        app.drawing_visibility.element_numbers = true;
        let first = elements(&app.mesh_number_labels(rect(), &scene, project, |_, _| true, false));
        assert!(!first.is_empty());
        for &number in &first {
            assert!(app.mesh_element_on_floor(scene.surfaces[number - 1].display[0]));
        }
        app.building.active = 2;
        app.view_visibility_changed();
        let second = elements(&app.mesh_number_labels(rect(), &scene, project, |_, _| true, false));
        assert!(!second.is_empty());
        for &number in &second {
            assert!(app.mesh_element_on_floor(scene.surfaces[number - 1].display[0]));
        }
        assert!(first.iter().all(|i| !second.contains(i)));
    }
}
