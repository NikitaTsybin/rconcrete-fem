//! Cached intersection of spaces with the nearest overlying slab material.
use super::*;
use mini_fem::geo::{Area, BooleanOps, BoundingRect, LineString, MultiPolygon, Polygon};
#[derive(Clone)]
pub(super) struct Part {
    pub polygon: Polygon<f64>,
    pub bottom: f64,
    pub top: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> App {
        let mut app = App::new_project();
        app.building.enabled = true;
        let mut room:Contour=serde_json::from_value(serde_json::json!({"id":1,"kind":"Space","points":[[0.,0.],[6000.,0.],[6000.,4000.],[0.,4000.]],"curves":[],"parent":null,"support_open":false,"load":null,"refinement":null})).unwrap();
        let mut roof = room.clone();
        roof.id = 2;
        roof.kind = Kind::Slab;
        roof.placement.slab.offset_mm = 3000.;
        room.name = "Объём".into();
        app.contours = vec![room, roof];
        app.next_id = 3;
        app.sync_building_objects();
        app.sync_stiffness_sources();
        app
    }
    #[test]
    fn volume_reaches_actual_slab_top_is_transparent_and_reuses_geometry_during_camera_motion() {
        let mut app = fixture();
        assert!((app.space_volume(1).unwrap() - 74.4).abs() < 1e-8);
        let pointer = app.spaces.cache.borrow().as_ref().unwrap().parts[&1].as_ptr();
        app.spatial.fit_view();
        assert_eq!(app.space_volume(1), Some(74.4));
        assert_eq!(
            pointer,
            app.spaces.cache.borrow().as_ref().unwrap().parts[&1].as_ptr()
        );
        let mut faces = vec![];
        app.space_volume_faces([0.; 3], 1., &mut faces);
        assert!(!faces.is_empty());
        assert!(faces.iter().all(|v| (v.color[3] - 0.7).abs() < 0.01));
        assert_eq!(
            faces.iter().map(|v| v.position[2]).fold(0_f32, f32::max),
            3100.
        );
        app.drawing_visibility.space_transparency = 1.;
        faces.clear();
        app.space_volume_faces([0.; 3], 1., &mut faces);
        assert!(faces.is_empty());
        app.contours[1].placement.slab.offset_mm = 0.;
        assert_eq!(app.space_volume(1), None);
    }
    #[test]
    fn manual_space_elevations_control_volume_and_side_face_picking() {
        let mut app = fixture();
        app.contours[0].placement.slab.offset_mm = 250.;
        app.contours[0].placement.space_top = Some(model::LevelRef {
            anchor: model::LevelAnchor::Bottom,
            offset_mm: 1250.,
        });
        assert_eq!(app.space_volume(1), Some(24.));
        let side = |[x, y, z]: [f64; 3]| (egui::pos2(x as f32, -z as f32), y);
        let at = egui::pos2(3000., -750.);
        assert_eq!(app.space_volume_hits(at, &side, None), vec![(1, 4000.)]);
        assert!(app
            .space_volume_hits(egui::pos2(3000., -1500.), &side, None)
            .is_empty());
        assert!(app.hit_contour(&app.contours[0], [3000., 2000.], 1.));
        app.drawing_visibility.spaces = false;
        assert!(app.space_volume_hits(at, &side, None).is_empty());
        assert!(!app.hit_contour(&app.contours[0], [3000., 2000.], 1.));
    }
    #[test]
    fn roof_holes_find_the_next_slab_without_internal_curtains_in_the_volume() {
        let mut app = fixture();
        let mut upper = app.contours[1].clone();
        upper.id = 3;
        upper.placement.slab.offset_mm = 6000.;
        app.contours.push(upper);
        let mut hole = app.contours[1].clone();
        hole.id = 4;
        hole.kind = Kind::Hole;
        hole.parent = Some(2);
        hole.points = vec![
            [1000., 1000.],
            [2000., 1000.],
            [2000., 2000.],
            [1000., 2000.],
        ];
        app.contours.push(hole);
        app.sync_building_objects();
        assert!((app.space_volume(1).unwrap() - 77.4).abs() < 1e-8);
        let cache = app.spaces.cache.borrow();
        let cache = cache.as_ref().unwrap();
        for t in &cache.shells[&1] {
            let lo = t.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
            let hi = t.iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max);
            if lo < 3100. - 1e-6 && hi > lo + 1e-6 {
                assert!(t
                    .iter()
                    .all(|p| p[0] == 0. || p[0] == 6000. || p[1] == 0. || p[1] == 4000.));
            }
        }
    }
}
pub(super) struct Cache {
    inputs: Vec<Contour>,
    building: building::Building,
    revision: u64,
    pub parts: BTreeMap<u64, Vec<Part>>,
    shells: BTreeMap<u64, Vec<[[f64; 3]; 3]>>,
}
fn relevant(c: &&Contour) -> bool {
    matches!(c.kind, Kind::Space | Kind::Slab | Kind::Hole)
}
fn polygon(p: &[Point]) -> Polygon<f64> {
    Polygon::new(LineString::from(p.to_vec()), vec![])
}
fn shell(parts: &[Part]) -> Vec<[[f64; 3]; 3]> {
    if parts.is_empty() {
        return vec![];
    }
    let union = |height: f64| {
        parts
            .iter()
            .filter(|p| p.top >= height - 1e-5)
            .fold(MultiPolygon(vec![]), |shape, p| shape.union(&p.polygon))
    };
    let bottom = parts[0].bottom;
    let mut out = vec![];
    for p in union(bottom).0 {
        for t in model::polygon_triangles(&p) {
            out.push(t.map(|p| [p[0], p[1], bottom]));
        }
    }
    for p in parts {
        for t in model::polygon_triangles(&p.polygon) {
            out.push(t.map(|v| [v[0], v[1], p.top]));
        }
    }
    let mut levels = parts.iter().map(|p| p.top).collect::<Vec<_>>();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    let mut lo = bottom;
    for hi in levels {
        for p in union(hi).0 {
            for ring in std::iter::once(p.exterior()).chain(p.interiors()) {
                for edge in ring.0.windows(2) {
                    let [a, b] = [edge[0], edge[1]];
                    let q = [
                        [a.x, a.y, lo],
                        [b.x, b.y, lo],
                        [b.x, b.y, hi],
                        [a.x, a.y, hi],
                    ];
                    out.extend([[q[0], q[1], q[2]], [q[0], q[2], q[3]]]);
                }
            }
        }
        lo = hi;
    }
    out
}
impl App {
    fn space_parts_cache(&self) -> std::cell::Ref<'_, Option<Cache>> {
        if !self.contours.iter().any(|c| c.kind == Kind::Space) {
            *self.spaces.cache.borrow_mut() = None;
            return self.spaces.cache.borrow();
        }
        let valid = self.spaces.cache.borrow().as_ref().is_some_and(|c| {
            c.building == self.building
                && c.revision == self.stiffness_sources.revision
                && c.inputs.iter().eq(self.contours.iter().filter(relevant))
        });
        if !valid {
            let mut holes: BTreeMap<u64, Vec<&Contour>> = BTreeMap::new();
            for h in self.contours.iter().filter(|h| h.active_hole()) {
                if let Some(parent) = h.parent {
                    holes.entry(parent).or_default().push(h);
                }
            }
            let mut slabs = self
                .contours
                .iter()
                .filter(|c| c.kind == Kind::Slab && model::valid(&c.points).is_ok())
                .map(|c| {
                    let z = self.source_heights(c)[0] + c.placement.slab_rigid_z_mm;
                    let thickness = self.stiffnesses.resolved_entry(c.id).map_or_else(
                        || self.materials.get(&c.id).map_or(200., |m| m.thickness_mm),
                        |e| e.material.thickness_mm,
                    );
                    let mut shape = MultiPolygon(vec![polygon(&c.points)]);
                    for h in holes.get(&c.id).into_iter().flatten() {
                        shape = shape.difference(&polygon(&h.points));
                    }
                    (z, z + thickness / 2., c.id, shape)
                })
                .collect::<Vec<_>>();
            slabs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
            let index = rstar::RTree::bulk_load(
                slabs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| {
                        s.3.bounding_rect().map(|b| {
                            rstar::primitives::GeomWithData::new(
                                rstar::primitives::Rectangle::from_aabb(rstar::AABB::from_corners(
                                    [b.min().x, b.min().y],
                                    [b.max().x, b.max().y],
                                )),
                                i,
                            )
                        })
                    })
                    .collect(),
            );
            let mut parts: BTreeMap<u64, Vec<Part>> = BTreeMap::new();
            for c in self
                .contours
                .iter()
                .filter(|c| c.kind == Kind::Space && model::valid(&c.points).is_ok())
            {
                let bottom = self.source_heights(c)[0];
                if let Some(level) = c.placement.space_top {
                    let top = level.z(self.space_floor_extent(c.id));
                    if top > bottom + 1e-5 {
                        parts.insert(
                            c.id,
                            vec![Part {
                                polygon: polygon(&c.points),
                                bottom,
                                top,
                            }],
                        );
                    }
                    continue;
                }
                let mut remaining = MultiPolygon(vec![polygon(&c.points)]);
                let mut groups: Vec<(f64, MultiPolygon<f64>)> = vec![];
                let Some(bounds) = remaining.bounding_rect() else {
                    continue;
                };
                let mut candidates = index
                    .locate_in_envelope_intersecting(&rstar::AABB::from_corners(
                        [bounds.min().x, bounds.min().y],
                        [bounds.max().x, bounds.max().y],
                    ))
                    .map(|entry| entry.data)
                    .filter(|&i| slabs[i].0 > bottom + 0.1 && slabs[i].1 > bottom + 0.1)
                    .collect::<Vec<_>>();
                candidates.sort_unstable();
                for i in candidates {
                    let (_, top, _, shape) = &slabs[i];
                    let intersection = remaining.intersection(shape);
                    if intersection.unsigned_area() > 1e-6 {
                        if let Some((_, group)) =
                            groups.iter_mut().find(|(z, _)| (*z - *top).abs() < 1e-5)
                        {
                            *group = group.union(&intersection);
                        } else {
                            groups.push((*top, intersection));
                        }
                        remaining = remaining.difference(shape);
                    }
                    if remaining.unsigned_area() < 1e-6 {
                        break;
                    }
                }
                parts.insert(
                    c.id,
                    groups
                        .into_iter()
                        .flat_map(|(top, p)| {
                            p.0.into_iter().map(move |polygon| Part {
                                polygon,
                                bottom,
                                top,
                            })
                        })
                        .collect(),
                );
            }
            let shells = parts.iter().map(|(&id, p)| (id, shell(p))).collect();
            *self.spaces.cache.borrow_mut() = Some(Cache {
                inputs: self.contours.iter().filter(relevant).cloned().collect(),
                building: self.building.clone(),
                revision: self.stiffness_sources.revision,
                parts,
                shells,
            });
        }
        self.spaces.cache.borrow()
    }
    pub(in super::super) fn space_floor_extent(&self, id: u64) -> [f64; 2] {
        if self.building.enabled {
            self.building.extent(self.building.owner(id))
        } else {
            [0., self.building.floors[0].height_mm]
        }
    }

    pub(in super::super) fn space_volume_hits(
        &self,
        at: Pos2,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        occlusion: Option<&spatial_results::Occlusion>,
    ) -> Vec<(u64, f64)> {
        if !self.drawing_visibility.spaces || self.drawing_visibility.space_transparency >= 0.9999 {
            return vec![];
        }
        let cache = self.space_parts_cache();
        let Some(cache) = cache.as_ref() else {
            return vec![];
        };
        self.contours
            .iter()
            .filter(|c| c.kind == Kind::Space && self.selectable(c))
            .filter_map(|c| {
                let depth = cache
                    .shells
                    .get(&c.id)?
                    .iter()
                    .filter_map(|&triangle| {
                        let (weights, depth) =
                            spatial_results::pick_triangle(at, triangle.map(project))?;
                        let point = std::array::from_fn(|axis| {
                            (0..3).map(|i| weights[i] * triangle[i][axis]).sum()
                        });
                        (self.sections.contains(point)
                            && occlusion.is_none_or(|o| o.visible(at, depth)))
                        .then_some(depth)
                    })
                    .max_by(f64::total_cmp)?;
                Some((c.id, depth))
            })
            .collect()
    }
    pub(in super::super) fn space_volume_faces(
        &self,
        center: [f64; 3],
        extent: f64,
        out: &mut Vec<spatial_depth::Vertex>,
    ) {
        if !self.drawing_visibility.spaces {
            return;
        }
        let alpha = 1. - self.drawing_visibility.space_transparency;
        if alpha <= 0.0001 {
            return;
        }
        let cache = self.space_parts_cache();
        let Some(cache) = cache.as_ref() else {
            return;
        };
        for c in self
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Space && self.contour_visible(c))
        {
            let color = self.source_ink(c).gamma_multiply(alpha);
            for triangle in cache.shells.get(&c.id).into_iter().flatten() {
                out.extend(triangle.map(|p| spatial_world::vertex(p, color, center, extent)));
            }
        }
    }
    pub(in super::super) fn space_volume(&self, id: u64) -> Option<f64> {
        self.space_parts_cache()
            .as_ref()?
            .parts
            .get(&id)
            .filter(|p| !p.is_empty())
            .map(|parts| {
                parts
                    .iter()
                    .map(|p| p.polygon.unsigned_area() * (p.top - p.bottom) / 1e9)
                    .sum()
            })
    }
    pub(in super::super) fn space_volume_bounds(&self) -> Vec<[f64; 3]> {
        if !self.drawing_visibility.spaces {
            return vec![];
        }
        let cache = self.space_parts_cache();
        let Some(cache) = cache.as_ref() else {
            return vec![];
        };
        let mut out = vec![];
        for c in self
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Space && self.contour_visible(c))
        {
            let Some(parts) = cache.parts.get(&c.id).filter(|p| !p.is_empty()) else {
                continue;
            };
            let top = parts
                .iter()
                .map(|p| p.top)
                .fold(f64::NEG_INFINITY, f64::max);
            let mut lo = [f64::INFINITY; 2];
            let mut hi = [f64::NEG_INFINITY; 2];
            for p in &c.points {
                for a in 0..2 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
            }
            for x in [lo[0], hi[0]] {
                for y in [lo[1], hi[1]] {
                    for z in [parts[0].bottom, top] {
                        out.push([x, y, z]);
                    }
                }
            }
        }
        out
    }
}
