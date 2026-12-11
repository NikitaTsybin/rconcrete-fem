use super::*;
use crate::plan_trace::import::Label;

pub(super) fn label(
    source: &dwg::Drawing,
    instance: &dwg::PlacedPrimitive,
    unit: f64,
    layer: String,
    ink: Color,
    drawing: &mut Drawing,
) -> Result<Option<Label>, String> {
    let mut builder = Shape::new(instance.transform, unit);
    let (origin, x, y, raw, anchor, wrap) = match instance.source {
        PrimitiveRef::Text(i) => {
            let t = &source.texts[i];
            let ocs = checked(Ocs::new(t.extrusion))?;
            let origin = checked(if t.horizontal != 0 || t.vertical != 0 {
                t.world_alignment()
            } else {
                t.world_insertion()
            })?;
            let (s, c) = t.rotation.sin_cos();
            let sx = if t.generation & 2 != 0 { -1. } else { 1. };
            let sy = if t.generation & 4 != 0 { -1. } else { 1. };
            let x = checked(ocs.to_world([
                c * t.height * t.width_factor * sx,
                s * t.height * t.width_factor * sx,
                0.,
            ]))?;
            let shear = t.oblique.tan();
            let y = checked(ocs.to_world([
                (c * shear - s) * t.height * sy,
                (s * shear + c) * t.height * sy,
                0.,
            ]))?;
            let anchor = [
                match t.horizontal {
                    1 | 4 => 0.5,
                    2 => 1.,
                    _ => 0.,
                },
                match t.vertical {
                    2 => 0.5,
                    3 => 0.,
                    _ => 1.,
                },
            ];
            if matches!(t.horizontal, 3 | 5) {
                warn(
                    drawing,
                    "DWG TEXT: выравнивание Fit/Aligned показано приближённо",
                );
            }
            (origin, x, y, checked(t.text.to_utf8())?, anchor, None)
        }
        PrimitiveRef::MText(i) => {
            let t = &source.mtexts[i];
            let n = checked(Ocs::new(t.extrusion))?.z;
            let length = t.x_axis.iter().map(|v| v * v).sum::<f64>().sqrt();
            if length < 1e-12 {
                return Err("DWG MTEXT: нулевая ось текста".into());
            }
            let x = t.x_axis.map(|v| v / length * t.height);
            let y = [
                n[1] * x[2] - n[2] * x[1],
                n[2] * x[0] - n[0] * x[2],
                n[0] * x[1] - n[1] * x[0],
            ];
            let attach = (t.attachment as usize).clamp(1, 9) - 1;
            if t.background_flags.is_some_and(|f| f != 0) {
                warn(drawing, "DWG MTEXT: фоновая маска не воспроизводится");
            }
            if (t.line_spacing_factor - 1.).abs() > 1e-6 {
                warn(
                    drawing,
                    "DWG MTEXT: межстрочный интервал показан приближённо",
                );
            }
            if t.direction != 1 && t.direction != 5 {
                warn(
                    drawing,
                    "DWG MTEXT: специальное направление письма не воспроизводится",
                );
            }
            if t.r2018_layout.is_some() {
                warn(
                    drawing,
                    "DWG MTEXT: аннотативные масштабы/колонки показаны одним текстовым блоком",
                );
            }
            (
                t.insertion,
                x,
                y,
                checked(t.text.to_utf8())?,
                [(attach % 3) as f32 * 0.5, (attach / 3) as f32 * 0.5],
                (t.rectangle_width > 0.).then_some(t.rectangle_width / t.height),
            )
        }
        _ => unreachable!(),
    };
    let value = checked(dwg::plain_text::normalize(&raw, &Default::default()))?;
    if value.text.is_empty() {
        return Ok(None);
    }
    for (kind, count) in value.warnings {
        *drawing
            .skipped
            .entry(format!(
                "DWG: {}",
                match kind {
                    dwg::plain_text::Warning::FormattingOmitted(c) =>
                        format!("встроенное оформление текста \\{c} отображено упрощённо"),
                    dwg::plain_text::Warning::UnknownEscape(c) =>
                        format!("неизвестная команда текста \\{c} сохранена буквально"),
                    dwg::plain_text::Warning::UnknownPercent(c) =>
                        format!("неизвестная последовательность текста %%{c} сохранена буквально"),
                    dwg::plain_text::Warning::StackFlattened =>
                        "дробь в тексте показана в одну строку".into(),
                    dwg::plain_text::Warning::ComplexStackPreserved =>
                        "сложная дробь в тексте сохранена как исходная команда".into(),
                }
            ))
            .or_default() += count;
    }
    let point = builder.point(origin)?;
    let x = builder.point(std::array::from_fn(|i| origin[i] + x[i]))?;
    let y = builder.point(std::array::from_fn(|i| origin[i] + y[i]))?;
    let x = [x[0] - point[0], x[1] - point[1]];
    let y = [y[0] - point[0], y[1] - point[1]];
    let width = x[0].hypot(x[1]);
    let height = y[0].hypot(y[1]);
    if width < 1e-8 || height < 1e-8 || (x[0] * y[1] - x[1] * y[0]).abs() < 1e-12 * width * height {
        warn(drawing, "DWG: вырожденная XY-проекция текста пропущена");
        return Ok(None);
    }
    if builder.projected_z {
        warn(drawing, "DWG: тексты с Z спроецированы на XY");
    }
    warn(drawing, "DWG: CAD-шрифты отображаются шрифтом приложения");
    Ok(Some(Label {
        layer,
        anchor,
        width_factor: width / height,
        point,
        text: value.text,
        height,
        angle: x[1].atan2(x[0]),
        color: ink,
        axes: Some([x, y]),
        wrap_em: wrap,
    }))
}
