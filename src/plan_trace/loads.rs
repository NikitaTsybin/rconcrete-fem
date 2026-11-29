#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum LoadType {
    Permanent,
    SelfWeight,
    LongTerm,
    Temporary,
}
impl LoadType {
    pub const ALL: [Self; 4] = [
        Self::Permanent,
        Self::SelfWeight,
        Self::LongTerm,
        Self::Temporary,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Permanent => "Постоянное",
            Self::SelfWeight => "Собств. вес",
            Self::LongTerm => "Длительное",
            Self::Temporary => "Временное",
        }
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct LoadCase {
    pub id: u64,
    pub name: String,
    pub kind: LoadType,
    pub gamma_f: f64,
    pub gamma_l: f64,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Debug)]
pub enum ForceUnits {
    TonForce,
    KiloNewton,
}
impl ForceUnits {
    pub fn label(self) -> &'static str {
        match self {
            Self::TonForce => "тс",
            Self::KiloNewton => "кН",
        }
    }
    pub fn intensity_label(self, dimension: u8) -> String {
        match dimension {
            0 => self.label().into(),
            1 => format!("{}/м", self.label()),
            3 => format!("{}·м", self.label()),
            _ => format!("{}/м²", self.label()),
        }
    }
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Magnitude {
    pub value: f64,
    pub units: ForceUnits,
}
impl Magnitude {
    pub fn in_units(self, units: ForceUnits, g: f64) -> f64 {
        if self.units == units {
            return self.value;
        }
        match self.units {
            ForceUnits::TonForce => self.value * g,
            ForceUnits::KiloNewton => self.value / g,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gravity_is_applied_to_original_ton_force_values_without_unit_switch_drift() {
        let tons = Magnitude {
            value: 2.,
            units: ForceUnits::TonForce,
        };
        assert_eq!(tons.in_units(ForceUnits::KiloNewton, 10.), 20.);
        assert!((tons.in_units(ForceUnits::KiloNewton, 9.81) - 19.62).abs() < 1e-10);
        let force = Magnitude {
            value: 20.,
            units: ForceUnits::KiloNewton,
        };
        assert_eq!(force.in_units(ForceUnits::TonForce, 10.), 2.);
        assert_eq!(tons.in_units(ForceUnits::TonForce, 9.81), 2.);
        assert_eq!(force.in_units(ForceUnits::KiloNewton, 9.81), 20.);
    }
}
pub(super) const MESH_CONSTRAINT_LABEL: &str = "Учитывать в триангуляции";
pub(super) const MESH_CONSTRAINT_HELP: &str = "Учитывать границы нагрузки при триангуляции. Для площадной — также границы её отверстий, для сосредоточенной — узел. Сетка общая для всех загружений.";

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Default, PartialEq, Debug)]
pub enum Direction {
    X,
    Y,
    #[default]
    Z,
    NormalXoy,
}
impl Direction {
    pub fn index(self) -> usize {
        self as usize
    }
    pub fn label(self, moment: bool) -> &'static str {
        if self == Self::NormalXoy {
            return "n(XOY)";
        }
        if moment {
            ["Mx", "My", "Mz"][self.index()]
        } else {
            ["X", "Y", "Z"][self.index()]
        }
    }
    pub fn line_force(self, value: f64, a: [f64; 2], b: [f64; 2]) -> [f64; 3] {
        if self != Self::NormalXoy {
            return self.force(value);
        }
        let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        let length = dx.hypot(dy);
        if length == 0. {
            [0.; 3]
        } else {
            [-dy / length * value, dx / length * value, 0.]
        }
    }

    pub fn force(self, value: f64) -> [f64; 3] {
        let mut vector = [0.; 3];
        if self == Self::NormalXoy {
            return vector;
        }
        vector[self.index()] = if self == Self::Z { -value } else { value };
        vector
    }
}
#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq, Debug)]
pub struct LoadData {
    #[serde(default)]
    pub direction: Direction,
    #[serde(default)]
    pub moment: bool,
    #[serde(default)]
    pub additive: bool,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mesh_constraint: bool,
    pub case_id: u64,
    pub magnitude: Magnitude,
    pub closed: bool,
}

pub(super) fn paint_plan_z_force(
    painter: &eframe::egui::Painter,
    at: eframe::egui::Pos2,
    value: f64,
    color: eframe::egui::Color32,
) {
    use eframe::egui::{vec2, Stroke};
    if value == 0. || !value.is_finite() || !painter.clip_rect().expand(8.).contains(at) {
        return;
    }
    painter.circle_stroke(at, 7., Stroke::new(1.7_f32, color));
    if value > 0. {
        for sign in [-1., 1.] {
            painter.line_segment(
                [at + vec2(-4.5, sign * 4.5), at + vec2(4.5, -sign * 4.5)],
                Stroke::new(1.5_f32, color),
            );
        }
    } else {
        painter.circle_filled(at, 2.3, color);
    }
}

pub(super) fn paint_plan_z_line(
    painter: &eframe::egui::Painter,
    a: eframe::egui::Pos2,
    b: eframe::egui::Pos2,
    value: f64,
    color: eframe::egui::Color32,
    width: f32,
) {
    use eframe::egui::Stroke;
    let length = a.distance(b);
    if !length.is_finite() || length < 0.001 {
        return;
    }
    if value == 0. {
        painter.line_segment([a, b], Stroke::new(width, color));
        return;
    }
    let direction = (b - a) / length;
    for [lo, hi] in [[8., length * 0.5 - 8.], [length * 0.5 + 8., length - 8.]] {
        if hi > lo {
            painter.line_segment(
                [a + direction * lo, a + direction * hi],
                Stroke::new(width, color),
            );
        }
    }
    for t in [0., 0.5, 1.] {
        paint_plan_z_force(painter, a.lerp(b, t), value, color);
    }
}

pub(super) fn paint_plan_moment(
    painter: &eframe::egui::Painter,
    at: eframe::egui::Pos2,
    axis: usize,
    value: f64,
    project: impl Fn([f64; 2]) -> eframe::egui::Pos2,
    color: eframe::egui::Color32,
    label: bool,
) {
    use eframe::egui::{vec2, Align2, FontId, Shape, Stroke};
    if !value.is_finite() || !painter.clip_rect().expand(55.).contains(at) {
        return;
    }
    let origin = project([0., 0.]);
    let x = (project([1., 0.]) - origin).normalized();
    let y = (project([0., 1.]) - origin).normalized();
    let sign = if value < 0. { -1. } else { 1. };
    let head = |tip: eframe::egui::Pos2, direction: eframe::egui::Vec2| {
        let n = vec2(-direction.y, direction.x);
        painter.add(Shape::convex_polygon(
            vec![
                tip,
                tip - direction * 6. + n * 3.,
                tip - direction * 6. - n * 3.,
            ],
            color,
            Stroke::NONE,
        ));
    };
    if axis == 2 {
        let arc = (0..=24)
            .map(|i| {
                let a = sign * (0.4 + i as f32 / 24. * std::f32::consts::TAU * 0.82);
                at + (x * a.cos() + y * a.sin()) * 12.
            })
            .collect::<Vec<_>>();
        let last = arc[24];
        let direction = (last - arc[23]).normalized();
        painter.add(Shape::line(arc, Stroke::new(2_f32, color)));
        head(last, direction);
    } else {
        let direction = if axis == 0 { x } else { y } * sign;
        painter.line_segment([at - direction * 30., at], Stroke::new(2_f32, color));
        head(at, direction);
        head(at - direction * 8., direction);
    }
    if label {
        painter.text(
            at + vec2(23., 15.),
            Align2::LEFT_CENTER,
            ["Mx", "My", "Mz"][axis],
            FontId::proportional(12.),
            color,
        );
    }
}
impl LoadCase {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            name: format!("Загружение {id}"),
            kind: LoadType::Permanent,
            gamma_f: 1.,
            gamma_l: 1.,
        }
    }
    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            format!("Загружение {}", self.id)
        } else {
            self.name.clone()
        }
    }
}
