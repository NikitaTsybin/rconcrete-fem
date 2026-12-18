//! Placement of existing underlays in a working view's UV plane.
use super::*;
use crate::plan_trace::underlay::{Data as UnderlayData, Underlay};
#[cfg(test)]
#[path = "view_underlays_tests.rs"]
pub(super) mod tests;

impl App {
    pub(super) fn view_underlays_only(&self) -> bool {
        self.selection_ids.is_empty()
            && self.selected.is_none()
            && self.measurements.selected.is_empty()
            && (!self.underlay_selection.is_empty() || self.selected_underlay.is_some())
            && self
                .underlay_selection
                .iter()
                .copied()
                .chain(self.selected_underlay)
                .all(|id| self.underlay_on_active_view(id))
    }
    pub(super) fn underlay_view_frame(&self, id: u64) -> Option<editing_views::Frame> {
        let view = self.building.underlay_views.get(&id)?;
        let mut frame = self
            .editing_views
            .data
            .items
            .iter()
            .find(|v| v.id == *view)?
            .frame();
        let depth = self
            .building
            .underlay_offsets
            .get(&id)
            .copied()
            .unwrap_or(0.);
        for i in 0..3 {
            frame.origin[i] -= frame.n[i] * depth;
        }
        Some(frame)
    }
    pub(super) fn underlay_world(&self, id: u64, point: Point) -> [f64; 3] {
        self.underlay_frame(id).point(point)
    }
    pub(super) fn underlay_frame(&self, id: u64) -> editing_views::Frame {
        self.underlay_view_frame(id)
            .unwrap_or_else(|| editing_views::Frame {
                u: [1., 0., 0.],
                v: [0., 1., 0.],
                n: [0., 0., 1.],
                origin: [0., 0., self.underlay_z(id)],
            })
    }
    pub(super) fn underlay_world_corners(&self, id: u64) -> Option<[[f64; 3]; 4]> {
        self.underlay_corners(id)
            .map(|q| q.map(|p| self.underlay_world(id, p)))
    }
    pub(super) fn underlay_on_active_view(&self, id: u64) -> bool {
        self.editing_views
            .active
            .is_some_and(|v| self.building.underlay_views.get(&id) == Some(&v))
    }
    pub(super) fn underlay_plane_hidden(&self, id: u64) -> bool {
        self.building.underlay_views.get(&id).is_some_and(|view| {
            !self.spatial.enabled || self.editing_views.active.is_some_and(|v| v != *view)
        })
    }
    pub(super) fn underlay_view_nodes(&self, u: &Underlay) -> Vec<[f64; 3]> {
        if !self.show_dxf || !u.visible || u.transparency >= 1. || self.underlay_hidden(u.id) {
            return vec![];
        }
        let mut points = Vec::new();
        match &u.data {
            UnderlayData::Dxf(d) => {
                let visible = |layer: &str| {
                    self.layers
                        .get(&format!("#{} · {}", u.id, layer))
                        .is_none_or(|s| s.visible)
                };
                points.extend(
                    d.nodes
                        .iter()
                        .zip(&d.node_layers)
                        .filter(|(_, l)| visible(l))
                        .map(|(p, _)| u.point(*p)),
                );
            }
            UnderlayData::Pdf { .. } | UnderlayData::Image(_) => {
                points.extend(u.corners().into_iter().flatten());
            }
        }
        let frame = self.underlay_frame(u.id);
        points.into_iter().map(|p| frame.point(p)).collect()
    }
}
