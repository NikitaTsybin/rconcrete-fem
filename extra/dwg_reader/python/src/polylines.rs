use super::{cad_text, copy_fields, dwg_error, entities, Dict, DwgError};
use mini_fem_dwg_reader::{
    geometry::Ocs, Affine3, Drawing, Limits, PlacedPrimitive, PolylineSegment, PrimitiveRef,
};
use pyo3::{
    prelude::*,
    types::{PyDict, PyList},
};

enum Polyline<'a> {
    Lightweight(&'a mini_fem_dwg_reader::LwPolyline),
    Legacy(&'a Drawing, usize),
}

impl Polyline<'_> {
    fn vertex(&self, i: usize) -> mini_fem_dwg_reader::Result<[f64; 3]> {
        match self {
            Self::Lightweight(line) => line.world_vertex(i),
            Self::Legacy(drawing, index) => drawing.legacy_world_vertex(*index, i),
        }
    }
    fn segment(&self, i: usize) -> mini_fem_dwg_reader::Result<PolylineSegment> {
        match self {
            Self::Lightweight(line) => line.segment(i),
            Self::Legacy(drawing, index) => drawing.legacy_segment(*index, i),
        }
    }
}

/// World-space basis vectors, including scale and orientation of the insertion.
struct WorldArc {
    center: [f64; 3],
    axis_u: [f64; 3],
    axis_v: [f64; 3],
    sweep: f64,
}

impl WorldArc {
    fn placed(
        transform: Affine3,
        center: [f64; 3],
        radius: f64,
        ocs: Ocs,
        start_angle: f64,
        sweep: f64,
    ) -> mini_fem_dwg_reader::Result<Self> {
        let (sin, cos) = start_angle.sin_cos();
        Ok(Self {
            center: transform.point(center)?,
            axis_u: transform.vector(std::array::from_fn(|i| {
                radius * (ocs.x[i] * cos + ocs.y[i] * sin)
            }))?,
            axis_v: transform.vector(std::array::from_fn(|i| {
                radius * (ocs.y[i] * cos - ocs.x[i] * sin)
            }))?,
            sweep,
        })
    }

    fn radius(&self) -> Option<f64> {
        let length = |p: [f64; 3]| p[0].hypot(p[1]).hypot(p[2]);
        let a = length(self.axis_u);
        let b = length(self.axis_v);
        if a == 0. || b == 0. || !a.is_finite() || !b.is_finite() {
            return None;
        }
        let cosine = self
            .axis_u
            .into_iter()
            .zip(self.axis_v)
            .map(|(u, v)| (u / a) * (v / b))
            .sum::<f64>();
        // Classify circular inserts with round-off in rotation matrices. The
        // exact transformed vectors are returned for both segment kinds.
        ((a - b).abs() <= 1e-12 * a.max(b) && cosine.abs() <= 1e-12).then_some(a)
    }
}

fn record<'py>(
    py: Python<'py>,
    drawing: &Drawing,
    placed: &PlacedPrimitive,
    polyline: Polyline<'_>,
    size: usize,
    segment_count: usize,
    closed: bool,
) -> PyResult<Dict<'py>> {
    let transform = placed.transform;
    let vertices = (0..size)
        .map(|i| polyline.vertex(i).and_then(|point| transform.point(point)))
        .collect::<mini_fem_dwg_reader::Result<Vec<_>>>()
        .map_err(dwg_error)?;
    let segments = PyList::empty(py);
    for i in 0..segment_count {
        let segment = PyDict::new(py);
        segment.set_item("start", vertices[i])?;
        segment.set_item("end", vertices[(i + 1) % size])?;
        match polyline.segment(i).map_err(dwg_error)? {
            PolylineSegment::Line { .. } => segment.set_item("kind", "LINE")?,
            PolylineSegment::Arc {
                center,
                radius,
                ocs,
                start_angle,
                sweep,
            } => {
                let arc = WorldArc::placed(transform, center, radius, ocs, start_angle, sweep)
                    .map_err(dwg_error)?;
                let radius = arc.radius();
                segment.set_item(
                    "kind",
                    if radius.is_some() {
                        "ARC"
                    } else {
                        "ELLIPTIC_ARC"
                    },
                )?;
                segment.set_item("radius", radius)?;
                copy_fields!(segment, arc, center, axis_u, axis_v, sweep);
            }
        }
        segments.append(segment)?;
    }

    let out = PyDict::new(py);
    out.set_item("kind", entities::kind(placed.source))?;
    copy_fields!(
        out,
        placed,
        source_handle,
        layer_handle,
        color_index,
        true_color,
        insert_path,
        block_instance
    );
    if let Some(layer) = drawing.layers.get(&placed.layer_handle) {
        cad_text(&out, "layer", &layer.name)?;
    } else {
        out.set_item("layer", None::<String>)?;
    }
    out.set_item("closed", closed)?;
    out.set_item("vertices", vertices)?;
    out.set_item("segments", segments)?;
    Ok(out)
}

pub(super) fn contours<'py>(
    py: Python<'py>,
    drawing: &Drawing,
    layer: Option<&str>,
    closed_only: bool,
) -> PyResult<Bound<'py, PyList>> {
    let limits = Limits::default();
    let placements = py
        .detach(|| drawing.modelspace_instances(&limits))
        .map_err(dwg_error)?;
    let layer_handles = layer.map(|name| {
        drawing
            .layers
            .values()
            .filter(|layer| layer.name.to_utf8().is_ok_and(|value| value == name))
            .map(|layer| layer.handle)
            .collect::<std::collections::BTreeSet<_>>()
    });
    let out = PyList::empty(py);
    let mut remaining = limits.max_vertices;
    for placed in &placements {
        let (polyline, size, segment_count, closed) = match placed.source {
            PrimitiveRef::LwPolyline(i) => {
                let line = &drawing.polylines[i];
                (
                    Polyline::Lightweight(line),
                    line.vertices.len(),
                    line.segment_count(),
                    line.closed(),
                )
            }
            PrimitiveRef::LegacyPolyline(i) => {
                let line = &drawing.legacy_polylines[i];
                (
                    Polyline::Legacy(drawing, i),
                    line.vertex_handles.len(),
                    line.segment_count(),
                    line.closed(),
                )
            }
            _ => continue,
        };
        if (closed_only && !closed)
            || layer_handles
                .as_ref()
                .is_some_and(|layers| !layers.contains(&placed.layer_handle))
        {
            continue;
        }
        remaining = remaining.checked_sub(size).ok_or_else(|| {
            DwgError::new_err(
                "Placed polyline vertex limit exceeded. Select a smaller subset by layer.",
            )
        })?;
        out.append(record(
            py,
            drawing,
            placed,
            polyline,
            size,
            segment_count,
            closed,
        )?)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn within(a: [f64; 3], b: [f64; 3]) {
        for (a, b) in a.into_iter().zip(b) {
            assert!((a - b).abs() < 1e-12, "{a} vs {b}");
        }
    }

    #[test]
    fn analytic_arc_retains_points_under_tilt_reflection_and_nonuniform_scale() {
        let ocs = Ocs::new([0., 1., 1.]).unwrap();
        let center = [6., 7., 8.];
        let angle = 0.72;
        let sweep = -4.13;
        let radius = 3.;
        for (transform, is_circular) in [
            (
                Affine3 {
                    rows: [[0., -2., 0., 4.], [-2., 0., 0., 5.], [0., 0., 2., 6.]],
                },
                true,
            ),
            (
                Affine3 {
                    rows: [[-1., 2., 3., -4.], [0., 2., 0., -5.], [0., 0., 4., -6.]],
                },
                false,
            ),
        ] {
            let arc = WorldArc::placed(transform, center, radius, ocs, angle, sweep).unwrap();
            assert_eq!(arc.radius().is_some(), is_circular);
            for t in [0., 0.25, 0.5, 0.75, 1.] {
                let (sin, cos) = (t * arc.sweep).sin_cos();
                let actual = std::array::from_fn(|i| {
                    arc.center[i] + cos * arc.axis_u[i] + sin * arc.axis_v[i]
                });
                let (sin, cos) = (angle + t * sweep).sin_cos();
                let local =
                    std::array::from_fn(|i| center[i] + radius * (cos * ocs.x[i] + sin * ocs.y[i]));
                within(actual, transform.point(local).unwrap());
            }
        }
    }
}
