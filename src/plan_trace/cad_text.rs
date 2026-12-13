//! CAD text stays in its source plane. A fixed font size avoids generating a
//! fresh font/galley cache for every zoom level; only mesh positions change.
use super::{geometry::Point, import::Label};
use eframe::egui::{self, Color32, Pos2, Rect};
const EM: f32 = 64.;
pub(super) fn paint(
    painter: &egui::Painter,
    rect: Rect,
    label: &Label,
    color: Color32,
    project: impl Fn(Point) -> Pos2,
) {
    if label.text.is_empty() {
        return;
    }
    let [x, y] = label.axes();
    if x.iter().chain(y.iter()).any(|n| !n.is_finite()) {
        return;
    }
    let anchor = project(label.point);
    let screen_x = project([label.point[0] + x[0], label.point[1] + x[1]]) - anchor;
    let screen_y = project([label.point[0] + y[0], label.point[1] + y[1]]) - anchor;
    if !anchor.is_finite() || screen_x.length() < 0.05 || screen_y.length() < 0.2 {
        return;
    }
    let corners = label.bounds().map(&project);
    let mut bounds = Rect::NOTHING;
    for p in corners {
        bounds.extend_with(p);
    }
    if !bounds.expand(8.).intersects(rect) {
        return;
    }
    let wrap = label
        .wrap_em
        .filter(|w| w.is_finite() && *w > 0.)
        .map_or(f32::INFINITY, |w| (w as f32 * EM).clamp(1., 1e7));
    let galley = painter.layout(
        label.text.clone(),
        egui::FontId::proportional(EM),
        Color32::WHITE,
        wrap,
    );
    let pivot = galley.size() * egui::vec2(label.anchor[0], label.anchor[1]);
    // Keep font UVs in texels until egui tessellates the complete frame. The
    // atlas may still grow when later labels introduce new glyphs.
    let mut drawn = (*galley).clone();
    drawn.mesh_bounds = Rect::NOTHING;
    for placed in &mut drawn.rows {
        let offset = placed.pos.to_vec2();
        placed.pos = egui::Pos2::ZERO;
        let row = std::sync::Arc::make_mut(&mut placed.row);
        let mut bounds = Rect::NOTHING;
        for vertex in &mut row.visuals.mesh.vertices {
            let local = vertex.pos.to_vec2() + offset - pivot;
            vertex.pos = (screen_x * (local.x / EM) - screen_y * (local.y / EM)).to_pos2();
            vertex.color = color;
            bounds.extend_with(vertex.pos);
        }
        row.visuals.mesh_bounds = bounds;
        drawn.mesh_bounds = drawn.mesh_bounds.union(bounds);
    }
    drawn.rect = drawn.mesh_bounds;
    painter.add(egui::epaint::TextShape::new(
        anchor,
        std::sync::Arc::new(drawn),
        color,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirrored_wrapped_text_uses_source_plane_and_deferred_font_uvs() {
        let ctx = egui::Context::default();
        let label = Label {
            layer: "T".into(),
            anchor: [0.5, 0.5],
            width_factor: 1.,
            point: [200., 200.],
            text: "Текст\nстрока".into(),
            height: 40.,
            angle: 0.,
            color: super::super::source_dxf::Color::Rgb(0x123456),
            axes: Some([[-80., 20.], [20., 40.]]),
            wrap_em: Some(5.),
        };
        let output = crate::plan_trace::headless::ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                ..Default::default()
            },
            |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    paint(
                        ui.painter(),
                        ui.max_rect(),
                        &label,
                        Color32::from_rgb(18, 52, 86),
                        |p| Pos2::new(p[0] as f32, 600. - p[1] as f32),
                    );
                    // More glyphs may grow the font atlas after the CAD text shape.
                    let _ = ui.painter().layout_no_wrap(
                        "ABCDEFGHIJKLMNOPQRSTUVWXYZЁЖ汉字".into(),
                        egui::FontId::proportional(EM),
                        Color32::WHITE,
                    );
                });
            },
        );
        let text = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == label.text => Some(t),
                _ => None,
            })
            .unwrap();
        assert_eq!(text.angle, 0.);
        let v = &text.galley.rows[0].visuals.mesh.vertices;
        assert!(v[0].pos.x > v[1].pos.x, "mirrored baseline was lost");
        for p in ctx.tessellate(output.shapes, output.pixels_per_point) {
            if let egui::epaint::Primitive::Mesh(m) = p.primitive {
                for v in m.vertices {
                    assert!(v.pos.is_finite());
                    assert!((0. ..=1.).contains(&v.uv.x) && (0. ..=1.).contains(&v.uv.y));
                }
            }
        }
    }
}
