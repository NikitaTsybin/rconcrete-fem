//! Source-object frames, independent of FE subdivision and result values.
use super::*;

const INKS: [Color32; 3] = [
    Color32::from_rgb(255, 85, 85),
    Color32::from_rgb(75, 225, 115),
    Color32::from_rgb(85, 155, 255),
];
const PLATE: [[f64; 3]; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
pub(super) struct Glyph {
    owner: u64,
    at: [f64; 3],
    basis: [[f64; 3]; 3],
    length: f64,
}
fn rod(owner: u64, ends: [[f64; 3]; 2], roll: f64) -> Option<Glyph> {
    let basis = beam_diagrams::frame(ends, roll)?;
    let length = (0..3)
        .map(|i| (ends[1][i] - ends[0][i]).powi(2))
        .sum::<f64>()
        .sqrt();
    Some(Glyph {
        owner,
        at: std::array::from_fn(|i| (ends[0][i] + ends[1][i]) * 0.5),
        basis,
        length: (length * 0.12).clamp(80., 500.),
    })
}
fn glyphs(app: &App) -> Vec<Glyph> {
    let mut result = Vec::new();
    if !app.drawing_visibility.local_axes {
        return result;
    }
    let mut holes = BTreeMap::<u64, Vec<&Contour>>::new();
    for c in &app.contours {
        if c.active_hole() {
            if let Some(parent) = c.parent {
                holes.entry(parent).or_default().push(c);
            }
        }
    }
    for c in app.contours.iter().filter(|c| app.contour_visible(c)) {
        match c.kind {
            Kind::Beam => {
                for pair in app.source_beam_path(c).windows(2) {
                    result.extend(rod(c.id, [pair[0], pair[1]], c.column_angle));
                }
            }
            Kind::Column => {
                let z = app.source_heights(c);
                if let (Some(&[x, y]), Some(&lo), Some(&hi)) =
                    (c.points.first(), z.first(), z.last())
                {
                    result.extend(rod(c.id, [[x, y, lo], [x, y, hi]], c.column_angle));
                }
            }
            Kind::Support => {
                let Ok(geometry) = app.wall_geometry(c) else {
                    continue;
                };
                let heights = app.source_heights(c);
                let bottom = heights[0];
                let top = *heights.last().unwrap();
                let middle = (bottom + top) * 0.5;
                // Keep the wall mid-height, preferring material at that level.
                for (_, a, b) in c.straight_edges() {
                    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
                    if length <= 1e-8 {
                        continue;
                    }
                    let x = [(b[0] - a[0]) / length, (b[1] - a[1]) / length, 0.];
                    let patch = geometry
                        .patches
                        .iter()
                        .filter(|p| {
                            let mid = [
                                (p.ends[0][0] + p.ends[1][0]) * 0.5,
                                (p.ends[0][1] + p.ends[1][1]) * 0.5,
                            ];
                            let d = [mid[0] - a[0], mid[1] - a[1]];
                            let t = d[0] * x[0] + d[1] * x[1];
                            (d[0] * x[1] - d[1] * x[0]).abs() < 1e-5
                                && t >= -1e-5
                                && t <= length + 1e-5
                        })
                        .max_by(|a, b| {
                            let area = |p: &crate::plan_trace::wall_openings::Patch| {
                                (p.ends[1][0] - p.ends[0][0]).hypot(p.ends[1][1] - p.ends[0][1])
                                    * (p.z[1] - p.z[0])
                            };
                            let at_middle = |p: &crate::plan_trace::wall_openings::Patch| {
                                middle >= p.z[0] && middle <= p.z[1]
                            };
                            at_middle(a)
                                .cmp(&at_middle(b))
                                .then_with(|| area(a).total_cmp(&area(b)))
                        });
                    let Some(p) = patch else {
                        continue;
                    };
                    result.push(Glyph {
                        owner: c.id,
                        at: [
                            (p.ends[0][0] + p.ends[1][0]) * 0.5,
                            (p.ends[0][1] + p.ends[1][1]) * 0.5,
                            middle,
                        ],
                        basis: [x, [0., 0., 1.], [x[1], -x[0], 0.]],
                        length: (length.min((top - bottom).abs()) * 0.12).clamp(80., 500.),
                    });
                }
            }
            Kind::Slab if c.points.len() >= 3 => {
                let mut xy: Point = std::array::from_fn(|i| {
                    c.points.iter().map(|p| p[i]).sum::<f64>() / c.points.len() as f64
                });
                let openings = holes.get(&c.id);
                if !geometry::inside(xy, &c.points)
                    || openings.is_some_and(|hs| hs.iter().any(|h| geometry::inside(xy, &h.points)))
                {
                    let area = model::slab_material(c, openings.into_iter().flatten().copied());
                    let best = area
                        .0
                        .iter()
                        .flat_map(model::polygon_triangles)
                        .max_by(|a, b| geometry::area(a).abs().total_cmp(&geometry::area(b).abs()));
                    let Some(t) = best else {
                        continue;
                    };
                    xy = std::array::from_fn(|i| t.iter().map(|p| p[i]).sum::<f64>() / 3.);
                }
                let length = c
                    .points
                    .iter()
                    .map(|p| (p[0] - xy[0]).hypot(p[1] - xy[1]))
                    .fold(0., f64::max);
                let z = app.source_heights(c);
                result.push(Glyph {
                    owner: c.id,
                    at: [xy[0], xy[1], z[0]],
                    basis: PLATE,
                    length: (length * 0.15).clamp(80., 500.),
                });
            }
            _ => {}
        }
    }
    result
}

fn cached_glyphs(app: &App) -> std::sync::Arc<Vec<Glyph>> {
    if !app.drawing_visibility.local_axes {
        return Default::default();
    }
    let mut key = vec![
        app.spatial.source_revision as u64,
        app.building_sync.revision,
        app.view_visibility.revision as u64,
        app.spatial_style_key(),
        app.spatial.enabled as u64,
        app.building.enabled as u64,
        app.building.active,
        app.support_height.extent()[0].to_bits(),
        app.support_height.extent()[1].to_bits(),
    ];
    for f in &app.building.floors {
        key.extend([f.id, f.elevation_mm.to_bits(), f.height_mm.to_bits()]);
    }
    let mut cache = app.spatial.local_axes_cache.borrow_mut();
    if let Some((previous, data)) = cache.as_ref() {
        if *previous == key {
            return data.clone();
        }
    }
    let data = std::sync::Arc::new(glyphs(app));
    *cache = Some((key, data.clone()));
    data
}

pub(super) fn append_world(
    app: &App,
    center: [f64; 3],
    extent: f64,
    edges: &mut Vec<[spatial_depth::Vertex; 4]>,
) {
    if !app.drawing_visibility.local_axes {
        return;
    }
    // Stored in the existing world cache: orbit, pan and zoom do not rebuild it.
    for glyph in cached_glyphs(app).iter() {
        for (i, axis) in glyph.basis.into_iter().enumerate() {
            let tip = std::array::from_fn(|k| glyph.at[k] + axis[k] * glyph.length);
            edges.extend(spatial_world::ribbon(
                [glyph.at, tip],
                INKS[i],
                2.,
                center,
                extent,
            ));
            // Two orthogonal pairs of wings keep the arrowhead legible on orbit.
            for side in [glyph.basis[(i + 1) % 3], glyph.basis[(i + 2) % 3]] {
                for sign in [-1., 1.] {
                    let wing = std::array::from_fn(|k| {
                        tip[k] - axis[k] * glyph.length * 0.23
                            + side[k] * glyph.length * 0.10 * sign
                    });
                    edges.extend(spatial_world::ribbon(
                        [tip, wing],
                        INKS[i],
                        2.,
                        center,
                        extent,
                    ));
                }
            }
        }
    }
}
pub(super) fn paint_plan(app: &App, painter: &egui::Painter, rect: Rect, camera: Camera) {
    if !app.drawing_visibility.local_axes {
        return;
    }
    for glyph in cached_glyphs(app).iter() {
        let at = camera.screen([glyph.at[0], glyph.at[1]], rect);
        if !rect.expand(55.).contains(at) {
            continue;
        }
        for (i, axis) in glyph.basis.into_iter().enumerate() {
            let stroke = Stroke::new(1.8_f32, INKS[i]);
            let xy = axis[0].hypot(axis[1]);
            if xy < 1e-6 {
                painter.circle_stroke(at, 4., stroke);
                if axis[2] > 0. {
                    painter.circle_filled(at, 1.5, INKS[i]);
                } else {
                    for sign in [-1., 1.] {
                        painter.line_segment(
                            [
                                at + egui::vec2(-2.5, 2.5 * sign),
                                at + egui::vec2(2.5, -2.5 * sign),
                            ],
                            stroke,
                        );
                    }
                }
            } else {
                let tip = camera.screen(
                    [
                        glyph.at[0] + axis[0] * glyph.length,
                        glyph.at[1] + axis[1] * glyph.length,
                    ],
                    rect,
                );
                let d = tip - at;
                if d.length() < 0.5 {
                    continue;
                }
                let d = d.normalized() * d.length().clamp(20., 48.);
                painter.arrow(at, d, stroke);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source(id: u64, kind: Kind, points: Vec<Point>) -> Contour {
        serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"points":points,"curves":[],"support_open":true,"parent":null,"load":null,"refinement":null})).unwrap()
    }
    #[test]
    fn source_frames_follow_member_roll_wall_normal_and_plate_axes() {
        let mut app = App::default();
        app.building.enabled = false;
        app.drawing_visibility.local_axes = true;
        app.contours = vec![
            source(
                1,
                Kind::Slab,
                vec![[0., 0.], [4000., 0.], [4000., 4000.], [0., 4000.]],
            ),
            source(2, Kind::Support, vec![[0., 0.], [4000., 0.]]),
            source(3, Kind::Beam, vec![[0., 0.], [4000., 0.]]),
            source(4, Kind::Column, vec![[2000., 2000.]]),
        ];
        let mut opening = source(5, Kind::WallOpening, vec![[100., 0.], [3900., 0.]]);
        opening.parent = Some(2);
        opening.placement.wall_opening_bottom_mm = 500.;
        opening.placement.wall_opening_height_mm = 1500.;
        app.contours.push(opening);
        app.contours[2].column_angle = 0.73;
        let gs = glyphs(&app);
        assert_eq!(gs.len(), 4);
        assert_eq!(gs.iter().find(|g| g.owner == 1).unwrap().basis, PLATE);
        assert_eq!(
            gs.iter().find(|g| g.owner == 2).unwrap().basis,
            [[1., 0., 0.], [0., 0., 1.], [0., -1., 0.]]
        );
        let wall = gs.iter().find(|g| g.owner == 2).unwrap();
        assert_eq!(
            wall.at[2], -1500.,
            "use the whole wall height, not the patch height"
        );
        assert!(
            wall.at[0] <= 100. || wall.at[0] >= 3900.,
            "keep the mid-height anchor outside the opening"
        );
        for id in [3, 4] {
            let g = gs.iter().find(|g| g.owner == id).unwrap();
            let ends = if id == 3 {
                [[0., 0., 0.], [4000., 0., 0.]]
            } else {
                [[2000., 2000., 0.], [2000., 2000., 3000.]]
            };
            let roll: f64 = if id == 3 { 0.73 } else { 0. };
            let e = crate::plan_trace::fem::beam::Element::spatial(
                ends[0],
                ends[1],
                crate::plan_trace::fem::beam::Section {
                    material: Default::default(),
                    width_mm: 300.,
                },
            )
            .unwrap();
            let (s, c) = roll.sin_cos();
            let expected = [
                e.basis[0],
                std::array::from_fn(|i| c * e.basis[1][i] + s * e.basis[2][i]),
                std::array::from_fn(|i| -s * e.basis[1][i] + c * e.basis[2][i]),
            ];
            for (actual, expected) in g.basis.iter().flatten().zip(expected.iter().flatten()) {
                assert!((actual - expected).abs() < 1e-12);
            }
        }
    }
    #[test]
    fn disabled_hidden_and_nonstructural_objects_do_not_get_axes() {
        let mut app = App::default();
        app.building.enabled = false;
        app.contours = vec![
            source(1, Kind::Beam, vec![[0., 0.], [1000., 0.]]),
            source(2, Kind::Auxiliary, vec![[0., 0.], [1000., 0.]]),
        ];
        assert!(glyphs(&app).is_empty());
        app.drawing_visibility.local_axes = true;
        assert_eq!(glyphs(&app).len(), 1);
        app.view_visibility.contours.insert(1);
        assert!(glyphs(&app).is_empty());
        assert!(rod(0, [[0.; 3]; 2], 0.).is_none());
    }
    #[test]
    fn cached_frames_follow_floor_edits_and_empty_world_is_safe() {
        let mut app = App::default();
        app.building.enabled = true;
        app.drawing_visibility.local_axes = true;
        app.contours = vec![source(1, Kind::Beam, vec![[0., 0.], [1000., 0.]])];
        let first = cached_glyphs(&app);
        assert_eq!(first.len(), 1);
        assert!(std::sync::Arc::ptr_eq(&first, &cached_glyphs(&app)));
        app.building.floors[0].elevation_mm += 1000.;
        let moved = cached_glyphs(&app);
        assert!(!std::sync::Arc::ptr_eq(&first, &moved));
        assert_eq!(moved[0].at[2] - first[0].at[2], 1000.);
        app.view_visibility.contours.insert(1);
        app.view_visibility.revision += 1;
        assert!(cached_glyphs(&app).is_empty());
        let mut edges = vec![];
        append_world(&app, [0.; 3], 1., &mut edges);
        assert!(edges.is_empty());
    }
    #[test]
    fn plate_anchor_avoids_openings_and_flag_roundtrips_with_old_default() {
        let mut app = App::default();
        app.building.enabled = false;
        app.drawing_visibility.local_axes = true;
        let slab = source(
            1,
            Kind::Slab,
            vec![[0., 0.], [4000., 0.], [4000., 4000.], [0., 4000.]],
        );
        let mut hole = source(
            2,
            Kind::Hole,
            vec![
                [1000., 1000.],
                [3000., 1000.],
                [3000., 3000.],
                [1000., 3000.],
            ],
        );
        hole.parent = Some(1);
        hole.support_open = false;
        app.contours = vec![slab, hole];
        let gs = glyphs(&app);
        assert_eq!(gs.len(), 1);
        assert!(!geometry::inside(
            [gs[0].at[0], gs[0].at[1]],
            &app.contours[1].points
        ));
        let saved = serde_json::to_value(app.drawing_visibility).unwrap();
        let restored: drawing_flags::Visibility = serde_json::from_value(saved).unwrap();
        assert!(restored.local_axes);
        let old: drawing_flags::Visibility = serde_json::from_str("{}").unwrap();
        assert!(!old.local_axes);
    }
}
