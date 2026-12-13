//! End-release symbols at the original member ends, independent of FE subdivision.
use super::*;

const RADIUS: f32 = 6.;
const STROKE: f32 = 1.6;

fn released_bars(app: &App) -> impl Iterator<Item = &Contour> {
    app.contours.iter().filter(move |c| {
        matches!(c.kind, Kind::Beam | Kind::Column)
            && c.placement.beam_releases != [0; 2]
            && app.drawing_visibility.border(c.kind)
            && app.contour_visible(c)
    })
}

fn end_segments(app: &App, c: &Contour) -> Option<[[[f64; 3]; 2]; 2]> {
    match c.kind {
        Kind::Beam => {
            let path = app.source_beam_path(c);
            let [a, b, ..] = path.as_slice() else {
                return None;
            };
            let [.., y, z] = path.as_slice() else {
                return None;
            };
            Some([[*a, *b], [*y, *z]])
        }
        Kind::Column => {
            let &[x, y] = c.points.first()?;
            let z = app.source_heights(c);
            let axis = [[x, y, *z.first()?], [x, y, *z.last()?]];
            Some([axis; 2])
        }
        _ => None,
    }
}

fn ink(app: &App, member: &Contour) -> Color32 {
    if app.is_selected(member.id) {
        Color32::YELLOW
    } else {
        app.object_ink(member.id, member.kind)
    }
}

pub(super) fn paint_plan(app: &App, painter: &egui::Painter, rect: Rect, camera: Camera) {
    for c in released_bars(app) {
        let Some(ends) = end_segments(app, c) else {
            continue;
        };
        let mut previous = None;
        for (end, &mask) in c.placement.beam_releases.iter().enumerate() {
            let [x, y, _] = ends[end][end];
            let at = camera.screen([x, y], rect);
            if mask != 0 && previous != Some(at) && rect.expand(RADIUS).contains(at) {
                painter.circle(
                    at,
                    RADIUS,
                    app.canvas_background(),
                    Stroke::new(STROKE, ink(app, c)),
                );
                previous = Some(at);
            }
        }
    }
}

fn projected_end(
    app: &App,
    c: &Contour,
    segment: [[f64; 3]; 2],
    end: usize,
    project: &impl Fn([f64; 3]) -> (Pos2, f64),
    circle: &[egui::Vec2],
) -> Option<(Pos2, f64)> {
    let mut xyz = segment[end];
    let faces;
    if c.kind == Kind::Beam {
        let offset = c.placement.rigid_yz_mm;
        if let Some([_, y, z]) = beam_diagrams::frame(segment, c.column_angle) {
            xyz = std::array::from_fn(|i| xyz[i] + offset[0] * y[i] + offset[1] * z[i]);
        }
        faces = if app.drawing_visibility.beam_extents {
            app.support_height.beams.get(&c.id).and_then(|section| {
                spatial_world::beam_box(segment, section, c.column_angle, offset)
            })
        } else {
            None
        };
    } else {
        faces = if app.drawing_visibility.support_extents {
            app.support_height.columns.get(&c.id).map(|section| {
                let corners = crate::plan_trace::columns::section_corners(c, section);
                let [a, b] = segment.map(|p| corners.map(|[x, y]| [x, y, p[2]]));
                spatial_world::prism_faces(a, b)
            })
        } else {
            None
        };
    }
    let (at, depth) = project(xyz);
    if !spatial_depth::point_visible(at, depth) {
        return None;
    }
    // Project the symbol onto the near side of its own solid at the same screen position.
    let mut front = depth;
    if let Some(faces) = faces {
        let positions = std::iter::once(at).chain(circle.iter().map(|&p| at + p * RADIUS));
        for face in faces {
            let [a, b, c, d] = face.map(project);
            for triangle in [[a, b, c], [a, c, d]] {
                for point in positions.clone() {
                    if let Some((_, depth)) = spatial_results::pick_triangle(point, triangle) {
                        front = front.max(depth);
                    }
                }
            }
        }
    }
    Some((at, front))
}

pub(super) fn paint_spatial(
    app: &App,
    painter: &egui::Painter,
    rect: Rect,
    project: &impl Fn([f64; 3]) -> (Pos2, f64),
    depth_points: &[(Pos2, f64)],
) {
    let mut bars = released_bars(app).peekable();
    if bars.peek().is_none() {
        return;
    }
    let mut builder = spatial_depth::Builder::new(rect, depth_points);
    let circle: [egui::Vec2; 16] = std::array::from_fn(|i| {
        let (sin, cos) = (i as f32 * std::f32::consts::TAU / 16.).sin_cos();
        egui::vec2(cos, sin)
    });
    for c in bars {
        let Some(ends) = end_segments(app, c) else {
            continue;
        };
        let solid = app.canvas_background();
        let color = ink(app, c);
        for (end, &mask) in c.placement.beam_releases.iter().enumerate() {
            if mask == 0 {
                continue;
            }
            let Some((at, depth)) = projected_end(app, c, ends[end], end, project, &circle) else {
                continue;
            };
            if !depth.is_finite() || !rect.expand(RADIUS).contains(at) {
                continue;
            }
            const BIAS: f32 = 0.00002;
            for (&a, &b) in circle.iter().zip(circle.iter().cycle().skip(1)) {
                let [u, v] = [a, b].map(|p| (at + p * (RADIUS - STROKE), depth));
                let [s, t] = [a, b].map(|p| (at + p * RADIUS, depth));
                builder.triangle([(at, depth), u, v], solid, BIAS);
                builder.triangle([u, s, t], color, BIAS);
                builder.triangle([u, t, v], color, BIAS);
            }
        }
    }
    if !builder.vertices.is_empty() {
        spatial_depth::paint_layer(
            painter,
            rect,
            std::sync::Arc::new(builder.vertices),
            spatial_depth::Layer::Hinges,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_symbols_follow_release_masks_and_source_member_visibility() {
        let mut app = App::new_project();
        let mut member = |id, kind: &str, points: &[Point], masks: [u8; 2]| {
            let mut c: Contour = serde_json::from_value(serde_json::json!({
                "id": id, "kind": kind, "points": points,
                "support_open": true, "curves": []
            }))
            .unwrap();
            c.placement.beam_releases = masks;
            app.contours.push(c);
        };
        member(1, "Beam", &[[0., 0.], [700., 100.], [1500., 600.]], [0, 48]);
        member(2, "Column", &[[1600., 0.]], [8, 8]);
        member(3, "Beam", &[[0., 900.], [1500., 900.]], [0, 0]);
        app.contours[0].placement.beam_z_mm = Some(vec![100., 200., 400.]);
        let ends = end_segments(&app, &app.contours[0]).unwrap();
        assert_eq!(ends[0][0], [0., 0., 100.]);
        assert_eq!(ends[1][1], [1500., 600., 400.]);
        let column = end_segments(&app, &app.contours[1]).unwrap();
        assert!(column[0][0][2] < column[1][1][2]);

        let camera = Camera {
            center: [750., 450.],
            zoom: 0.2,
            ..Default::default()
        };
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(600., 500.));
        let ctx = egui::Context::default();
        let circles = |app: &App| {
            crate::plan_trace::headless::pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ctx| {
                    let painter =
                        egui::Painter::new(ctx.clone(), egui::LayerId::background(), rect);
                    paint_plan(app, &painter, rect, camera);
                },
            )
            .shapes
            .into_iter()
            .filter_map(|shape| {
                if let egui::Shape::Circle(circle) = shape.shape {
                    Some(circle.center)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
        };
        let beam_end = camera.screen([1500., 600.], rect);
        assert_eq!(circles(&app), [beam_end, camera.screen([1600., 0.], rect)]);
        app.drawing_visibility.columns = false;
        assert_eq!(circles(&app), [beam_end]);
        app.drawing_visibility.beam = false;
        assert!(circles(&app).is_empty());
    }
}
