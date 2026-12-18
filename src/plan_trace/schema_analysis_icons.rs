use super::Mode;
use crate::plan_trace::app::ICON_BUTTON_SIZE;
use eframe::egui::{self, vec2, Color32, Pos2, Rect, Shape, Stroke};

pub(super) fn button(ui: &mut egui::Ui, mode: Option<Mode>, selected: bool) -> bool {
    let label = mode.map_or("Диагностика", Mode::ribbon_label);
    let hint = match mode {
        None => "Проверить геометрию, стыки и пересечения нагрузок",
        Some(Mode::Lengths) => "Показать, у каких стен и колонн включён расчёт длин",
        Some(mode) => mode.label(),
    };
    ui.allocate_ui_with_layout(
        vec2(88., 54.),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            ui.set_width(88.);
            let response = ui.add(
                egui::Button::new("")
                    .min_size(egui::Vec2::splat(ICON_BUTTON_SIZE))
                    .selected(selected),
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, selected, label)
            });
            paint(ui, response.rect, mode);
            ui.label(label);
            response.on_hover_text(hint).clicked()
        },
    )
    .inner
}

fn paint(ui: &egui::Ui, rect: Rect, mode: Option<Mode>) {
    let (cyan, amber, mint, violet) = if ui.visuals().dark_mode {
        (
            [94, 213, 241],
            [255, 180, 65],
            [117, 225, 167],
            [194, 158, 247],
        )
    } else {
        ([14, 109, 144], [156, 87, 3], [30, 123, 69], [107, 65, 165])
    };
    let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    let (cyan, amber, mint, violet) = (rgb(cyan), rgb(amber), rgb(mint), rgb(violet));
    let p = ui.painter_at(rect);
    let at = |x, y| rect.center() + vec2(x, y);
    let stroke = |ink| Stroke::new(1.6_f32, ink);
    let path = |points: &[(f32, f32)], ink| {
        p.add(Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke(ink),
        ));
    };
    let panel = |points: &[(f32, f32)], ink: Color32| {
        p.add(Shape::convex_polygon(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            ink.gamma_multiply(0.25),
            stroke(ink),
        ));
    };
    let arrow = |from: Pos2, to: Pos2, ink| {
        let d = (to - from).normalized();
        let n = vec2(-d.y, d.x);
        p.line_segment([from, to], stroke(ink));
        p.add(Shape::line(
            vec![to - 3.6 * d + 2.5 * n, to, to - 3.6 * d - 2.5 * n],
            stroke(ink),
        ));
    };

    match mode {
        None => {
            path(
                &[
                    (-12., 6.),
                    (-7., -9.),
                    (8., -9.),
                    (4., 6.),
                    (-12., 6.),
                    (-2., 0.),
                    (-7., -9.),
                ],
                cyan,
            );
            let center = at(5., 2.);
            p.circle_filled(center, 5.2, ui.visuals().widgets.inactive.bg_fill);
            p.circle_stroke(center, 5.2, stroke(amber));
            p.line_segment([at(9., 6.), at(13., 10.)], Stroke::new(2.2_f32, amber));
        }
        Some(Mode::ElementArea) => {
            panel(&[(-12., 9.), (-7., -9.), (12., -9.), (7., 9.)], cyan);
            for x in [-10., -4., 2.] {
                path(&[(x, 8.), (x + 7., -8.)], amber);
            }
        }
        Some(Mode::BarLength | Mode::MinEdge) => {
            path(&[(-12., 5.), (12., -7.)], cyan);
            for (x, y) in [(-12., 5.), (12., -7.)] {
                p.circle_filled(at(x, y), 2.8, mint);
            }
            arrow(at(3., 5.), at(-8., 10.5), amber);
            arrow(at(3., 5.), at(14., -0.5), amber);
        }
        Some(Mode::Thickness) => {
            panel(&[(-12., 2.), (4., 2.), (4., 8.), (-12., 8.)], cyan);
            panel(&[(4., 2.), (12., -6.), (12., 0.), (4., 8.)], cyan);
            panel(&[(-12., 2.), (-4., -6.), (12., -6.), (4., 2.)], mint);
            path(&[(-9., 2.), (-9., 8.)], amber);
            path(&[(-11., 2.), (-7., 2.)], amber);
            path(&[(-11., 8.), (-7., 8.)], amber);
        }
        Some(Mode::Modulus) => {
            path(
                &[
                    (-7., 0.),
                    (-5., -5.),
                    (-2., 5.),
                    (1., -5.),
                    (4., 5.),
                    (6., 0.),
                ],
                cyan,
            );
            arrow(at(-7., 0.), at(-13., 0.), amber);
            arrow(at(6., 0.), at(13., 0.), amber);
            p.text(
                at(0., 9.),
                egui::Align2::CENTER_CENTER,
                "E",
                egui::FontId::proportional(9.),
                mint,
            );
        }
        Some(Mode::Materials) => {
            panel(&[(-11., -6.), (5., -11.), (9., 3.), (-7., 8.)], cyan);
            panel(&[(-5., -6.), (12., -6.), (12., 10.), (-5., 10.)], amber);
            for (x, y) in [(0., -1.), (7., 0.), (3., 5.), (8., 6.)] {
                p.circle_filled(at(x, y), 1.15, amber);
            }
        }
        Some(Mode::Stiffness) => {
            panel(&[(-10., -8.), (10., -8.), (10., 8.), (-10., 8.)], cyan);
            path(&[(-10., 8.), (10., -8.)], amber);
            path(&[(-10., -8.), (10., 8.)], amber);
            for y in [-8., 8.] {
                for x in [-10., 10.] {
                    p.circle_filled(at(x, y), 1.6, cyan);
                }
            }
        }
        Some(Mode::Lengths) => {
            path(&[(-10., -10.), (1., -10.)], cyan);
            path(&[(-10., 10.), (1., 10.)], cyan);
            path(&[(-5., -10.), (-5., 10.)], violet);
            arrow(at(8., 2.), at(8., -10.), amber);
            arrow(at(8., -2.), at(8., 10.), amber);
        }
        Some(Mode::MovementLocks) => {
            path(
                &[
                    (-5., -1.),
                    (-5., -6.),
                    (-3., -9.),
                    (3., -9.),
                    (5., -6.),
                    (5., -1.),
                ],
                cyan,
            );
            let body = Rect::from_min_max(at(-8., -2.), at(8., 10.));
            p.rect_filled(body, 2., amber.gamma_multiply(0.25));
            p.rect_stroke(body, 2., stroke(amber), egui::StrokeKind::Inside);
            p.circle_filled(at(0., 3.5), 1.55, amber);
            path(&[(0., 4.), (0., 7.)], amber);
        }
        Some(Mode::MeshSize) => {
            panel(&[(-12., 6.), (0., -10.), (12., 6.)], cyan);
            path(&[(-6., -2.), (6., -2.)], cyan);
            path(&[(-6., -2.), (0., 6.), (6., -2.)], cyan);
            arrow(at(0., 11.), at(-11., 11.), amber);
            arrow(at(0., 11.), at(11., 11.), amber);
        }
        Some(Mode::Floors) => {
            for (y, ink) in [(7., violet), (0., cyan), (-7., mint)] {
                panel(
                    &[(-12., y + 2.), (-3., y - 3.), (12., y - 3.), (3., y + 2.)],
                    ink,
                );
            }
        }
    }
}
