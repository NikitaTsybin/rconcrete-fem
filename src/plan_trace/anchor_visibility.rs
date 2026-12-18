//! Sparse visibility queries for restraint anchors. The GPU depth test clips
//! marker pixels; testing their centers also hides whole markers behind glass.
use super::*;
use std::cell::OnceCell;

pub(in crate::plan_trace::app) struct FaceTree {
    indices: Vec<usize>,
    nodes: Vec<Node>,
}
struct Node {
    bounds: [[f64; 3]; 2],
    range: std::ops::Range<usize>,
    right: usize,
}
impl FaceTree {
    fn build(scene: &shell::Scene, surfaces: &[usize]) -> Self {
        let mut tree = Self {
            indices: surfaces.to_vec(),
            nodes: Vec::new(),
        };
        if !surfaces.is_empty() {
            tree.split(scene, 0..surfaces.len());
        }
        tree
    }
    fn split(&mut self, scene: &shell::Scene, range: std::ops::Range<usize>) -> usize {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for &i in &self.indices[range.clone()] {
            for &n in &scene.surfaces[i].nodes {
                for a in 0..3 {
                    lo[a] = lo[a].min(scene.xyz[n][a]);
                    hi[a] = hi[a].max(scene.xyz[n][a]);
                }
            }
        }
        let id = self.nodes.len();
        self.nodes.push(Node {
            bounds: [lo, hi],
            range: range.clone(),
            right: 0,
        });
        if range.len() > 12 {
            let axis = (0..3)
                .max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b])))
                .unwrap();
            let mid = range.len() / 2;
            let coord = |&i: &usize| scene.xyz[scene.surfaces[i].nodes[0]][axis];
            self.indices[range.clone()]
                .select_nth_unstable_by(mid, |a, b| coord(a).total_cmp(&coord(b)));
            self.split(scene, range.start..range.start + mid);
            let right = self.split(scene, range.start + mid..range.end);
            self.nodes[id].right = right;
        }
        id
    }
}

pub(in crate::plan_trace::app) struct AnchorVisibility<'a> {
    scene: &'a shell::Scene,
    tree: &'a FaceTree,
    projected: Vec<OnceCell<(Rect, f64)>>,
    project: &'a dyn Fn([f64; 3]) -> (Pos2, f64),
    rect: Rect,
    epsilon: f64,
    fill: bool,
}
impl<'a> AnchorVisibility<'a> {
    pub(in crate::plan_trace::app) fn new(
        scene: &'a shell::Scene,
        draw: &'a object_visibility::DrawList,
        project: &'a dyn Fn([f64; 3]) -> (Pos2, f64),
        rect: Rect,
        bounds: spatial_depth::Bounds,
        fill: bool,
    ) -> Self {
        let tree = draw
            .anchor_tree
            .get_or_init(|| FaceTree::build(scene, &draw.surfaces));
        let [far, near] = bounds.samples();
        Self {
            scene,
            tree,
            project,
            rect,
            fill,
            projected: vec![OnceCell::new(); tree.nodes.len()],
            epsilon: (near.1 - far.1).abs().max(1.) * 1e-7,
        }
    }
    pub(in crate::plan_trace::app) fn visible(&self, p: Pos2, depth: f64) -> bool {
        spatial_depth::point_visible(p, depth)
            && (self.tree.nodes.is_empty() || !self.hidden(0, p, depth + self.epsilon))
    }
    fn hidden(&self, index: usize, p: Pos2, threshold: f64) -> bool {
        let node = &self.tree.nodes[index];
        let &(rect, near) = self.projected[index].get_or_init(|| {
            let mut rect = Rect::NOTHING;
            let mut near = f64::NEG_INFINITY;
            for mask in 0usize..8 {
                let corner = std::array::from_fn(|a| node.bounds[(mask >> a) & 1][a]);
                let (at, z) = (self.project)(corner);
                rect.extend_with(at);
                near = near.max(z);
            }
            (rect.intersect(self.rect).expand(0.01), near)
        });
        if near <= threshold || !rect.contains(p) {
            return false;
        }
        if node.right != 0 {
            return self.hidden(index + 1, p, threshold) || self.hidden(node.right, p, threshold);
        }
        for &i in &self.tree.indices[node.range.clone()] {
            let face = &self.scene.surfaces[i];
            if !self.fill && face.support.is_none() {
                continue;
            }
            for j in 1..face.nodes.len() - 1 {
                let t = [face.nodes[0], face.nodes[j], face.nodes[j + 1]]
                    .map(|n| (self.project)(self.scene.xyz[n]));
                if pick_triangle(p, t)
                    .is_some_and(|(_, z)| z > threshold && spatial_depth::point_visible(p, z))
                {
                    return true;
                }
            }
        }
        false
    }
}
