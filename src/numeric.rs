//! User-entered numbers in the desktop and web editors. Split coordinate
//! pairs and expressions before parsing their individual numeric fields.
use eframe::egui::{self, emath::Numeric};
use std::ops::RangeInclusive;

pub fn parse(raw: &str) -> Option<f64> {
    let text = raw.trim();
    let normalized;
    let text = if text.contains([',', '−']) {
        normalized = text.replace(',', ".").replace('−', "-");
        normalized.as_str()
    } else {
        text
    };
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn parse_widget(text: &str) -> Option<f64> {
    // DragValue also accepts spaces between digit groups, including thin spaces.
    if text.contains(char::is_whitespace) {
        parse(&text.replace(char::is_whitespace, ""))
    } else {
        parse(text)
    }
}

pub fn drag<T: Numeric>(value: &mut T) -> egui::DragValue<'_> {
    let widget = egui::DragValue::new(value);
    if T::INTEGRAL {
        widget
    } else {
        widget.custom_parser(parse_widget)
    }
}

pub fn slider<T: Numeric>(
    value: &mut T,
    range: impl Into<RangeInclusive<T>>,
) -> egui::Slider<'_> {
    let widget = egui::Slider::new(value, range);
    if T::INTEGRAL {
        widget
    } else {
        widget.custom_parser(parse_widget)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_input_accepts_both_separators_and_preserves_egui_formats() {
        for (raw, expected) in [
            ("12,5", 12.5),
            ("12.5", 12.5),
            ("−0,25", -0.25),
            (" 1,2e-3 ", 0.0012),
            (",5", 0.5),
        ] {
            assert_eq!(parse(raw), Some(expected));
            assert_eq!(parse_widget(raw), Some(expected));
        }
        assert_eq!(parse_widget("−1 234,5"), Some(-1234.5));
        for raw in ["", "1,2.3", "1,,2", "2;3", "NaN", "1e999"] {
            assert_eq!(parse_widget(raw), None);
        }
    }
}
