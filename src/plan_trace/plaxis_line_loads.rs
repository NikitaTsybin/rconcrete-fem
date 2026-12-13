//! PLAXIS permits one LineLoad feature per geometric line.
use super::*;
use rstar::{
    primitives::{GeomWithData, Rectangle},
    RTree, AABB,
};

type Xyz = [f64; 3];
type IndexedLoad = GeomWithData<Rectangle<Xyz>, usize>;
const POSITION_EPS_MM: f64 = 1e-4;

struct Segment {
    ends: [Xyz; 2],
    direction: Xyz,
    length: f64,
}

impl Segment {
    fn new(ends: [Xyz; 2]) -> Result<Self, String> {
        let delta = std::array::from_fn(|i| ends[1][i] - ends[0][i]);
        let length = norm(delta);
        if !length.is_finite() || length == 0. {
            return Err("Некорректные координаты прямого участка PLAXIS".into());
        }
        Ok(Self {
            ends,
            length,
            direction: delta.map(|v| v / length),
        })
    }

    fn bounds(&self) -> AABB<Xyz> {
        let [a, b] = self.ends;
        AABB::from_corners(
            std::array::from_fn(|i| a[i].min(b[i]) - POSITION_EPS_MM),
            std::array::from_fn(|i| a[i].max(b[i]) + POSITION_EPS_MM),
        )
    }

    fn at(&self, distance: f64) -> Xyz {
        if distance == self.length {
            return self.ends[1];
        }
        std::array::from_fn(|i| self.ends[0][i] + self.direction[i] * distance)
    }

    fn overlap(&self, other: &Self) -> Option<[f64; 2]> {
        let project = |point: Xyz| {
            let d: Xyz = std::array::from_fn(|i| point[i] - self.ends[0][i]);
            let t: f64 = (0..3).map(|i| d[i] * self.direction[i]).sum();
            let deviation = norm(std::array::from_fn(|i| d[i] - t * self.direction[i]));
            (deviation <= POSITION_EPS_MM).then_some(t)
        };
        let [a, b] = [project(other.ends[0])?, project(other.ends[1])?];
        let lo = a.min(b).max(0.);
        let hi = a.max(b).min(self.length);
        (hi - lo > POSITION_EPS_MM).then(|| {
            [
                if lo <= POSITION_EPS_MM { 0. } else { lo },
                if self.length - hi <= POSITION_EPS_MM {
                    self.length
                } else {
                    hi
                },
            ]
        })
    }

    fn shared_span(&self, other: &Self) -> Option<([f64; 2], [f64; 2])> {
        Some((self.overlap(other)?, other.overlap(self)?))
    }
}

fn norm(v: Xyz) -> f64 {
    v[0].hypot(v[1]).hypot(v[2])
}

struct LinearLoad {
    segment: Segment,
    intensity: Xyz,
    beam_spans: Vec<[f64; 2]>,
}

pub(super) struct LineLoads {
    loads: Vec<LinearLoad>,
    index: RTree<IndexedLoad>,
}

#[derive(Default)]
struct Intervals(Vec<(f64, Xyz, i32)>);

impl Intervals {
    fn add(&mut self, [start, end]: [f64; 2], intensity: Xyz, covered: bool) {
        let covered = i32::from(covered);
        self.0.push((start, intensity, covered));
        self.0.push((end, intensity.map(|v| -v), -covered));
    }

    fn split(mut self, length: f64, mut intensity: Xyz) -> Vec<([f64; 2], Xyz)> {
        self.0.push((length, [0.; 3], 0));
        self.0.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut pieces = Vec::<([f64; 2], Xyz)>::new();
        let mut start = 0.;
        let mut covered = 0;
        for (at, change, coverage) in self.0 {
            if at - start > POSITION_EPS_MM || (at == length && at > start) {
                let q = if covered != 0 {
                    [0.; 3]
                } else {
                    intensity.map(|v| if v.abs() < 0.5e-9 { 0. } else { v })
                };
                if let Some((range, _)) = pieces.last_mut().filter(|(_, last)| *last == q) {
                    range[1] = at;
                } else {
                    pieces.push(([start, at], q));
                }
                start = at;
            }
            for i in 0..3 {
                intensity[i] += change[i];
            }
            covered += coverage;
        }
        pieces
    }
}

impl LineLoads {
    pub(super) fn collect(
        all: &[Contour],
        heights: &BTreeMap<u64, Vec<f64>>,
        selection: Option<&LoadExport>,
    ) -> Result<Self, String> {
        let mut loads = Vec::new();
        if let Some(selection) = selection {
            for c in all.iter().filter(|c| c.kind == Kind::LoadLine) {
                let Some(l) = &c.load else { continue };
                let Some(&factor) = selection.factors.get(&l.case_id).filter(|f| **f != 0.) else {
                    continue;
                };
                model::validate_candidate(all, c).map_err(|e| format!("Нагрузка {}: {e}", c.id))?;
                let intensity = load_intensity(c.id, l, selection.gravity, factor)?;
                if intensity == 0. {
                    continue;
                }
                let z = heights[&c.id][0];
                let path = c
                    .points
                    .iter()
                    .copied()
                    .chain(c.closed().then(|| c.points[0]));
                let mut previous = None;
                for point in path {
                    let next = [point[0], point[1], z];
                    if let Some(start) = previous.filter(|&p| p != next) {
                        loads.push(LinearLoad {
                            segment: Segment::new([start, next])?,
                            intensity: l.direction.line_force(
                                intensity,
                                [start[0], start[1]],
                                point,
                            ),
                            beam_spans: Vec::new(),
                        });
                    }
                    previous = Some(next);
                }
            }
        }
        let index = RTree::bulk_load(
            loads
                .iter()
                .enumerate()
                .map(|(id, load)| {
                    GeomWithData::new(Rectangle::from_aabb(load.segment.bounds()), id)
                })
                .collect(),
        );
        Ok(Self { loads, index })
    }

    pub(super) fn append_beam(
        &mut self,
        text: &mut String,
        ends: [Xyz; 2],
        material: Option<i64>,
        roll: f64,
    ) -> Result<(usize, usize), String> {
        let beam = Segment::new(ends)?;
        let mut intervals = Intervals::default();
        for item in self.index.locate_in_envelope_intersecting(&beam.bounds()) {
            let load = &mut self.loads[item.data];
            if let Some((span, range)) = beam.shared_span(&load.segment) {
                intervals.add(span, load.intensity, false);
                load.beam_spans.push(range);
            }
        }
        let mut count = (0, 0);
        for (span, q) in intervals.split(beam.length, [0.; 3]) {
            let ends = span.map(|t| beam.at(t));
            command(text, "_line", &ends)?;
            beam_axes(text, ends, roll)?;
            if let Some(material) = material {
                assign_latest(text, false, material);
            }
            count.0 += 1;
            if q != [0.; 3] {
                validate_line_intensity(q)?;
                text.push_str("_lineload Lines[-1]");
                line_properties(text, q);
                text.push('\n');
                count.1 += 1;
            }
        }
        Ok(count)
    }

    pub(super) fn append_free(&self, text: &mut String) -> Result<usize, String> {
        let mut count = 0;
        for (id, load) in self.loads.iter().enumerate() {
            let segment = &load.segment;
            let mut intervals = Intervals::default();
            for &range in &load.beam_spans {
                intervals.add(range, [0.; 3], true);
            }
            // The first source line covering a free interval writes its resultant.
            for item in self
                .index
                .locate_in_envelope_intersecting(&segment.bounds())
            {
                let other = item.data;
                if other == id {
                    continue;
                }
                if let Some((range, _)) = segment.shared_span(&self.loads[other].segment) {
                    if other < id {
                        intervals.add(range, [0.; 3], true);
                    } else {
                        intervals.add(range, self.loads[other].intensity, false);
                    }
                }
            }
            for (range, q) in intervals.split(segment.length, load.intensity) {
                if q != [0.; 3] {
                    validate_line_intensity(q)?;
                    load_command(text, "_line", &range.map(|t| segment.at(t)), q, [0.; 3])?;
                    count += 1;
                }
            }
        }
        Ok(count)
    }
}

fn validate_line_intensity(q: Xyz) -> Result<(), String> {
    if q.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err("Некорректная суммарная интенсивность линейных нагрузок PLAXIS".into())
    }
}
