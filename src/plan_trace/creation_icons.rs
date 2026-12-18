//! Creation ribbon glyphs share a 32-unit drawing area and a theme-aware palette.
use super::*;

impl App {
    pub(super) fn creation_button(
        &self,
        ui: &mut egui::Ui,
        kind: Kind,
        enabled: bool,
    ) -> egui::Response {
        let selected = self.mode == Some(kind);
        let response = ui.add_enabled(
            enabled,
            egui::Button::new("")
                .min_size(Vec2::splat(ICON_BUTTON_SIZE))
                .selected(selected),
        );
        let enabled = response.enabled();
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, kind.label())
        });
        let background = if selected {
            ui.visuals().selection.bg_fill
        } else {
            ui.style().interact(&response).weak_bg_fill
        };
        let dark = if background.a() < 128 {
            ui.visuals().dark_mode
        } else {
            let [r, g, b, _] = background.to_array().map(u32::from);
            3 * r + 6 * g + b < 1450
        };
        let ink = |light: [u8; 3], deep: [u8; 3]| {
            if !enabled {
                return if dark {
                    Color32::from_gray(152)
                } else {
                    Color32::from_gray(121)
                };
            }
            let [r, g, b] = if dark { light } else { deep };
            Color32::from_rgb(r, g, b)
        };
        let slab = ink([110, 242, 167], [0, 111, 67]);
        let wall = ink([111, 200, 255], [0, 79, 164]);
        let cyan = ink([95, 232, 243], [0, 98, 117]);
        let amber = ink([255, 199, 85], [146, 71, 0]);
        let violet = ink([211, 171, 255], [100, 47, 158]);
        let white = ink([242, 248, 255], [32, 48, 65]);
        let panel = if dark {
            Color32::from_gray(40)
        } else {
            Color32::from_gray(248)
        };
        let p = ui.painter_at(response.rect);
        let scale = response.rect.width().min(response.rect.height()) / 32.;
        let at = |x: f32, y: f32| response.rect.center() + egui::vec2(x, y) * scale;
        let stroke = |color| Stroke::new(1.75 * scale, color);
        let line = |a, b, color| {
            p.line_segment([a, b], stroke(color));
        };
        let face = |corners: [Pos2; 4], color: Color32, fill: f32| {
            p.add(egui::Shape::convex_polygon(
                corners.to_vec(),
                color.gamma_multiply(fill),
                stroke(color),
            ));
        };
        let node = |a, color| {
            p.circle_filled(a, 2.25 * scale, color);
        };
        match kind {
            Kind::Slab | Kind::Hole => {
                face(
                    [at(-13., 7.), at(-5., -9.), at(13., -9.), at(5., 7.)],
                    slab,
                    0.36,
                );
                p.add(egui::Shape::line(
                    vec![
                        at(-13., 7.),
                        at(-13., 10.),
                        at(5., 10.),
                        at(13., -6.),
                        at(13., -9.),
                    ],
                    stroke(slab),
                ));
                line(at(5., 7.), at(5., 10.), slab);
                if kind == Kind::Hole {
                    p.add(egui::Shape::convex_polygon(
                        vec![at(-6., 3.), at(-2., -5.), at(6., -5.), at(2., 3.)],
                        panel,
                        stroke(amber),
                    ));
                }
            }
            Kind::Support | Kind::WallOpening => {
                face(
                    [at(-12., -7.), at(12., -12.), at(12., 7.), at(-12., 12.)],
                    wall,
                    0.33,
                );
                if kind == Kind::WallOpening {
                    p.add(egui::Shape::convex_polygon(
                        vec![at(-6., -4.), at(6., -6.5), at(6., 4.), at(-6., 6.5)],
                        panel,
                        stroke(amber),
                    ));
                } else {
                    line(at(-12., -7.), at(-9., -10.), wall);
                    line(at(-9., -10.), at(12., -14.), wall);
                }
            }
            Kind::Beam => {
                face(
                    [at(-13., 0.), at(8., -9.), at(13., -6.), at(-8., 3.)],
                    amber,
                    0.38,
                );
                face(
                    [at(-13., 0.), at(-8., 3.), at(-8., 12.), at(-13., 9.)],
                    amber,
                    0.5,
                );
                face(
                    [at(-8., 3.), at(13., -6.), at(13., 3.), at(-8., 12.)],
                    amber,
                    0.25,
                );
            }
            Kind::Column => {
                face(
                    [at(-7., -10.), at(2., -10.), at(2., 13.), at(-7., 13.)],
                    violet,
                    0.4,
                );
                face(
                    [at(2., -10.), at(7., -13.), at(7., 10.), at(2., 13.)],
                    violet,
                    0.18,
                );
                face(
                    [at(-7., -10.), at(-2., -13.), at(7., -13.), at(2., -10.)],
                    violet,
                    0.55,
                );
            }
            Kind::Auxiliary => {
                for t in [-7., 0., 7.] {
                    line(at(t - 2., -t + 2.), at(t + 2., -t - 2.), cyan);
                }
                for end in [at(-11., 11.), at(11., -11.)] {
                    p.rect_filled(
                        Rect::from_center_size(end, Vec2::splat(5. * scale)),
                        1.,
                        amber,
                    );
                }
            }
            Kind::Axis => {
                let center = at(-6., 6.);
                line(center, at(13., -13.), white);
                p.circle_filled(center, 7. * scale, panel);
                p.circle_stroke(center, 7. * scale, stroke(cyan));
                p.text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    "1",
                    egui::FontId::proportional(11. * scale),
                    white,
                );
            }
            Kind::Triangulation => {
                let [a, b, c] = [at(-12., 11.), at(12., -11.), at(12., 11.)];
                let [d, e, f] = [at(0., 0.), at(12., 0.), at(0., 11.)];
                for [u, v] in [[a, c], [b, c], [d, e], [e, f], [f, d]] {
                    p.line_segment([u, v], Stroke::new(1.35 * scale, white));
                }
                p.line_segment([a, b], Stroke::new(2.5 * scale, violet));
                for pt in [a, b, d] {
                    node(pt, amber);
                }
            }
            Kind::Punching => {
                p.circle_stroke(at(0., 0.), 12. * scale, stroke(cyan));
                face(
                    [at(-4., -4.), at(4., -4.), at(4., 4.), at(-4., 4.)],
                    wall,
                    0.55,
                );
                for (x, y) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
                    line(at(7. * x, 7. * y), at(12. * x, 12. * y), cyan);
                    node(at(12. * x, 12. * y), amber);
                }
            }
            Kind::Foundation => {
                face(
                    [at(-13., -4.), at(-7., -12.), at(13., -12.), at(7., -4.)],
                    slab,
                    0.35,
                );
                for x in [-9., -1., 7.] {
                    let points = [
                        (0., -4.),
                        (0., -1.),
                        (-2., 1.),
                        (2., 4.),
                        (-2., 7.),
                        (0., 9.),
                        (0., 12.),
                    ];
                    p.add(egui::Shape::line(
                        points.map(|(dx, y)| at(x + dx, y)).to_vec(),
                        Stroke::new(1.5 * scale, slab),
                    ));
                    line(at(x - 3., 12.), at(x + 3., 12.), white);
                }
            }
            Kind::Space => {
                p.add(egui::Shape::closed_line(
                    vec![
                        at(-12., 12.),
                        at(-12., -12.),
                        at(12., -12.),
                        at(12., 0.),
                        at(0., 0.),
                        at(0., 12.),
                    ],
                    stroke(cyan),
                ));
                node(at(-5., -5.), cyan);
            }
            Kind::Restraint => {
                line(at(-13., -6.), at(13., -6.), wall);
                for x in [-7., 7.] {
                    p.add(egui::Shape::closed_line(
                        vec![at(x, -6.), at(x - 5., 5.), at(x + 5., 5.)],
                        stroke(amber),
                    ));
                    node(at(x, -6.), wall);
                    line(at(x - 5., 9.), at(x + 5., 9.), amber);
                }
            }
            Kind::PointRestraint => {
                p.add(egui::Shape::closed_line(
                    vec![at(0., -9.), at(-11., 7.), at(11., 7.)],
                    stroke(amber),
                ));
                p.circle_filled(at(0., -9.), 3.5 * scale, wall);
                line(at(-13., 11.), at(13., 11.), amber);
            }
            Kind::RigidLink => {
                let corners = [at(-13., 8.), at(-4., 1.), at(13., 1.), at(4., 13.)];
                let center = at(0., 6.);
                face(corners, amber, 0.15);
                for corner in corners {
                    line(corner, center, amber);
                }
                p.line_segment([center, at(0., -12.)], Stroke::new(2.5 * scale, wall));
                node(center, white);
            }
            Kind::MeshRegion => {
                face(
                    [at(-13., -11.), at(13., -11.), at(13., 11.), at(-13., 11.)],
                    violet,
                    0.12,
                );
                for x in [-13., 0.] {
                    line(at(x, -11.), at(x + 13., 0.), violet);
                    line(at(x, 0.), at(x + 13., 11.), violet);
                }
                line(at(0., -11.), at(0., 11.), violet);
                line(at(-13., 0.), at(13., 0.), violet);
                node(at(0., 0.), white);
            }
            // The Loads tab has its own controls.
            Kind::LoadPoint | Kind::LoadLine | Kind::LoadArea | Kind::LoadHole => {}
        }
        response
    }
}
