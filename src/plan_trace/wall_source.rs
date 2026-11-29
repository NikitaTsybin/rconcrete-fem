//! Shared source-wall patches, cached independently of columns and camera.
use super::*;
use crate::plan_trace::wall_openings::{self, Patch};
use std::sync::Arc;

pub(super) struct Geometry {
    pub patches: Vec<Patch>,
    pub edges: Vec<[[f64; 3]; 2]>,
}
struct Input {
    source: Contour,
    z: [f64; 2],
}
impl Input {
    fn matches(&self, source: &Contour, z: [f64; 2]) -> bool {
        let previous = &self.source;
        previous.id == source.id
            && previous.kind == source.kind
            && previous.parent == source.parent
            && previous.points == source.points
            && previous.curves == source.curves
            && previous.support_open == source.support_open
            && self.z == z
            && (source.kind != Kind::WallOpening
                || (previous.placement.wall_opening_bottom_mm
                    == source.placement.wall_opening_bottom_mm
                    && previous.placement.wall_opening_height_mm
                        == source.placement.wall_opening_height_mm))
    }
}
#[derive(Default)]
pub(super) struct Cache {
    revision: Option<usize>,
    inputs: Vec<Input>,
    walls: BTreeMap<u64, Result<Arc<Geometry>, String>>,
}
impl Cache {
    fn geometry(&mut self, app: &App, id: u64) -> Result<Arc<Geometry>, String> {
        let relevant = || {
            app.contours
                .iter()
                .filter(|c| matches!(c.kind, Kind::Support | Kind::WallOpening))
        };
        let heights = |c: &Contour| {
            if c.kind == Kind::Support {
                let z = app.source_heights(c);
                [z[0], *z.last().unwrap()]
            } else {
                [0.; 2]
            }
        };
        if self.revision != Some(app.spatial.source_revision) {
            let mut current = relevant();
            let unchanged = self
                .inputs
                .iter()
                .all(|old| current.next().is_some_and(|c| old.matches(c, heights(c))))
                && current.next().is_none();
            if !unchanged {
                self.inputs = relevant()
                    .map(|c| Input {
                        source: c.clone(),
                        z: heights(c),
                    })
                    .collect();
                let mut children = BTreeMap::<u64, Vec<Contour>>::new();
                for input in &self.inputs {
                    if input.source.kind == Kind::WallOpening {
                        if let Some(parent) = input.source.parent {
                            children
                                .entry(parent)
                                .or_default()
                                .push(input.source.clone());
                        }
                    }
                }
                self.walls = self
                    .inputs
                    .iter()
                    .filter(|input| input.source.kind == Kind::Support)
                    .map(|input| {
                        let wall = &input.source;
                        let mut family = children.remove(&wall.id).unwrap_or_default();
                        family.push(wall.clone());
                        let geometry =
                            wall_openings::patches_from_path(wall, &family, input.z, &wall.points)
                                .map(|patches| {
                                    Arc::new(Geometry {
                                        edges: wall_openings::boundary_edges(&patches),
                                        patches,
                                    })
                                });
                        (wall.id, geometry)
                    })
                    .collect();
            }
            self.revision = Some(app.spatial.source_revision);
        }
        self.walls
            .get(&id)
            .cloned()
            .unwrap_or_else(|| Err(format!("Стена {id} больше не существует")))
    }
}
impl App {
    pub(super) fn wall_geometry(&self, wall: &Contour) -> Result<Arc<Geometry>, String> {
        self.spatial
            .wall_sources
            .borrow_mut()
            .geometry(self, wall.id)
    }
    pub(super) fn wall_patches(&self, wall: &Contour) -> Result<Vec<Patch>, String> {
        self.wall_geometry(wall)
            .map(|geometry| geometry.patches.clone())
    }
    pub(super) fn wall_opening_face(&self, opening: &Contour) -> Result<[[f64; 3]; 4], String> {
        let parent = opening
            .parent
            .and_then(|id| self.view_contour(id))
            .filter(|c| c.kind == Kind::Support)
            .ok_or("У отверстия нет родительской стены")?;
        let heights = self.source_heights(parent);
        wall_openings::opening_face(opening, [heights[0], *heights.last().unwrap()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: u64, kind: Kind, points: Vec<Point>, parent: Option<u64>) -> Contour {
        serde_json::from_value(serde_json::json!({
            "id":id,"kind":kind,"points":points,"parent":parent,
            "curves":[],"grid":null,"refinement":null,"load":null,
            "support_open":kind==Kind::Support
        }))
        .unwrap()
    }

    #[test]
    fn wall_opening_source_cache_preserves_area_and_reuses_geometry_on_column_move() {
        let mut app = App::default();
        app.building.enabled = true;
        app.building.floors[0].height_mm = 3000.;
        let wall = source(1, Kind::Support, vec![[0., 0.], [4000., 0.]], None);
        let mut opening = source(
            2,
            Kind::WallOpening,
            vec![[1000., 0.], [2000., 0.]],
            Some(1),
        );
        opening.placement.wall_opening_bottom_mm = 500.;
        opening.placement.wall_opening_height_mm = 1000.;
        app.contours = vec![wall.clone(), opening];
        let area = |g: &Geometry| {
            g.patches
                .iter()
                .map(|p| {
                    let [a, b] = p.ends;
                    (b[0] - a[0]).hypot(b[1] - a[1]) * (p.z[1] - p.z[0])
                })
                .sum::<f64>()
        };
        let first = app.wall_geometry(&wall).unwrap();
        assert!((area(&first) - 11_000_000.).abs() < 1e-6);
        assert!(!first
            .patches
            .iter()
            .any(|p| p.contains([1500., 0., 1000.], 1e-5)));
        app.contours
            .push(source(3, Kind::Column, vec![[8000., 0.]], None));
        app.spatial.source_revision += 1;
        let same = app.wall_geometry(&wall).unwrap();
        assert!(Arc::ptr_eq(&first, &same));
        app.contours[2].points[0][0] += 100.;
        app.spatial.source_revision += 1;
        assert!(Arc::ptr_eq(&first, &app.wall_geometry(&wall).unwrap()));
        app.contours[1].placement.wall_opening_height_mm = 800.;
        app.spatial.source_revision += 1;
        let changed = app.wall_geometry(&wall).unwrap();
        assert!(!Arc::ptr_eq(&first, &changed));
        assert!((area(&changed) - 11_200_000.).abs() < 1e-6);
    }

    #[test]
    fn wall_opening_source_face_uses_physical_parent_levels_and_clipping() {
        let mut app = App::default();
        app.building.enabled = true;
        app.building.floors[0].elevation_mm = 1000.;
        app.building.floors[0].height_mm = 3000.;
        let mut wall = source(1, Kind::Support, vec![[0., 0.], [4000., 0.]], None);
        wall.placement.bottom.offset_mm = 200.;
        wall.placement.top.offset_mm = -100.;
        let mut opening = source(
            2,
            Kind::WallOpening,
            vec![[1000., 0.], [2000., 0.]],
            Some(1),
        );
        opening.placement.wall_opening_bottom_mm = -200.;
        opening.placement.wall_opening_height_mm = 1000.;
        app.contours = vec![wall, opening.clone()];
        let face = app.wall_opening_face(&opening).unwrap();
        assert_eq!([face[0][2], face[2][2]], [1200., 2000.]);
        assert_eq!(app.source_heights(&opening), vec![1200., 2000.]);
        let original = app.contours.clone();
        let scene =
            spatial_ui::building_source_scene(&app.contours, &app.support_height, &app.building)
                .unwrap();
        assert_eq!(app.contours, original);
        assert!(scene.surfaces.iter().all(|s| s.support == Some(1)));
        assert!(!scene.surfaces.iter().any(|s| {
            let p = s.nodes.iter().map(|&n| scene.xyz[n]).collect::<Vec<_>>();
            let lo = p.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
            let hi = p.iter().map(|p| p[2]).fold(f64::NEG_INFINITY, f64::max);
            let left = p.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
            let right = p.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
            left < 1500. && right > 1500. && lo < 1600. && hi > 1600.
        }));
    }

    #[test]
    fn curved_wall_sources_keep_display_path_when_fe_size_changes() {
        let mut app = App::new_project();
        let mut wall = source(1, Kind::Support, vec![[0., 0.], [4000., 0.]], None);
        wall.curves = vec![model::Curve::Arc([[0., 0.], [2000., 2000.], [4000., 0.]])];
        wall.rebuild().unwrap();
        let path = wall.points.clone();
        assert!(path.len() > 10);
        wall.mesh_size_mm = 100.;
        app.contours = vec![wall.clone()];
        let first = app.wall_geometry(&wall).unwrap();
        assert_eq!(first.patches.len(), path.len() - 1);
        assert!(first
            .patches
            .iter()
            .zip(path.windows(2))
            .all(|(patch, edge)| patch
                .ends
                .iter()
                .zip(edge)
                .all(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-8)));
        let scene =
            spatial_ui::building_source_scene(&app.contours, &app.support_height, &app.building)
                .unwrap();
        app.contours[0].mesh_size_mm = 100000.;
        app.spatial.source_revision += 1;
        assert!(Arc::ptr_eq(
            &first,
            &app.wall_geometry(&app.contours[0]).unwrap()
        ));
        let same =
            spatial_ui::building_source_scene(&app.contours, &app.support_height, &app.building)
                .unwrap();
        assert_eq!(scene.xyz, same.xyz);
    }
}
