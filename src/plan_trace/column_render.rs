use super::*;
#[derive(Default, PartialEq)]
pub(super) struct MeshSections {
    rigid: bool,
    sections: Vec<(u64, f64, f64)>,
}

/// The footprint is kept separately from the (unordered) mesh contact nodes.
/// Only the former can be joined into a closed perimeter.
pub(super) struct ColumnSpider {
    column: u64,
    master: Point,
    outline: Vec<Point>,
    nodes: Vec<Point>,
    z: f64,
}
#[derive(PartialEq)]
struct SpiderKey {
    joints: u64,
    walls: u64,
    mesh_generation: u64,
    mesh: bool,
    building: bool,
    active: u64,
    spatial: bool,
    active_only: bool,
    hidden_floors: Vec<u64>,
    visible_columns: Vec<u64>,
}
pub(super) struct SpiderCache {
    key: SpiderKey,
    groups: std::sync::Arc<Vec<ColumnSpider>>,
}
pub(super) struct DragSpiders {
    column: u64,
    origin: Point,
    groups: std::sync::Arc<Vec<ColumnSpider>>,
    static_geometry: Option<(Vec<u64>, std::sync::Arc<Vec<spatial_depth::Vertex>>)>,
}
fn spider_lines(
    builder: &mut spatial_depth::Builder,
    group: &ColumnSpider,
    project: &impl Fn([f64; 3]) -> (Pos2, f64),
    ink: Color32,
    delta: Point,
    contacts: bool,
) {
    let at = |p: Point| project([p[0] + delta[0], p[1] + delta[1], group.z]);
    if group.outline.len() == 2 {
        builder.line([at(group.outline[0]), at(group.outline[1])], 1., ink);
        return;
    }
    for i in 0..group.outline.len() {
        builder.line(
            [
                at(group.outline[i]),
                at(group.outline[(i + 1) % group.outline.len()]),
            ],
            1.,
            ink,
        );
    }
    let nodes = if contacts {
        &group.nodes
    } else {
        &group.outline
    };
    for &p in nodes {
        builder.line([at(group.master), at(p)], 1., ink);
    }
}

impl App {
    pub(super) fn plan_edit_handles(&self, c: &Contour) -> Vec<Point> {
        let mut handles = c.handles();
        if c.kind == Kind::Column
            && (self.drawing_visibility.support_extents
                || (self.drawing_visibility.rigid_bodies
                    && self.support_height.rigid_columns
                    && self.column_joint_cache.borrow().has_rigid_zone(c.id)))
        {
            if let Some(section) = self.support_height.columns.get(&c.id) {
                handles.extend(crate::plan_trace::columns::section_corners(c, section));
            }
        }
        handles
    }
    /// Use the same visible perimeters as the renderer, including during drag.
    /// Never refresh contacts while a column is being moved.
    pub(super) fn column_rigid_outlines(&self) -> Vec<(u64, f64, Vec<Point>)> {
        if !self.drawing_visibility.rigid_bodies || self.fe_isolated() {
            return vec![];
        }
        let baseline = self.column_drag_spiders.borrow();
        let moving = self
            .drag
            .as_ref()
            .filter(|d| d.original.kind == Kind::Column);
        let cached = moving.and_then(|d| baseline.as_ref().filter(|b| b.column == d.id));
        let groups = cached.map_or_else(|| self.column_spiders(), |b| b.groups.clone());
        let delta = cached.and_then(|b| {
            let c = self.contours.iter().find(|c| c.id == b.column)?;
            let p = c.points.first()?;
            Some((b.column, [p[0] - b.origin[0], p[1] - b.origin[1]]))
        });
        groups
            .iter()
            .filter(|g| {
                self.support_height.columns.contains_key(&g.column)
                    && self
                        .view_contour(g.column)
                        .is_some_and(|c| !self.object_hidden(c) && self.on_view_floor(c))
            })
            .map(|g| {
                let shift = delta.filter(|d| d.0 == g.column).map_or([0., 0.], |d| d.1);
                (
                    g.column,
                    g.z,
                    g.outline
                        .iter()
                        .map(|p| [p[0] + shift[0], p[1] + shift[1]])
                        .collect(),
                )
            })
            .collect()
    }
    pub(super) fn begin_column_drag_spiders(&self, column: u64) {
        let Some(c) = self
            .contours
            .iter()
            .find(|c| c.id == column && c.kind == Kind::Column)
        else {
            return;
        };
        let Some(&origin) = c.points.first() else {
            return;
        };
        *self.column_drag_spiders.borrow_mut() = Some(DragSpiders {
            column,
            origin,
            groups: self.column_spiders(),
            static_geometry: None,
        });
    }
    pub(super) fn end_column_drag_spiders(&self) {
        if self.column_drag_spiders.borrow_mut().take().is_some() {
            self.column_spider_cache.borrow_mut().take();
        }
    }
    fn paint_column_drag_spiders(
        &self,
        builder: &mut spatial_depth::Builder,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
        painter: &egui::Painter,
        ink: Color32,
    ) -> bool {
        let Some(drag) = self
            .drag
            .as_ref()
            .filter(|d| d.original.kind == Kind::Column)
        else {
            self.end_column_drag_spiders();
            return false;
        };
        let mut cache = self.column_drag_spiders.borrow_mut();
        let Some(cache) = cache.as_mut().filter(|c| c.column == drag.id) else {
            return false;
        };
        if !self.drawing_visibility.rigid_bodies {
            return true;
        }
        let Some(current) = self
            .contours
            .iter()
            .find(|c| c.id == drag.id)
            .and_then(|c| c.points.first())
        else {
            return false;
        };
        let near = projected
            .iter()
            .map(|p| p.1)
            .fold(f64::NEG_INFINITY, f64::max);
        let far = projected.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let mut key = vec![
            near.to_bits(),
            far.to_bits(),
            self.view_visibility.revision as u64,
            u32::from_le_bytes(ink.to_array()) as u64,
        ];
        key.extend(
            [rect.left(), rect.top(), rect.width(), rect.height()].map(|v| v.to_bits() as u64),
        );
        for p in [
            [0., 0., 0.],
            [1000., 0., 0.],
            [0., 1000., 0.],
            [0., 0., 1000.],
        ] {
            let (p, z) = project(p);
            key.extend([p.x.to_bits() as u64, p.y.to_bits() as u64, z.to_bits()]);
        }
        let static_vertices = if let Some((_, vertices)) =
            cache.static_geometry.as_ref().filter(|(k, _)| *k == key)
        {
            vertices.clone()
        } else {
            let mut fixed = spatial_depth::Builder::new(rect, projected);
            for group in cache.groups.iter().filter(|g| g.column != drag.id) {
                if self
                    .view_contour(group.column)
                    .is_some_and(|c| !self.object_hidden(c))
                {
                    spider_lines(&mut fixed, group, project, ink, [0., 0.], true);
                }
            }
            let vertices = std::sync::Arc::new(fixed.vertices);
            cache.static_geometry = Some((key, vertices.clone()));
            vertices
        };
        spatial_depth::paint_layer(
            painter,
            rect,
            static_vertices,
            spatial_depth::Layer::ColumnsStatic,
        );
        let delta = [current[0] - cache.origin[0], current[1] - cache.origin[1]];
        for group in cache.groups.iter().filter(|g| g.column == drag.id) {
            let color = if self.is_selected(drag.id) {
                Color32::YELLOW
            } else {
                ink
            };
            spider_lines(builder, group, project, color, delta, false);
        }
        true
    }
    fn column_mesh_sections(&self) -> impl Iterator<Item = (u64, f64, f64)> + '_ {
        self.support_height
            .columns
            .iter()
            .map(|(&id, section)| {
                if self.support_height.rigid_columns {
                    (id, section.width_mm, section.material.thickness_mm)
                } else {
                    (id, 0., 0.)
                }
            })
            .chain(
                self.contours
                    .iter()
                    .filter(|c| c.kind == Kind::Support && c.placement.wall_rigid_zones)
                    .map(|c| {
                        (
                            c.id,
                            self.support_height
                                .materials
                                .get(&c.id)
                                .copied()
                                .unwrap_or_default()
                                .thickness_mm,
                            -1.,
                        )
                    }),
            )
    }

    pub(super) fn column_signature(&self) -> MeshSections {
        MeshSections {
            rigid: self.support_height.rigid_columns,
            sections: self.column_mesh_sections().collect(),
        }
    }

    pub(super) fn column_signature_current(&self) -> bool {
        let built = &self.mesh_column_signature;
        (built.sections.is_empty() || built.rigid == self.support_height.rigid_columns)
            && built
                .sections
                .iter()
                .copied()
                .eq(self.column_mesh_sections())
    }

    pub(super) fn column_spiders(&self) -> std::sync::Arc<Vec<ColumnSpider>> {
        use rstar::{RTree, AABB};
        if !self.drawing_visibility.rigid_bodies {
            return Default::default();
        }
        let layout = self.building_layout();
        let (revision, joints) = if self.support_height.rigid_columns {
            self.column_joint_cache.borrow_mut().refresh(
                &self.contours,
                &self.support_height.columns,
                layout.as_ref(),
            )
        } else {
            (0, std::sync::Arc::new(vec![]))
        };
        let scene = self
            .fe_mesh
            .as_ref()
            .and_then(|_| self.spatial.cache.as_ref())
            .filter(|s| s.3)
            .map(|s| &s.4);
        let (walls, wall_joints) = self.wall_joint_cache.borrow_mut().refresh(
            &self.contours,
            &self.support_height,
            layout.as_ref(),
            scene,
            self.mesh_size,
        );
        let visible_columns = self
            .contours
            .iter()
            .filter(|c| {
                (c.kind == Kind::Column && self.support_height.rigid_columns
                    || c.kind == Kind::Support && c.placement.wall_rigid_zones)
                    && !self.object_hidden(c)
            })
            .map(|c| c.id)
            .collect::<Vec<_>>();
        let key = SpiderKey {
            joints: revision,
            walls,
            mesh_generation: self.mesh_generation,
            mesh: self.fe_mesh.is_some(),
            building: self.building.enabled,
            active: self.building.active,
            spatial: self.spatial.enabled,
            active_only: self.active_floor_only(),
            hidden_floors: self.building.hidden_floors.iter().copied().collect(),
            visible_columns,
        };
        if let Some(old) = &*self.column_spider_cache.borrow() {
            if old.key == key {
                return old.groups.clone();
            }
        }
        let visible = key
            .visible_columns
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        let mut nodes_by_z = BTreeMap::<i64, Vec<Point>>::new();
        if let Some(mesh) = &self.fe_mesh {
            for (i, n) in mesh.nodes.iter().enumerate() {
                nodes_by_z
                    .entry((mesh.node_z(i) * 1e6).round() as i64)
                    .or_default()
                    .push(n.xy);
            }
        }
        let node_index = nodes_by_z
            .into_iter()
            .map(|(z, p)| (z, RTree::bulk_load(p)))
            .collect::<BTreeMap<_, _>>();
        let groups = joints
            .iter()
            .chain(wall_joints.iter())
            .filter(|j| {
                (!self.building.enabled
                    || ((!self.active_floor_only() && self.spatial.enabled)
                        || j.floor == self.building.active)
                        && self.building.floor_visible(j.floor))
            })
            .flat_map(|j| {
                j.footprints
                    .iter()
                    .filter(|f| visible.contains(&f.column))
                    .map(move |f| (j, f))
            })
            .map(|(j, footprint)| {
                let nodes = if self.fe_mesh.is_some() {
                    node_index
                        .get(&((j.z * 1e6).round() as i64))
                        .into_iter()
                        .flat_map(|index| {
                            index.locate_in_envelope_intersecting(&AABB::from_corners(
                                [footprint.bounds[0] - 1e-6, footprint.bounds[1] - 1e-6],
                                [footprint.bounds[2] + 1e-6, footprint.bounds[3] + 1e-6],
                            ))
                        })
                        .filter(|&&p| crate::plan_trace::columns::footprint_contains(footprint, p))
                        .copied()
                        .collect()
                } else {
                    footprint.outline.clone()
                };
                ColumnSpider {
                    column: footprint.column,
                    master: footprint.master,
                    outline: footprint.outline.clone(),
                    nodes,
                    z: j.z,
                }
            })
            .collect::<Vec<_>>();
        let groups = std::sync::Arc::new(groups);
        *self.column_spider_cache.borrow_mut() = Some(SpiderCache {
            key,
            groups: groups.clone(),
        });
        groups
    }
    pub(super) fn paint_columns(&self, painter: &egui::Painter, rect: Rect) {
        let start = self.draw_order.start(painter);
        for c in self.contours.iter().filter(|c| {
            self.drawing_visibility.columns && c.kind == Kind::Column && self.contour_visible(c)
        }) {
            if let Some(&p) = c.points.first() {
                let at = self.camera.screen(p, rect);
                let ink = if self.is_selected(c.id) {
                    Color32::YELLOW
                } else {
                    self.object_ink(c.id, c.kind)
                };
                painter.rect_filled(Rect::from_center_size(at, egui::vec2(9., 9.)), 0., ink);
            }
        }
        let ink = self.drawing_visibility.rigid_color;
        let ink = Color32::from_rgb(ink[0], ink[1], ink[2]);
        for group in self.column_spiders().iter() {
            let ink = if self.is_selected(group.column) {
                Color32::YELLOW
            } else {
                ink
            };
            draw_path(
                painter,
                &group.outline,
                true,
                self.camera,
                rect,
                Stroke::new(1_f32, ink),
            );
            for &p in &group.nodes {
                draw_path(
                    painter,
                    &[group.master, p],
                    false,
                    self.camera,
                    rect,
                    Stroke::new(1_f32, ink),
                );
            }
        }
        self.draw_order.finish(painter, 19, start);
    }
    pub(super) fn column_world(
        &self,
        center: [f64; 3],
        extent: f64,
        lengths: &BTreeMap<u64, Vec<(f64, f64, Color32, Option<[Point; 2]>)>>,
        out: &mut Vec<spatial_depth::Vertex>,
    ) {
        if !self.drawing_visibility.columns || !self.drawing_visibility.support_extents {
            return;
        }
        for c in self
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Column && self.contour_visible(c))
        {
            let (Some(&p), Some(section)) =
                (c.points.first(), self.support_height.columns.get(&c.id))
            else {
                continue;
            };
            let q = crate::plan_trace::columns::section_corners(c, section);
            let z = self.source_heights(c);
            let lo = z[0];
            let hi = *z.last().unwrap();
            let ink = if self.is_selected(c.id) {
                Color32::YELLOW
            } else {
                self.object_ink(c.id, c.kind)
            };
            let fallback = [(lo, hi, ink, None)];
            let spans = lengths
                .get(&c.id)
                .map_or(fallback.as_slice(), Vec::as_slice);
            for &(lo, hi, color, _) in spans {
                let vertex = |p| spatial_world::vertex(p, color, center, extent);
                for i in 0..4 {
                    let a = q[i];
                    let b = q[(i + 1) % 4];
                    let face = [
                        [a[0], a[1], lo],
                        [b[0], b[1], lo],
                        [b[0], b[1], hi],
                        [a[0], a[1], hi],
                    ];
                    for ids in [[0, 1, 2], [0, 2, 3]] {
                        out.extend(ids.map(|i| vertex(face[i])));
                    }
                }
                for z in [lo, hi] {
                    for ids in [[0, 1, 2], [0, 2, 3]] {
                        out.extend(ids.map(|i| vertex([q[i][0], q[i][1], z])));
                    }
                }
            }
        }
    }
    pub(super) fn column_overlay(
        &self,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
        painter: &egui::Painter,
    ) {
        let mut b = spatial_depth::Builder::new(rect, projected);
        let color = self.drawing_visibility.rigid_color;
        let ink = Color32::from_rgb(color[0], color[1], color[2]);
        if !self.paint_column_drag_spiders(&mut b, rect, project, projected, painter, ink) {
            for group in self.column_spiders().iter() {
                let color = if self.is_selected(group.column) {
                    Color32::YELLOW
                } else {
                    ink
                };
                spider_lines(&mut b, group, project, color, [0., 0.], true);
            }
        }
        // Transform tools bypass spatial_edit, but still need the same visible
        // corner handles when choosing a base point or a destination.
        if self.clipboard_op.is_some() || self.scaling_op.is_some() {
            for (id, z, outline) in self.column_rigid_outlines() {
                if !self.is_selected(id) {
                    continue;
                }
                for p in outline {
                    let q = project([p[0], p[1], z]);
                    let square = [[-4., -4.], [4., -4.], [4., 4.], [-4., 4.]];
                    for i in 0..4 {
                        let a = square[i];
                        let c = square[(i + 1) % 4];
                        b.line(
                            [
                                (q.0 + egui::vec2(a[0], a[1]), q.1),
                                (q.0 + egui::vec2(c[0], c[1]), q.1),
                            ],
                            1.5,
                            Color32::YELLOW,
                        );
                    }
                }
            }
        }
        // Without a mesh, the cached world ribbons already contain the axes.
        for c in self
            .contours
            .iter()
            .filter(|c| self.fe_mesh.is_some() && c.kind == Kind::Column && self.contour_visible(c))
        {
            let Some(&p) = c.points.first() else {
                continue;
            };
            let heights = self.source_heights(c);
            let lo = heights[0];
            let hi = *heights.last().unwrap();
            let has_force_result = self.show_results
                && self.punching_view.is_none()
                && (17..=22).contains(&self.result_field)
                && self
                    .selected_result()
                    .and_then(|r| r.shell.as_ref())
                    .is_some_and(|s| s.beam_forces.iter().any(|beam| beam.id == c.id));
            if self.drawing_visibility.columns
                && !self.drawing_visibility.support_extents
                && !has_force_result
            {
                let axis = [project([p[0], p[1], lo]), project([p[0], p[1], hi])];
                if self.drawing_visibility.structure_edges {
                    b.line(axis, 5., super::spatial_world::STRUCTURE_EDGE_INK);
                }
                b.line(axis, 3., self.object_ink(c.id, Kind::Column));
            }
        }
        if self.drawing_visibility.columns
            && self.drawing_visibility.support_extents
            && !self.drawing_visibility.structure_edges
        {
            for c in self
                .contours
                .iter()
                .filter(|c| c.kind == Kind::Column && self.contour_visible(c))
            {
                let ink = self.object_ink(c.id, Kind::Column);
                let (Some(&p), Some(section)) =
                    (c.points.first(), self.support_height.columns.get(&c.id))
                else {
                    continue;
                };
                let q = crate::plan_trace::columns::section_corners(c, section);
                for z in self.source_heights(c) {
                    for i in 0..4 {
                        let a = project([q[i][0], q[i][1], z]);
                        let c = project([q[(i + 1) % 4][0], q[(i + 1) % 4][1], z]);
                        let len = a.0.distance(c.0);
                        let mut x = 0.;
                        while x < len {
                            let at = |d: f32| {
                                (
                                    a.0 + (c.0 - a.0) * (d / len),
                                    a.1 + (c.1 - a.1) * (d / len) as f64,
                                )
                            };
                            b.line([at(x), at((x + 6.).min(len))], 1., ink);
                            x += 10.;
                        }
                    }
                }
            }
        }
        spatial_depth::paint_layer(
            painter,
            rect,
            std::sync::Arc::new(b.vertices),
            spatial_depth::Layer::Columns,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rigid_only_column_perimeters_snap_and_respect_visibility() {
        let mut app = App::default();
        app.begin(Kind::Column);
        app.sketch_click([2000., 2000.], false);
        app.cancel();
        app.sync_stiffness_sources();
        app.support_height.rigid_columns = true;
        app.drawing_visibility.support_extents = false;
        app.drawing_visibility.columns = false;
        app.snap_settings.grid_nodes = false;
        app.camera.zoom = 1.;
        let outlines = app.column_rigid_outlines();
        let (id, z, path) = &outlines[0];
        let corner = path[0];
        assert!(app.hit_contour(&app.contours[0], corner, 1.));
        assert_eq!(app.snap(corner, None).unwrap().point, corner);
        assert!(app.snap(corner, Some(*id)).is_none());
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.));
        let project = |[x, y, z]: [f64; 3]| (egui::pos2(x as f32 * 0.1, y as f32 * 0.1), z);
        let world = [corner[0], corner[1], *z];
        assert!(app
            .spatial_vertex_snap(project(world).0, &project, &[], rect, None)
            .is_some());
        app.view_visibility.contours.insert(*id);
        assert!(app.column_rigid_outlines().is_empty());
        assert!(app
            .spatial_vertex_snap(project(world).0, &project, &[], rect, None)
            .is_none());
        app.view_visibility.contours.clear();
        app.drawing_visibility.rigid_bodies = false;
        assert!(app.column_rigid_outlines().is_empty());
        assert!(app.snap(corner, None).is_none());
    }
    #[test]
    fn column_drag_reuses_static_spiders_without_contact_search_until_release() {
        let mut app = App::default();
        for i in 0..100 {
            app.begin(Kind::Column);
            app.sketch_click([(i % 10) as f64 * 1000., (i / 10) as f64 * 1000.], false);
            app.cancel();
        }
        app.sync_stiffness_sources();
        app.support_height.rigid_columns = true;
        app.drawing_visibility.structure_edges = true;
        let original = app.contours[0].clone();
        app.begin_column_drag_spiders(original.id);
        let before = app.column_joint_cache.borrow().rebuild_counts();
        app.drag = Some(VertexDrag {
            id: original.id,
            vertex: None,
            edge: None,
            anchor: original.points[0],
            original: original.clone(),
            before: app.contours.clone(),
        });
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.));
        let project = |[x, y, z]: [f64; 3]| {
            (
                egui::pos2(100. + x as f32 * 0.03, 100. + y as f32 * 0.03),
                z,
            )
        };
        let points = [(Pos2::ZERO, -3000.), (Pos2::ZERO, 3000.)];
        let mut old_vertices = None;
        let start = std::time::Instant::now();
        for i in 0..40 {
            app.contours[0].points[0] = [i as f64 * 5., i as f64 * 2.];
            let outlines = app.column_rigid_outlines();
            assert!(!outlines.is_empty());
            assert_eq!(app.column_joint_cache.borrow().rebuild_counts(), before);
            let _ = crate::plan_trace::headless::pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ctx| {
                    let painter = ctx.layer_painter(egui::LayerId::background());
                    app.column_overlay(rect, &project, &points, &painter);
                },
            );
            let cache = app.column_drag_spiders.borrow();
            let vertices = &cache.as_ref().unwrap().static_geometry.as_ref().unwrap().1;
            assert!(!vertices.is_empty());
            if let Some(old) = old_vertices.as_ref() {
                assert!(std::sync::Arc::ptr_eq(old, vertices));
            }
            old_vertices = Some(vertices.clone());
            assert_eq!(app.column_joint_cache.borrow().rebuild_counts(), before);
        }
        eprintln!("100 columns / 40 preview frames: {:?}; no contact rebuilds, static GPU vertices reused",start.elapsed());
        app.drag = None;
        app.end_column_drag_spiders();
        let after = app.column_spiders();
        assert_eq!(after.len(), 100);
        assert_eq!(after[0].master, app.contours[0].points[0]);
        assert_eq!(
            app.column_joint_cache.borrow().rebuild_counts(),
            (before.0, before.1 + 1)
        );
    }
    #[test]
    fn eccentric_different_sections_draw_two_spiders_and_hide_by_owner() {
        let mut app = App::default();
        for p in [[0., 0.], [100., 50.]] {
            app.begin(Kind::Column);
            app.sketch_click(p, false);
            app.cancel();
        }
        app.sync_stiffness_sources();
        let ids = app.contours.iter().map(|c| c.id).collect::<Vec<_>>();
        app.contours[1].column_angle = 0.3;
        let upper = app.support_height.columns.get_mut(&ids[1]).unwrap();
        upper.width_mm = 400.;
        upper.material.thickness_mm = 300.;
        app.support_height.rigid_columns = true;
        let groups = app.column_spiders();
        assert_eq!(groups.len(), 2);
        for c in &app.contours {
            let expected =
                crate::plan_trace::columns::section_corners(c, &app.support_height.columns[&c.id]);
            let group = groups.iter().find(|g| g.master == c.points[0]).unwrap();
            assert_eq!(group.outline, expected.to_vec());
            assert_eq!(group.nodes, expected.to_vec());
        }
        app.view_visibility.contours.insert(ids[0]);
        let shown = app.column_spiders();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].master, [100., 50.]);
    }
    #[test]
    fn column_spider_keeps_perimeter_without_mesh_contact_nodes_and_reuses_geometry() {
        let mut app = App::default();
        app.begin(Kind::Column);
        app.sketch_click([1000., 1000.], false);
        app.sync_stiffness_sources();
        app.support_height.rigid_columns = true;
        app.fe_mesh = Some(crate::plan_trace::meshing::Mesh {
            building: None,
            nodes: vec![crate::plan_trace::meshing::Node {
                id: 1,
                xy: [0., 0.],
            }],
            quads: vec![],
            constrained_nodes: Default::default(),
            constrained_edges: Default::default(),
            elements: vec![],
            edges: vec![],
            support_boundary: Default::default(),
        });
        let first = app.column_spiders();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].outline.len(), 4);
        assert!(first[0].nodes.is_empty());
        let id = app.contours[0].id;
        app.support_height
            .columns
            .get_mut(&id)
            .unwrap()
            .material
            .e_mpa *= 2.;
        let same = app.column_spiders();
        assert!(std::sync::Arc::ptr_eq(&first, &same));
    }
    #[test]
    fn column_spider_refreshes_hole_contacts_without_a_mesh_change() {
        let mut app = App::default();
        app.begin(Kind::Column);
        app.sketch_click([1000., 1000.], false);
        app.sync_stiffness_sources();
        app.support_height.rigid_columns = true;
        app.building.enabled = true;
        let mut slab = app.contours[0].clone();
        slab.id = 100;
        slab.kind = Kind::Slab;
        slab.points = vec![[0., 0.], [4000., 0.], [4000., 4000.], [0., 4000.]];
        let mut hole = slab.clone();
        hole.id = 101;
        hole.kind = Kind::Hole;
        hole.parent = Some(100);
        hole.points = vec![
            [2500., 2500.],
            [3500., 2500.],
            [3500., 3500.],
            [2500., 3500.],
        ];
        app.contours.extend([slab, hole]);
        let first = app.column_spiders();
        assert_eq!(first.len(), 1);
        for p in &mut app.contours.last_mut().unwrap().points {
            p[0] -= 2000.;
            p[1] -= 2000.;
        }
        assert!(app.column_spiders().is_empty());
    }
    #[test]
    fn column_tool_defaults_selection_and_locks() {
        let mut app = App::default();
        app.begin(Kind::Column);
        app.sketch_click([1000., 2000.], false);
        assert_eq!(app.contours.len(), 1);
        assert_eq!(app.contours[0].kind, Kind::Column);
        assert_eq!(app.contours[0].points, vec![[1000., 2000.]]);
        app.sync_stiffness_sources();
        let section = &app.support_height.columns[&app.contours[0].id];
        assert_eq!(section.width_mm, 250.);
        assert_eq!(section.material.thickness_mm, 750.);
        let c = app.contours[0].clone();
        assert!(app.selectable(&c));
        app.columns_selectable = false;
        assert!(!app.selectable(&c));
        app.columns_selectable = true;
        app.set_contour_lock(true);
        assert!(app.is_kind_locked(Kind::Column));
        app.set_contour_lock(false);
        assert!(!app.is_kind_locked(Kind::Column));
        app.stiffnesses.validate(&app.contours).unwrap();
    }
}
