//! SP 20.13330.2016, 11.1.3–11.1.6, amendments 1–6. Mean component only.
//! User reference: extra/wind_load/wind_load.py; exact integration replaces its 0.2 m grid.
use super::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Terrain {
    A,
    #[default]
    B,
    C,
}
impl Terrain {
    pub fn constants(self) -> (f64, f64, f64) {
        match self {
            Self::A => (0.75, 1., 0.15),
            Self::B => (0.5, 0.65, 0.2),
            Self::C => (0.4, 0.4, 0.25),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
    pub fn k(self, z: f64) -> f64 {
        let (low, k10, alpha) = self.constants();
        if z <= 5. {
            low
        } else if z <= 10. {
            low + (k10 - low) * (z - 5.) / 5.
        } else {
            k10 * (z / 10.).powf(2. * alpha)
        }
    }
    fn primitive(self, z: f64) -> f64 {
        let (low, k10, alpha) = self.constants();
        if z <= 5. {
            return low * z;
        }
        let v = z.min(10.) - 5.;
        let base = low * 5. + low * v + (k10 - low) * v * v / 10.;
        if z <= 10. {
            base
        } else {
            let p = 1. + 2. * alpha;
            base + k10 / 10_f64.powf(2. * alpha) * (z.powf(p) - 10_f64.powf(p)) / p
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Structure {
    Tower,
    #[default]
    Building,
}
impl Structure {
    pub fn ze(self, h: f64, d: f64, z: f64) -> f64 {
        if self == Self::Tower {
            z
        } else if h <= d || z >= h - d {
            h
        } else if h <= 2. * d || z <= d {
            d
        } else {
            z
        }
    }
}
pub(super) const REGIONS: [(&str, f64); 8] = [
    ("Ia", 0.17),
    ("I", 0.23),
    ("II", 0.30),
    ("III", 0.38),
    ("IV", 0.48),
    ("V", 0.60),
    ("VI", 0.73),
    ("VII", 0.85),
];

/// Integrate w0*k(ze)*c over a tributary band, in kN/m. Split every discontinuity exactly.
pub(super) fn integral(s: &Settings, h: f64, d: f64, a: f64, b: f64) -> f64 {
    let mut cuts = vec![a, b];
    cuts.extend([5., 10., d, h - d].into_iter().filter(|x| *x > a && *x < b));
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-10);
    let sum: f64 = cuts
        .windows(2)
        .map(|w| {
            let mid = (w[0] + w[1]) / 2.;
            if s.structure == Structure::Tower || h > 2. * d && mid > d && mid < h - d {
                s.terrain.primitive(w[1]) - s.terrain.primitive(w[0])
            } else {
                (w[1] - w[0]) * s.terrain.k(s.structure.ze(h, d, mid))
            }
        })
        .sum();
    sum * REGIONS[s.region].1 * s.coefficient
}
