//! Independent transverse rigid links at wall/plate contacts. The wall remains
//! deformable along its length; a strip is never one longitudinal rigid body.
use super::*;

struct Source {
    geometry: ContactSource,
    thickness: f64,
    step: f64,
}
struct Band {
    wall: u64,
    floor: u64,
    z: f64,
    bottom: f64,
    ends: [Point; 2],
    half_width: f64,
    step: f64,
}
impl Band {
    fn normal(&self) -> Point {
        let [a, b] = self.ends;
        let length = (b[0] - a[0]).hypot(b[1] - a[1]);
        [-(b[1] - a[1]) / length, (b[0] - a[0]) / length]
    }
    fn outline(&self) -> Vec<Point> {
        let n = self.normal();
        let [a, b] = self.ends;
        let h = self.half_width;
        vec![
            [a[0] - n[0] * h, a[1] - n[1] * h],
            [b[0] - n[0] * h, b[1] - n[1] * h],
            [b[0] + n[0] * h, b[1] + n[1] * h],
            [a[0] + n[0] * h, a[1] + n[1] * h],
        ]
    }
    fn masters(&self, scene: Option<&shell::Scene>, default_step: f64) -> Vec<Point> {
        let [a, b] = self.ends;
        let length = (b[0] - a[0]).hypot(b[1] - a[1]);
        let n = self.normal();
        if let Some(scene) = scene {
            let nodes = scene
                .surfaces
                .iter()
                .filter(|s| s.support == Some(self.wall))
                .flat_map(|s| s.nodes.iter().copied())
                .collect::<BTreeSet<_>>();
            return nodes
                .into_iter()
                .filter_map(|i| {
                    let [x, y, z] = scene.xyz[i];
                    let along = (x - a[0]) * n[1] - (y - a[1]) * n[0];
                    let across = (x - a[0]) * n[0] + (y - a[1]) * n[1];
                    ((z - self.z).abs() < 1e-4
                        && across.abs() < 1e-4
                        && along >= -1e-4
                        && along <= length + 1e-4)
                        .then_some([x, y])
                })
                .collect();
        }
        let step = if self.step > 0. {
            self.step
        } else {
            default_step
        };
        let count = (length / step).ceil().clamp(1., 100_000.) as usize;
        (0..=count)
            .map(|i| {
                let t = i as f64 / count as f64;
                [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
            })
            .collect()
    }
}
#[derive(Default)]
pub struct WallJointCache {
    sources: Vec<Source>,
    levels: Vec<crate::plan_trace::building_mesh::Level>,
    scene: (usize, usize, usize),
    step: f64,
    joints: Arc<Vec<Joint>>,
    revision: u64,
}
impl WallJointCache {
    pub fn refresh(
        &mut self,
        all: &[Contour],
        settings: &shell::Settings,
        layout: Option<&Layout>,
        scene: Option<&shell::Scene>,
        step: f64,
    ) -> (u64, Arc<Vec<Joint>>) {
        let walls = all
            .iter()
            .filter(|c| c.kind == Kind::Support && c.placement.wall_rigid_zones)
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        if walls.is_empty() {
            if !self.sources.is_empty() {
                *self = Self {
                    revision: self.revision.wrapping_add(1),
                    ..Default::default()
                };
            }
            return (self.revision, self.joints.clone());
        }
        let fallback = legacy_layout(settings);
        let layout = layout.unwrap_or(&fallback);
        let relevant = |c: &&Contour| {
            walls.contains(&c.id)
                || c.kind == Kind::Slab
                || c.active_hole()
                || c.kind == Kind::WallOpening && c.parent.is_some_and(|id| walls.contains(&id))
        };
        let scene_key = scene.map_or((0, 0, 0), |s| {
            (
                s.xyz.as_ptr() as usize,
                s.xyz.len(),
                s.surfaces.as_ptr() as usize,
            )
        });
        let step = if step.is_finite() {
            step.clamp(100., 1e6)
        } else {
            500.
        };
        let mut current = all.iter().filter(relevant);
        let same = self.sources.iter().all(|old| {
            current.next().is_some_and(|c| {
                old.geometry.matches(c, layout)
                    && old.thickness == wall_thickness(c, settings)
                    && old.step == c.mesh_size_mm
            })
        }) && current.next().is_none();
        if same && self.levels == layout.levels && self.scene == scene_key && self.step == step {
            return (self.revision, self.joints.clone());
        }
        self.sources = all
            .iter()
            .filter(relevant)
            .map(|c| Source {
                geometry: ContactSource::new(c, layout),
                thickness: wall_thickness(c, settings),
                step: c.mesh_size_mm,
            })
            .collect();
        self.levels = layout.levels.clone();
        self.scene = scene_key;
        self.step = step;
        let mut groups = vec![];
        let mut seen = BTreeSet::new();
        for band in collect_bands(all, settings, layout, &walls) {
            let n = band.normal();
            for master in band.masters(scene, step) {
                let key = (
                    band.wall,
                    (band.z * 1e6).round() as i64,
                    master.map(|p| (p * 1e6).round() as i64),
                    band.ends.map(|p| p.map(|v| (v * 1e6).round() as i64)),
                );
                if !seen.insert(key) {
                    continue;
                }
                let outline = vec![
                    [
                        master[0] - n[0] * band.half_width,
                        master[1] - n[1] * band.half_width,
                    ],
                    [
                        master[0] + n[0] * band.half_width,
                        master[1] + n[1] * band.half_width,
                    ],
                ];
                let bounds = envelope(&outline);
                groups.push(Joint {
                    z: band.z,
                    floor: band.floor,
                    master,
                    bounds,
                    lower: band.bottom,
                    footprints: vec![Footprint {
                        column: band.wall,
                        master,
                        bounds,
                        outline,
                    }],
                });
            }
        }
        self.joints = Arc::new(merge_joints(groups));
        self.revision = self.revision.wrapping_add(1);
        (self.revision, self.joints.clone())
    }
}
fn legacy_layout(settings: &shell::Settings) -> Layout {
    Layout {
        levels: vec![crate::plan_trace::building_mesh::Level {
            id: 0,
            z: 0.,
            top: 0.,
        }],
        legacy_wall_extent: Some(settings.extent()),
        ..Default::default()
    }
}

fn wall_thickness(c: &Contour, settings: &shell::Settings) -> f64 {
    if c.kind == Kind::Support {
        settings
            .materials
            .get(&c.id)
            .copied()
            .unwrap_or_default()
            .thickness_mm
    } else {
        0.
    }
}

fn collect_bands(
    all: &[Contour],
    settings: &shell::Settings,
    layout: &Layout,
    walls: &BTreeSet<u64>,
) -> Vec<Band> {
    if walls.is_empty() {
        return vec![];
    }
    let mut bands = Vec::new();
    let domain = ContactDomain::new(all, Some(layout));
    for wall in all.iter().filter(|c| walls.contains(&c.id)) {
        let extent = layout.extent(wall);
        let Ok(patches) =
            crate::plan_trace::wall_openings::patches_from_path(wall, all, extent, &wall.points)
        else {
            continue;
        };
        for patch in patches {
            let mut band = Band {
                wall: wall.id,
                floor: 0,
                z: 0.,
                bottom: extent[0],
                ends: patch.ends,
                half_width: wall_thickness(wall, settings) * 0.5,
                step: wall.mesh_size_mm,
            };
            if band.half_width <= 0.
                || (band.ends[1][0] - band.ends[0][0]).hypot(band.ends[1][1] - band.ends[0][1])
                    < 1e-6
            {
                continue;
            }
            let outline = band.outline();
            let polygon = Polygon::new(ring(&outline), vec![]);
            let mut planes = BTreeMap::new();
            for entry in domain
                .index
                .locate_in_envelope_intersecting(&spatial_bounds(envelope(&outline)))
            {
                let body = &domain.bodies[entry.id as usize];
                let source = &domain.sources[body.source];
                if source.kind != Kind::Slab
                    || body.extent[0] < patch.z[0] - 1e-6
                    || body.extent[0] > patch.z[1] + 1e-6
                {
                    continue;
                }
                if let ContactShape::Plate(plate) = &body.shape {
                    if polygon.intersects(plate) {
                        planes.insert((body.extent[0] * 1e6).round() as i64, source.floor);
                    }
                }
            }
            for (z, floor) in planes {
                band.z = z as f64 / 1e6;
                band.floor = floor;
                bands.push(Band { ..band });
            }
        }
    }
    bands
}

pub(super) fn outlines(
    all: &[Contour],
    settings: &shell::Settings,
    layout: Option<&Layout>,
) -> Vec<(Vec<Point>, u64, f64, u64)> {
    let walls = all
        .iter()
        .filter(|c| c.kind == Kind::Support && c.placement.wall_rigid_zones)
        .map(|c| c.id)
        .collect::<BTreeSet<_>>();
    let fallback = legacy_layout(settings);
    collect_bands(all, settings, layout.unwrap_or(&fallback), &walls)
        .into_iter()
        .map(|b| (b.outline(), b.floor, b.z, b.wall))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_trace::{fem, loads, quad_mesh};
    use fem::element::Material;
    fn contour(id: u64, kind: Kind, points: Vec<Point>) -> Contour {
        serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"points":points,
            "parent":null,"curves":[],"support_open":kind==Kind::Support,"load":null,"refinement":null})).unwrap()
    }
    fn fixture() -> (Vec<Contour>, shell::Settings, Layout) {
        let mut wall = contour(1, Kind::Support, vec![[0., 0.], [2000., 0.]]);
        wall.placement.wall_rigid_zones = true;
        let slab = contour(
            2,
            Kind::Slab,
            vec![[-500., -500.], [2500., -500.], [2500., 500.], [-500., 500.]],
        );
        let layout = Layout {
            levels: vec![
                crate::plan_trace::building_mesh::Level {
                    id: 1,
                    z: 0.,
                    top: 3000.,
                },
                crate::plan_trace::building_mesh::Level {
                    id: 2,
                    z: 3000.,
                    top: 6000.,
                },
            ],
            owners: BTreeMap::from([(1, 1), (2, 2)]),
            ..Default::default()
        };
        let settings = shell::Settings {
            building_bottom_mask: 63,
            materials: BTreeMap::from([(1, Material::default())]),
            ..Default::default()
        };
        (vec![wall, slab], settings, layout)
    }
    #[test]
    fn intersection_preview_only_shows_the_wall_band_perimeter() {
        let (all, settings, layout) = fixture();
        let segments =
            super::rigid_intersection_segments(&all, &settings, Some(&layout), true).unwrap();
        assert_eq!(segments.len(), 4);
        assert!(segments.iter().all(|(floor, segment)| {
            *floor == 2
                && segment.owners == [1]
                && segment
                    .ends
                    .iter()
                    .all(|p| (p[0] == 0. || p[0] == 2000.) && p[2] == 3000.)
        }));
        let (_, joints) =
            WallJointCache::default().refresh(&all, &settings, Some(&layout), None, 400.);
        assert!(joints.iter().any(|joint| joint.master == [400., 0.]));
    }

    #[test]
    fn wall_rigid_preview_is_transverse_opt_in_and_respects_plate_holes() {
        let (mut all, settings, mut layout) = fixture();
        let mut cache = WallJointCache::default();
        all[0].placement.wall_rigid_zones = false;
        assert!(cache
            .refresh(&all, &settings, Some(&layout), None, 500.)
            .1
            .is_empty());
        all[0].placement.wall_rigid_zones = true;
        let (revision, groups) = cache.refresh(&all, &settings, Some(&layout), None, 500.);
        assert_eq!(groups.len(), 5);
        for g in groups.iter() {
            assert_eq!(g.z, 3000.);
            assert_eq!(g.footprints.len(), 1);
            assert_eq!(g.footprints[0].outline.len(), 2);
            assert!(g.footprints[0]
                .outline
                .iter()
                .all(|p| (p[0] - g.master[0]).abs() < 1e-8));
            assert_eq!(g.footprints[0].outline[0][1], -100.);
            assert_eq!(g.footprints[0].outline[1][1], 100.);
        }
        let (same, again) = cache.refresh(&all, &settings, Some(&layout), None, 500.);
        assert_eq!(same, revision);
        assert!(Arc::ptr_eq(&groups, &again));
        let mut hole = contour(
            3,
            Kind::Hole,
            vec![[-200., -200.], [2200., -200.], [2200., 200.], [-200., 200.]],
        );
        hole.parent = Some(2);
        all.push(hole);
        layout.owners.insert(3, 2);
        assert!(cache
            .refresh(&all, &settings, Some(&layout), None, 500.)
            .1
            .is_empty());
        all.pop();
        let mut opening = contour(4, Kind::WallOpening, vec![[800., 0.], [1200., 0.]]);
        opening.parent = Some(1);
        opening.placement.wall_opening_height_mm = 3000.;
        all.push(opening);
        layout.owners.insert(4, 1);
        let (_, split) = cache.refresh(&all, &settings, Some(&layout), None, 500.);
        assert!(!split.is_empty());
        assert!(split
            .iter()
            .all(|g| g.master[0] <= 800. + 1e-6 || g.master[0] >= 1200. - 1e-6));
    }
    #[test]
    fn wall_rigid_mesh_solver_preserves_independent_stations_and_exact_kinematics() {
        let (mut all, settings, layout) = fixture();
        let mut pressure = all[1].clone();
        pressure.id = 3;
        pressure.kind = Kind::LoadArea;
        pressure.load = Some(loads::LoadData {
            direction: Default::default(),
            moment: false,
            additive: false,
            name: String::new(),
            case_id: 1,
            mesh_constraint: false,
            closed: true,
            magnitude: loads::Magnitude {
                value: 1.,
                units: loads::ForceUnits::KiloNewton,
            },
        });
        all.push(pressure);
        let mut layout = Some(Layout {
            owners: BTreeMap::from([(1, 1), (2, 2), (3, 2)]),
            ..layout
        });
        let sources = meshing_sources_with_step(&all, &settings, &mut layout, 500.);
        assert!(sources
            .iter()
            .any(|c| c.kind == Kind::Triangulation && c.points.len() == 2 && c.support_open));
        let mut mesh = crate::plan_trace::building_mesh::generate(
            &sources,
            500.,
            layout.unwrap(),
            quad_mesh::Options::default(),
        )
        .unwrap();
        tag_mesh(&mut mesh, &all, &settings);
        let materials = BTreeMap::from([(2, Material::default())]);
        let cells = fem::prepare_cells(&mesh, &all, &materials, 500., 10.).unwrap();
        let scene = shell::scene(
            &mesh,
            &cells.iter().map(|c| c.material).collect::<Vec<_>>(),
            &settings,
            500.,
            &all,
        )
        .unwrap();
        let groups = rigid(&all, &settings, &mesh, &scene);
        assert!(
            groups.len() >= 5,
            "expected independent transverse stations"
        );
        assert!(
            groups.iter().filter(|g| g.nodes.len() > 1).count() >= 5,
            "plate edge nodes must be tied to wall nodes"
        );
        for g in &groups {
            let x = scene.xyz[g.master][0];
            assert!(g.nodes.iter().all(|&n| (scene.xyz[n][0] - x).abs() < 1e-4));
        }
        let mut without_rigid = all.clone();
        without_rigid[0].placement.wall_rigid_zones = false;
        let baseline = fem::solve_with_support_height(
            &mesh,
            &without_rigid,
            &materials,
            &[loads::LoadCase::new(1)],
            10.,
            500.,
            fem::ElementType::Mindlin,
            &settings,
        )
        .unwrap();
        assert!(baseline.cases[0].balance_kn.abs() < 1e-6);
        let result = fem::solve_with_support_height(
            &mesh,
            &all,
            &materials,
            &[loads::LoadCase::new(1)],
            10.,
            500.,
            fem::ElementType::Mindlin,
            &settings,
        )
        .unwrap();
        let case = &result.cases[0];
        assert!((case.applied_kn - 3.).abs() < 1e-6);
        assert!(case.balance_kn.abs() < 1e-6);
        assert!(case.relative_residual < 1e-6);
        let solved = case.shell.as_ref().unwrap();
        for g in groups {
            let m = g.master;
            let t = solved.rotations_rad[m];
            for n in g.nodes {
                let d = std::array::from_fn::<_, 3, _>(|a| scene.xyz[n][a] - scene.xyz[m][a]);
                let cross = [
                    t[1] * d[2] - t[2] * d[1],
                    t[2] * d[0] - t[0] * d[2],
                    t[0] * d[1] - t[1] * d[0],
                ];
                for a in 0..3 {
                    assert!(
                        (solved.translations_mm[n][a] - solved.translations_mm[m][a] - cross[a])
                            .abs()
                            < 1e-7
                    );
                }
            }
        }
    }
}
