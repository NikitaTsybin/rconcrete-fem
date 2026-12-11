//! Creation-time projections; completed dimensions retain explicit world endpoints/offsets.
use eframe::egui::{Pos2, Vec2};

#[derive(Clone, Copy, Default)]
pub(crate) struct AxisLocks([bool; 3]);
impl AxisLocks {
    pub fn get(self, axis: usize) -> bool {
        self.0[axis]
    }
    pub fn count(self) -> usize {
        self.0.iter().filter(|v| **v).count()
    }
    pub fn set(&mut self, axis: usize, locked: bool) -> bool {
        let mut next = self.0;
        next[axis] = locked;
        if next.iter().all(|v| *v) {
            return false;
        }
        self.0 = next;
        true
    }
    pub fn project(self, first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| if self.0[i] { first[i] } else { second[i] })
    }
    pub(super) fn normal(self) -> Option<usize> {
        // With two locked components keep the dimension line in a stable plane.
        // Z takes priority for building plans; XY-locked vertical dimensions use YZ.
        [2, 0, 1].into_iter().find(|&i| self.0[i])
    }
    pub fn plane_point(self, first: [f64; 3], mut point: [f64; 3]) -> [f64; 3] {
        if let Some(axis) = self.normal() {
            point[axis] = first[axis];
        }
        point
    }
    pub fn world_on_plane(
        self,
        first: [f64; 3],
        pointer: Pos2,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
    ) -> Option<[f64; 3]> {
        let normal = self.normal()?;
        let axes = match normal {
            0 => [1, 2],
            1 => [0, 2],
            _ => [0, 1],
        };
        let origin = project(first).0;
        let screen = axes.map(|i| {
            let mut p = first;
            p[i] += 1000.;
            (project(p).0 - origin) / 1000.
        });
        let det = screen[0].x * screen[1].y - screen[0].y * screen[1].x;
        if !det.is_finite()
            || det.abs() < 1e-20
            || det.abs() < screen[0].length() * screen[1].length() * 1e-4
        {
            return None;
        }
        let p = pointer - origin;
        let mut out = first;
        out[axes[0]] += f64::from((p.x * screen[1].y - p.y * screen[1].x) / det);
        out[axes[1]] += f64::from((screen[0].x * p.y - screen[0].y * p.x) / det);
        out.iter().all(|x| x.is_finite()).then_some(out)
    }
    pub fn label(self, spatial: bool) -> &'static str {
        if !spatial {
            return match (self.0[0], self.0[1]) {
                (false, false) => "Плоскость XY",
                (true, false) => "Вдоль Y · плоскость XY",
                (false, true) => "Вдоль X · плоскость XY",
                (true, true) => "Вдоль Z · переключитесь в 3D",
            };
        }
        match self.0 {
            [false, false, false] => "Пространственный размер",
            [true, false, false] => "Плоскость YZ",
            [false, true, false] => "Плоскость XZ",
            [false, false, true] => "Плоскость XY",
            [true, true, false] => "Вдоль Z · плоскость YZ",
            [true, false, true] => "Вдоль Y · плоскость XY",
            [false, true, true] => "Вдоль X · плоскость XY",
            _ => unreachable!("three locked coordinates are rejected by set"),
        }
    }
    pub fn shift(
        self,
        ends: [[f64; 3]; 2],
        pointer: Pos2,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
    ) -> [f64; 3] {
        self.shift_in_view(ends, pointer, project, None)
    }
    pub fn shift_in_view(
        self,
        ends: [[f64; 3]; 2],
        pointer: Pos2,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        view_normal: Option<[f64; 3]>,
    ) -> [f64; 3] {
        let a = project(ends[0]).0;
        let b = project(ends[1]).0;
        if let Some(axis) = self.normal() {
            let d: [f64; 3] = std::array::from_fn(|i| ends[1][i] - ends[0][i]);
            let mut n = [0.; 3];
            n[axis] = 1.;
            if self.count() == 2 {
                if let Some(normal) = view_normal {
                    n = normal;
                }
            }
            let v = [
                n[1] * d[2] - n[2] * d[1],
                n[2] * d[0] - n[0] * d[2],
                n[0] * d[1] - n[1] * d[0],
            ];
            let length = v[0].hypot(v[1]).hypot(v[2]);
            if length <= 1e-6 || !length.is_finite() {
                return [0.; 3];
            }
            let v = v.map(|x| x / length);
            let screen = project(std::array::from_fn(|i| ends[0][i] + v[i] * 1000.)).0 - a;
            let norm = screen.length_sq();
            if norm <= 1e-20 || !norm.is_finite() {
                return [0.; 3];
            }
            let offset = f64::from((pointer - (a + (b - a) * 0.5)).dot(screen) / norm) * 1000.;
            return v.map(|x| x * offset);
        }
        // Preserve unrestricted 3D dimensions in the camera-facing plane.
        let d = b - a;
        let normal = if d.length() > 1e-4 {
            eframe::egui::vec2(-d.y, d.x) / d.length()
        } else {
            eframe::egui::vec2(1., 0.)
        };
        let delta = normal * (pointer - (a + d * 0.5)).dot(normal);
        let origin = project([0.; 3]).0;
        let axes: [Vec2; 3] = std::array::from_fn(|i| {
            let mut p = [0.; 3];
            p[i] = 1000.;
            (project(p).0 - origin) / 1000.
        });
        let xx = axes.iter().map(|v| (v.x as f64).powi(2)).sum::<f64>();
        let yy = axes.iter().map(|v| (v.y as f64).powi(2)).sum::<f64>();
        let xy = axes.iter().map(|v| v.x as f64 * v.y as f64).sum::<f64>();
        let det = xx * yy - xy * xy;
        if det <= 1e-30 {
            return [0.; 3];
        }
        let u = (yy * delta.x as f64 - xy * delta.y as f64) / det;
        let v = (xx * delta.y as f64 - xy * delta.x as f64) / det;
        axes.map(|a| a.x as f64 * u + a.y as f64 * v)
    }
}
