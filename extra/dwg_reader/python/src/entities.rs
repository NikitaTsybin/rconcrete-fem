use super::{cad_text, copy_fields, Dict};
use mini_fem_dwg_reader::{
    hatches::{BoundaryGeometry, Edge},
    Drawing, EntityInfo, EntitySpace, PrimitiveRef,
};
use pyo3::{
    exceptions::PyValueError,
    prelude::*,
    types::{PyDict, PyList},
};

pub(super) fn kind(source: PrimitiveRef) -> &'static str {
    match source {
        PrimitiveRef::Line(_) => "LINE",
        PrimitiveRef::Arc(_) => "ARC",
        PrimitiveRef::Circle(_) => "CIRCLE",
        PrimitiveRef::Ellipse(_) => "ELLIPSE",
        PrimitiveRef::LwPolyline(_) => "LWPOLYLINE",
        PrimitiveRef::LegacyPolyline(_) => "POLYLINE",
        PrimitiveRef::Text(_) => "TEXT",
        PrimitiveRef::MText(_) => "MTEXT",
        PrimitiveRef::Hatch(_) => "HATCH",
    }
}

fn space(out: &Dict<'_>, value: EntitySpace) -> PyResult<()> {
    let (name, owner) = match value {
        EntitySpace::Model => ("model", None),
        EntitySpace::Paper => ("paper", None),
        EntitySpace::OwnedBy(handle) => ("owned", Some(handle)),
    };
    out.set_item("space", name)?;
    out.set_item("owner_handle", owner)
}

fn common(out: &Dict<'_>, info: &EntityInfo) -> PyResult<()> {
    copy_fields!(
        out,
        info,
        handle,
        layer_handle,
        color_index,
        true_color,
        transparency,
        color_book_handle,
        invisible,
        linetype_scale,
        lineweight
    );
    space(out, info.space)
}

pub(super) fn list<'py>(
    py: Python<'py>,
    drawing: &Drawing,
    filter: Option<&str>,
) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    let filter = filter.map(str::to_ascii_uppercase);
    let mut known = filter.is_none();
    macro_rules! append_kind {
        ($kind:literal, $source:expr, |$item:ident, $record:ident| $body:block) => {
            if filter.as_deref().is_none_or(|name| name == $kind) {
                known = true;
                for $item in $source {
                    let $record = PyDict::new(py);
                    $record.set_item("kind", $kind)?;
                    $body
                    out.append($record)?;
                }
            }
        };
    }
    append_kind!("LINE", &drawing.lines, |v, d| {
        copy_fields!(
            d,
            v,
            handle,
            layer_handle,
            start,
            end,
            thickness,
            extrusion,
            color_index,
            true_color,
            transparency,
            color_book_handle,
            invisible
        );
        space(&d, v.space)?;
    });
    append_kind!("ARC", &drawing.arcs, |v, d| {
        let c = &v.circle;
        common(&d, &c.info)?;
        copy_fields!(d, c, center, radius, thickness, extrusion);
        copy_fields!(d, v, start_angle, end_angle);
    });
    append_kind!("CIRCLE", &drawing.circles, |v, d| {
        common(&d, &v.info)?;
        copy_fields!(d, v, center, radius, thickness, extrusion);
    });
    append_kind!("ELLIPSE", &drawing.ellipses, |v, d| {
        common(&d, &v.info)?;
        copy_fields!(d, v, center, major, extrusion, ratio, start, end);
    });
    append_kind!("LWPOLYLINE", &drawing.polylines, |v, d| {
        common(&d, &v.info)?;
        copy_fields!(d, v, flags, constant_width, elevation, thickness, extrusion);
        d.set_item("closed", v.closed())?;
        let vertices = PyList::empty(py);
        for v in &v.vertices {
            let vertex = PyDict::new(py);
            copy_fields!(vertex, v, point, bulge, start_width, end_width, vertex_id);
            vertices.append(vertex)?;
        }
        d.set_item("vertices", vertices)?;
    });
    append_kind!("POLYLINE", &drawing.legacy_polylines, |v, d| {
        common(&d, &v.info)?;
        copy_fields!(
            d,
            v,
            is_3d,
            flags,
            curve_type,
            start_width,
            end_width,
            thickness,
            elevation,
            extrusion,
            vertex_handles
        );
        d.set_item("closed", v.closed())?;
        let vertices = PyList::empty(py);
        for handle in &v.vertex_handles {
            let Some(v) = drawing.vertices.get(handle) else {
                continue;
            };
            let vertex = PyDict::new(py);
            vertex.set_item("handle", v.info.handle)?;
            copy_fields!(vertex, v, point, bulge, start_width, end_width, vertex_id);
            vertices.append(vertex)?;
        }
        d.set_item("vertices", vertices)?;
    });
    append_kind!("TEXT", &drawing.texts, |v, d| {
        common(&d, &v.info)?;
        copy_fields!(
            d,
            v,
            insertion,
            alignment,
            elevation,
            extrusion,
            thickness,
            rotation,
            height,
            oblique,
            width_factor,
            generation,
            horizontal,
            vertical,
            style_handle
        );
        cad_text(&d, "text", &v.text)?;
    });
    append_kind!("MTEXT", &drawing.mtexts, |v, d| {
        common(&d, &v.info)?;
        copy_fields!(
            d,
            v,
            insertion,
            extrusion,
            x_axis,
            rectangle_width,
            rectangle_height,
            height,
            attachment,
            direction,
            extents_height,
            extents_width,
            line_spacing_factor,
            style_handle
        );
        cad_text(&d, "text", &v.text)?;
    });
    append_kind!("HATCH", &drawing.hatches, |v, d| {
        hatch(&d, v)?;
    });
    append_kind!("INSERT", &drawing.inserts, |v, d| {
        common(&d, &v.info)?;
        copy_fields!(
            d,
            v,
            block_handle,
            position,
            rotation,
            scale,
            extrusion,
            rows,
            columns,
            row_spacing,
            column_spacing
        );
    });
    if !known {
        return Err(PyValueError::new_err(format!(
            "Unknown entity kind: {}",
            filter.unwrap_or_default()
        )));
    }
    Ok(out)
}

fn hatch(out: &Dict<'_>, v: &mini_fem_dwg_reader::Hatch) -> PyResult<()> {
    let py = out.py();
    common(out, &v.info)?;
    cad_text(out, "name", &v.name)?;
    copy_fields!(
        out,
        v,
        elevation,
        extrusion,
        solid,
        associative,
        style,
        pattern_type,
        pixel_size,
        seeds
    );
    let boundaries = PyList::empty(py);
    for path in &v.paths {
        let boundary = PyDict::new(py);
        copy_fields!(boundary, path, flags, object_handles);
        match &path.geometry {
            BoundaryGeometry::Polyline {
                closed,
                bulges_present,
                vertices,
            } => {
                let points = PyList::empty(py);
                for v in vertices {
                    let vertex = PyDict::new(py);
                    copy_fields!(vertex, v, point, bulge);
                    points.append(vertex)?;
                }
                boundary.set_item("kind", "POLYLINE")?;
                boundary.set_item("closed", closed)?;
                boundary.set_item("bulges_present", bulges_present)?;
                boundary.set_item("vertices", points)?;
            }
            BoundaryGeometry::Edges(edges) => {
                let items = PyList::empty(py);
                for edge in edges {
                    items.append(hatch_edge(py, edge)?)?;
                }
                boundary.set_item("kind", "EDGES")?;
                boundary.set_item("edges", items)?;
            }
        }
        boundaries.append(boundary)?;
    }
    out.set_item("paths", boundaries)?;

    let pattern = if let Some(v) = &v.pattern {
        let d = PyDict::new(py);
        copy_fields!(d, v, angle, scale, double_hatch);
        let lines = PyList::empty(py);
        for v in &v.lines {
            let line = PyDict::new(py);
            copy_fields!(line, v, angle, origin, offset, dashes);
            lines.append(line)?;
        }
        d.set_item("lines", lines)?;
        Some(d)
    } else {
        None
    };
    out.set_item("pattern", pattern)?;
    let gradient = if let Some(v) = &v.gradient {
        let d = PyDict::new(py);
        copy_fields!(d, v, enabled, angle, shift, single_color, tint);
        cad_text(&d, "name", &v.name)?;
        let colors = PyList::empty(py);
        for v in &v.colors {
            let color = PyDict::new(py);
            copy_fields!(color, v, position, index, rgb);
            colors.append(color)?;
        }
        d.set_item("colors", colors)?;
        Some(d)
    } else {
        None
    };
    out.set_item("gradient", gradient)
}

fn hatch_edge<'py>(py: Python<'py>, edge: &Edge) -> PyResult<Dict<'py>> {
    let out = PyDict::new(py);
    match edge {
        Edge::Line { start, end } => {
            out.set_item("kind", "LINE")?;
            out.set_item("start", start)?;
            out.set_item("end", end)?;
        }
        Edge::Arc {
            center,
            radius,
            start,
            end,
            ccw,
        } => {
            out.set_item("kind", "ARC")?;
            out.set_item("center", center)?;
            out.set_item("radius", radius)?;
            out.set_item("start", start)?;
            out.set_item("end", end)?;
            out.set_item("ccw", ccw)?;
        }
        Edge::Ellipse {
            center,
            major,
            ratio,
            start,
            end,
            ccw,
        } => {
            out.set_item("kind", "ELLIPSE")?;
            out.set_item("center", center)?;
            out.set_item("major", major)?;
            out.set_item("ratio", ratio)?;
            out.set_item("start", start)?;
            out.set_item("end", end)?;
            out.set_item("ccw", ccw)?;
        }
        Edge::Spline(v) => {
            out.set_item("kind", "SPLINE")?;
            copy_fields!(
                out,
                v,
                degree,
                rational,
                periodic,
                knots,
                controls,
                weights,
                fit_points,
                start_tangent,
                end_tangent
            );
        }
    }
    Ok(out)
}
