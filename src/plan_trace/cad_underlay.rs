//! One retained vector mesh per CAD source/style, independent of camera and placement.
use super::*;
use crate::plan_trace::underlay::{Data, Underlay};
use std::sync::Arc;
#[derive(Default)]
pub(super) struct Cache {
    bounds: BTreeMap<u64, (usize, Option<[f64; 4]>)>,
    meshes: BTreeMap<u64, (Vec<u64>, Arc<Mesh>)>,
    snap_indices: BTreeMap<u64, (usize, snap::Index)>,
}
pub(super) struct Mesh {
    pub center: Point,
    pub extent: f64,
    pub geometry: Arc<spatial_world::Geometry>,
}
impl Cache {
    pub fn clear(&mut self) {
        self.bounds.clear();
        self.meshes.clear();
        self.snap_indices.clear();
    }
    fn bounds(&mut self, u: &Underlay) -> Option<[f64; 4]> {
        let token = match &u.data {
            Data::Dxf(d) => d.paths.as_ptr() as usize,
            Data::Pdf { rgba, .. } => rgba.as_ptr() as usize,
        };
        let entry = self
            .bounds
            .entry(u.id)
            .or_insert_with(|| (token, u.local_bounds()));
        if entry.0 != token {
            *entry = (token, u.local_bounds());
        }
        entry.1
    }
}
impl App {
    pub(super) fn nearby_cad_edges(
        &self,
        u: &Underlay,
        center: Point,
        radius: f64,
        mut visit: impl FnMut([Point; 2]),
    ) {
        let Data::Dxf(drawing) = &u.data else { return };
        let mut cache = self.spatial.cad_underlays.borrow_mut();
        let token = drawing.paths.as_ptr() as usize;
        let entry = cache
            .snap_indices
            .entry(u.id)
            .or_insert_with(|| (token, snap::Index::visible(drawing, |_| true)));
        if entry.0 != token {
            *entry = (token, snap::Index::visible(drawing, |_| true));
        }
        for (path, edge) in entry.1.nearby_path_edges(center, radius) {
            let layer = &drawing.paths[path].layer;
            if self
                .layers
                .get(&format!("#{} · {layer}", u.id))
                .is_none_or(|s| s.visible)
            {
                visit(edge);
            }
        }
    }
    pub(super) fn cached_underlay_bounds(&self, u: &Underlay) -> Option<[f64; 4]> {
        self.spatial.cad_underlays.borrow_mut().bounds(u)
    }
    pub(super) fn cad_underlay_mesh(&self, u: &Underlay) -> Option<Arc<Mesh>> {
        let Data::Dxf(d) = &u.data else {
            return None;
        };
        let mut key = vec![
            d.paths.as_ptr() as u64,
            d.paths.len() as u64,
            d.hatch_lines.as_ptr() as u64,
            d.hatch_lines.len() as u64,
            d.fills.as_ptr() as u64,
            d.fills.len() as u64,
            u.transparency.to_bits() as u64,
        ];
        key.extend(self.drawing_visibility.canvas_background.map(u64::from));
        let prefix = format!("#{} · ", u.id);
        let styles = d
            .layers
            .iter()
            .map(|l| {
                let style = self.layers.get(&format!("{prefix}{}", l.name));
                key.extend([
                    style.is_none_or(|s| s.visible) as u64,
                    style.map_or(1., |s| s.width).to_bits() as u64,
                    style.and_then(|s| s.color).map_or(u64::MAX, |c| {
                        u32::from_be_bytes([0, c[0], c[1], c[2]]) as u64
                    }),
                ]);
                (l.name.as_str(), style)
            })
            .collect::<BTreeMap<_, _>>();
        let mut cache = self.spatial.cad_underlays.borrow_mut();
        if let Some((_, mesh)) = cache.meshes.get(&u.id).filter(|(old, _)| *old == key) {
            return Some(mesh.clone());
        }
        let [x0, y0, x1, y1] = cache.bounds(u)?;
        let center = [(x0 + x1) * 0.5, (y0 + y1) * 0.5];
        let extent = (x1 - x0).max(y1 - y0).max(1.);
        let origin = [center[0], center[1], 0.];
        let ink = |layer: &str, rgb: [u8; 3]| {
            let s = styles.get(layer).copied().flatten();
            s.is_none_or(|s| s.visible).then(|| {
                s.map_or(Color32::from_rgb(rgb[0], rgb[1], rgb[2]), |s| s.ink(rgb))
                    .gamma_multiply(1. - u.transparency)
            })
        };
        let mut faces = Vec::new();
        let mut edges = Vec::new();
        for (triangles, color, layer) in &d.fills {
            if let Some(ink) = ink(
                layer,
                color.rgb_for_background(self.drawing_visibility.canvas_background),
            ) {
                faces.extend(
                    triangles
                        .iter()
                        .flatten()
                        .map(|p| spatial_world::vertex([p[0], p[1], 0.], ink, origin, extent)),
                );
            }
        }
        let mut line = |p: [Point; 2], color, layer: &str| {
            if let Some(ink) = ink(layer, color) {
                let width = styles.get(layer).copied().flatten().map_or(1., |s| s.width);
                if let Some(edge) = spatial_world::ribbon(
                    p.map(|p| [p[0], p[1], 0.]),
                    ink,
                    1.5 * width,
                    origin,
                    extent,
                ) {
                    edges.push(edge);
                }
            }
        };
        for path in &d.paths {
            for (&a, &b) in path
                .points
                .iter()
                .zip(path.points.iter().cycle().skip(1))
                .take(if path.closed {
                    path.points.len()
                } else {
                    path.points.len().saturating_sub(1)
                })
            {
                line(
                    [a, b],
                    path.color
                        .rgb_for_background(self.drawing_visibility.canvas_background),
                    &path.layer,
                );
            }
        }
        for h in &d.hatch_lines {
            line(
                h.points,
                h.color
                    .rgb_for_background(self.drawing_visibility.canvas_background),
                &h.layer,
            );
        }
        let mesh = Arc::new(Mesh {
            center,
            extent,
            geometry: Arc::new(spatial_world::Geometry {
                faces: Arc::new(faces),
                edges: Arc::new(edges),
                direction_labels: vec![],
                slab_cuts: vec![],
            }),
        });
        // Retain one version only. Transform/zoom changes do not add cache entries.
        cache.meshes.insert(u.id, (key, mesh.clone()));
        Some(mesh)
    }
    pub(super) fn cad_underlay_matrix(
        &self,
        u: &Underlay,
        mesh: &Mesh,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        rect: Rect,
        depths: &[(Pos2, f64)],
    ) -> [[f32; 4]; 4] {
        let near = depths.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        let far = depths.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        let span = (near - far).max(1.);
        let frame = self.underlay_frame(u.id);
        let clip = |p: Point| {
            let (q, z) = project(frame.point(u.point(p)));
            [
                2. * f64::from((q.x - rect.left()) / rect.width()) - 1.,
                1. - 2. * f64::from((q.y - rect.top()) / rect.height()),
                (near - z) / span * 0.98 + 0.01,
                1.,
            ]
        };
        let a = clip(mesh.center);
        let x = clip([mesh.center[0] + mesh.extent, mesh.center[1]]);
        let y = clip([mesh.center[0], mesh.center[1] + mesh.extent]);
        [
            std::array::from_fn(|i| (x[i] - a[i]) as f32),
            std::array::from_fn(|i| (y[i] - a[i]) as f32),
            [0.; 4],
            a.map(|v| v as f32),
        ]
    }
}
#[cfg(test)]
#[path = "cad_underlay_tests.rs"]
mod tests;
