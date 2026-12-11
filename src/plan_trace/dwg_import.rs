//! Bridge from the own bounded ODA DWG reader to the existing CAD underlay.
//! Wire-format provenance lives in extra/dwg_reader; this module only projects
//! checked WCS/INSERT geometry to XY millimeters, as the DXF importer does.
#[path = "dwg_annotations.rs"]
mod annotations;
#[path = "dwg_hatches.rs"]
mod hatches;
use super::{
    import::{Drawing, Layer, Path2},
    model::Curve,
    source_dxf::Color,
};
use mini_fem_dwg_reader::{
    self as dwg, geometry::Ocs, Affine3, Limits, PolylineSegment, PrimitiveRef,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    f64::consts::TAU,
};

const POINT_LIMIT: usize = 500_000;
const CURVE_SEGMENT_LIMIT: usize = 8192;
const TOLERANCE_MM: f64 = 0.25;

pub(super) struct Imported {
    pub drawing: Drawing,
    pub summary: String,
}

fn limits() -> Limits {
    Limits {
        max_file_bytes: 32 * 1024 * 1024,
        max_objects: 250_000,
        max_vertices: 500_000,
        max_instances: 100_000,
        ..Limits::default()
    }
}

fn checked<T>(result: dwg::Result<T>) -> Result<T, String> {
    result.map_err(|error| format!("DWG: {error}"))
}

pub(super) fn from_bytes(bytes: &[u8], name: &str) -> Result<Imported, String> {
    if bytes.len() > limits().max_file_bytes {
        return Err("DWG: файл больше лимита 32 МиБ".into());
    }
    let mut imported = convert(checked(dwg::read_drawing(bytes, &limits()))?, name)?;
    imported.drawing.original = Some(super::import::Original::new(name, bytes));
    Ok(imported)
}

pub(super) fn read(path: &std::path::Path) -> Result<Imported, String> {
    #[cfg(not(target_arch = "wasm32"))]
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > limits().max_file_bytes as u64 {
        return Err("DWG: файл больше лимита 32 МиБ".into());
    }
    let bytes = super::platform::read(path).map_err(|error| error.to_string())?;
    from_bytes(
        &bytes,
        &path.file_name().unwrap_or_default().to_string_lossy(),
    )
}

fn color(index: u16, rgb: Option<u32>) -> Color {
    rgb.map(|value| Color::Rgb(value & 0xff_ffff))
        .unwrap_or(Color::Aci(if (1..=255).contains(&index) {
            index
        } else {
            7
        }))
}

fn warn(drawing: &mut Drawing, text: &str) {
    *drawing.skipped.entry(text.to_owned()).or_default() += 1;
}

fn convert(mut source: dwg::Drawing, name: &str) -> Result<Imported, String> {
    let unit = match source.header.units.millimeters_per_unit() {
        Some(value) => value,
        None if source.header.units.insunits == 0 => 1.,
        None => {
            return Err(format!(
                "DWG: неподдерживаемые единицы INSUNITS={}",
                source.header.units.insunits
            ))
        }
    };
    let mut drawing = Drawing {
        path_blocks: Some(BTreeMap::new()),
        name: name.to_owned(),
        unit_mm: unit,
        ..Drawing::default()
    };
    if source.header.units.insunits == 0 {
        warn(&mut drawing, "DWG: единицы не заданы, принято 1 ед. = 1 мм");
    }
    let mut layer_names = BTreeMap::new();
    let mut layer_visibility = BTreeMap::new();
    let mut names = BTreeSet::new();
    for (handle, layer) in &mut source.layers {
        let name = checked(layer.name.to_utf8())?;
        if name.is_empty() || !names.insert(name.clone()) {
            return Err("DWG: пустое или повторяющееся имя слоя".into());
        }
        drawing.layers.push(Layer {
            name: name.clone(),
            visible: layer.visible(),
            color: color(layer.color_index.unsigned_abs(), layer.true_color),
        });
        layer_visibility.insert(*handle, layer.visible());
        layer_names.insert(*handle, name);
        // Keep off/frozen layer geometry available to the existing layer toggle
        // and generator. Its original visibility remains in the Layer above.
        // Entity invisibility still belongs to modelspace_instances filtering.
        layer.flags &= !3;
        layer.color_index = layer.color_index.saturating_abs();
    }
    for block in source.blocks.values() {
        checked(block.name.to_utf8())?;
    }
    for (kind, count) in &source.skipped_object_types {
        drawing.skipped.insert(
            format!(
                "DWG: не разобраны записи {} (включая служебные)",
                object_type(*kind)
            ),
            *count,
        );
    }
    for (reason, count) in &source.skipped_features {
        *drawing.skipped.entry(format!("DWG: {reason}")).or_default() += count;
    }
    let placed = checked(source.modelspace_instances(&limits()))?;
    let insert_layers: BTreeMap<_, _> = source
        .inserts
        .iter()
        .map(|insert| (insert.info.handle, insert.info.layer_handle))
        .collect();
    let mut counts = [0usize; 9];
    let mut text_bytes = 0usize;
    let mut budget = 0usize;
    let mut through_insert = 0usize;
    for instance in placed {
        // An off/frozen INSERT suppresses all descendants, including entities
        // on another otherwise-visible layer. The shared Path2 has no per-path
        // visibility override, so omit this subtree explicitly instead of
        // exposing it on a child's visible layer. Normal hidden layers remain
        // toggleable; INSERT layer-0 inheritance follows the placement graph.
        let mut parent_layer = None;
        let mut hidden_insert = false;
        for handle in &instance.insert_path {
            let own_layer = *insert_layers
                .get(handle)
                .ok_or("DWG: отсутствует INSERT в пути размещения")?;
            let inherited = if layer_names.get(&own_layer).is_some_and(|name| name == "0") {
                parent_layer.unwrap_or(own_layer)
            } else {
                own_layer
            };
            hidden_insert |= !layer_visibility
                .get(&inherited)
                .copied()
                .ok_or("DWG: отсутствует слой INSERT")?;
            parent_layer = Some(inherited);
        }
        if hidden_insert {
            warn(
                &mut drawing,
                "DWG: объекты внутри выключенных/замороженных INSERT пропущены",
            );
            continue;
        }
        let layer = layer_names
            .get(&instance.layer_handle)
            .ok_or("DWG: отсутствует слой размещённого объекта")?
            .clone();
        let ink = color(instance.color_index, instance.true_color);
        if instance.transparency.is_some_and(|value| value != 0) {
            warn(&mut drawing, "DWG: прозрачность объекта не воспроизводится");
        }
        if instance.color_book_handle.is_some() {
            warn(
                &mut drawing,
                "DWG: цвет из color book заменён доступным RGB/ACI",
            );
        }
        if matches!(
            instance.source,
            PrimitiveRef::Text(_) | PrimitiveRef::MText(_)
        ) {
            if let Some(text) =
                annotations::label(&source, &instance, unit, layer, ink, &mut drawing)?
            {
                text_bytes = text_bytes
                    .checked_add(text.text.len())
                    .ok_or("DWG: переполнение текста")?;
                budget += text.text.chars().count();
                if text_bytes > 8 * 1024 * 1024 || budget > POINT_LIMIT {
                    return Err("DWG: превышен суммарный лимит отображаемого текста".into());
                }
                counts[if matches!(instance.source, PrimitiveRef::Text(_)) {
                    5
                } else {
                    6
                }] += 1;
                if !instance.insert_path.is_empty() {
                    through_insert += 1;
                }
                drawing.labels.push(text);
            }
            continue;
        }
        if let PrimitiveRef::Hatch(i) = instance.source {
            match hatches::append(
                &source.hatches[i],
                &instance,
                unit,
                layer,
                ink,
                &mut drawing,
                &mut budget,
            ) {
                Ok(()) => {
                    counts[8] += 1;
                    if !instance.insert_path.is_empty() {
                        through_insert += 1;
                    }
                }
                Err(error) => warn(&mut drawing, &format!("DWG HATCH: {error}")),
            }
            continue;
        }
        let mut builder = Shape::new(instance.transform, unit);
        let closed;
        let kind;
        let mut wide = false;
        match instance.source {
            PrimitiveRef::Line(index) => {
                kind = 0;
                let line = &source.lines[index];
                builder.line(line.start, line.end)?;
                closed = false;
                wide |= line.thickness != 0.;
            }
            PrimitiveRef::Arc(index) => {
                kind = 1;
                let arc = &source.arcs[index];
                builder.circle(&arc.circle, arc.start_angle, arc.sweep(), false)?;
                closed = false;
                wide |= arc.circle.thickness != 0.;
            }
            PrimitiveRef::Circle(index) => {
                kind = 2;
                let circle = &source.circles[index];
                builder.circle(circle, 0., TAU, true)?;
                closed = true;
                wide |= circle.thickness != 0.;
            }
            PrimitiveRef::LwPolyline(index) => {
                kind = 3;
                let poly = &source.polylines[index];
                for i in 0..poly.segment_count() {
                    builder.segment(checked(poly.segment(i))?)?;
                }
                closed = poly.closed();
                wide |= poly.thickness != 0.
                    || poly.constant_width != 0.
                    || poly
                        .vertices
                        .iter()
                        .any(|v| v.start_width != 0. || v.end_width != 0.);
            }
            PrimitiveRef::LegacyPolyline(index) => {
                kind = 4;
                let poly = &source.legacy_polylines[index];
                for i in 0..poly.segment_count() {
                    builder.segment(checked(source.legacy_segment(index, i))?)?;
                }
                closed = poly.closed();
                wide |= poly.thickness != 0. || poly.start_width != 0. || poly.end_width != 0.;
                wide |= poly
                    .vertex_handles
                    .iter()
                    .filter_map(|h| source.vertices.get(h))
                    .any(|v| v.start_width != 0. || v.end_width != 0.);
            }
            PrimitiveRef::Ellipse(index) => {
                kind = 7;
                let ellipse = &source.ellipses[index];
                closed = checked(ellipse.closed())?;
                builder.parametric(
                    ellipse.center,
                    ellipse.major,
                    checked(ellipse.minor())?,
                    ellipse.start,
                    checked(ellipse.sweep())?,
                    closed,
                )?;
            }
            PrimitiveRef::Text(_) | PrimitiveRef::MText(_) | PrimitiveRef::Hatch(_) => {
                unreachable!()
            }
        }
        if closed
            && builder.points.len() > 1
            && builder
                .points
                .first()
                .zip(builder.points.last())
                .is_some_and(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-8)
        {
            builder.points.pop();
        }
        if builder.points.len() < if closed { 3 } else { 2 } {
            warn(
                &mut drawing,
                "DWG: вырожденные после проекции объекты пропущены",
            );
            continue;
        }
        counts[kind] += 1;
        budget = budget
            .checked_add(builder.points.len() + builder.nodes.len())
            .ok_or("DWG: переполнение лимита точек")?;
        if budget > POINT_LIMIT {
            return Err("DWG: превышен лимит 500 000 точек подложки и привязок".into());
        }
        if builder.projected_z {
            warn(&mut drawing, "DWG: объекты с Z спроецированы на XY");
        }
        if builder.approximated {
            warn(
                &mut drawing,
                "DWG: эллиптические дуги представлены отрезками (точность 0,25 мм)",
            );
        }
        if wide {
            warn(
                &mut drawing,
                "DWG: ширина/толщина объектов не воспроизводится",
            );
        }
        if !instance.insert_path.is_empty() {
            through_insert += 1;
        }
        drawing
            .node_layers
            .extend(builder.nodes.iter().map(|_| layer.clone()));
        drawing.nodes.extend(builder.nodes);
        if let Some(instance) = instance.block_instance {
            drawing
                .path_blocks
                .get_or_insert_with(BTreeMap::new)
                .insert(drawing.paths.len(), instance);
        }
        drawing.paths.push(Path2 {
            layer,
            color: color(instance.color_index, instance.true_color),
            points: builder.points,
            closed,
            curves: if builder.approximated {
                Vec::new()
            } else {
                builder.curves
            },
        });
    }
    if drawing.paths.is_empty()
        && drawing.labels.is_empty()
        && drawing.fills.is_empty()
        && drawing.hatch_lines.is_empty()
    {
        return Err(
            "DWG: в пространстве модели нет поддерживаемой геометрии для отображения".into(),
        );
    }
    let skipped: usize = source.skipped_object_types.values().sum();
    let summary = format!(
        "DWG {:?}: LINE {}, ARC {}, CIRCLE {}, LWPOLYLINE {}, POLYLINE {}, TEXT {}, MTEXT {}, ELLIPSE {}, HATCH {}; через INSERT {}; слоёв {}; {} мм/ед. Не разобрано записей {} (включая служебные). Подмножество DWG; проекция XY. Подробности — «Диагностика импорта».",
        source.version, counts[0], counts[1], counts[2], counts[3], counts[4], counts[5],counts[6],counts[7],counts[8],through_insert,
        drawing.layers.len(), unit, skipped,
    );
    Ok(Imported { drawing, summary })
}

fn object_type(kind: u16) -> String {
    let name = match kind {
        0x01 => "TEXT",
        0x02 => "ATTRIB",
        0x03 => "ATTDEF",
        0x04 => "BLOCK",
        0x05 => "ENDBLK",
        0x07 => "INSERT",
        0x1b => "POINT",
        0x1f => "SOLID",
        0x23 => "ELLIPSE",
        0x24 => "SPLINE",
        0x2a => "DICTIONARY",
        0x2c => "MTEXT",
        0x4e => "HATCH",
        _ => "тип",
    };
    format!("{name} 0x{kind:04X}")
}

struct Shape {
    transform: Affine3,
    unit: f64,
    points: Vec<[f64; 2]>,
    nodes: Vec<[f64; 2]>,
    curves: Vec<Curve>,
    projected_z: bool,
    approximated: bool,
}
impl Shape {
    fn new(transform: Affine3, unit: f64) -> Self {
        Self {
            transform,
            unit,
            points: Vec::new(),
            nodes: Vec::new(),
            curves: Vec::new(),
            projected_z: false,
            approximated: false,
        }
    }
    fn point(&mut self, point: [f64; 3]) -> Result<[f64; 2], String> {
        let p = checked(self.transform.point(point))?.map(|v| v * self.unit);
        if p.iter().any(|v| !v.is_finite() || v.abs() > 1e15) {
            return Err("DWG: недопустимые координаты после преобразования".into());
        }
        self.projected_z |= p[2].abs() > 1e-6;
        Ok([p[0], p[1]])
    }
    fn push(&mut self, p: [f64; 2]) -> Result<(), String> {
        if self.points.len() >= POINT_LIMIT {
            return Err("DWG: слишком много точек одного объекта".into());
        }
        if p.iter().any(|v| !v.is_finite() || v.abs() > 1e15) {
            return Err("DWG: недопустимые точки кривой".into());
        }
        if self
            .points
            .last()
            .is_none_or(|a| (a[0] - p[0]).hypot(a[1] - p[1]) >= 1e-8)
        {
            self.points.push(p);
        }
        Ok(())
    }
    fn line(&mut self, start: [f64; 3], end: [f64; 3]) -> Result<(), String> {
        let a = self.point(start)?;
        let b = self.point(end)?;
        self.push(a)?;
        self.push(b)?;
        self.nodes.extend([a, b]);
        self.curves.push(Curve::Line(a, b));
        Ok(())
    }
    fn circle(
        &mut self,
        circle: &dwg::Circle,
        start: f64,
        sweep: f64,
        closed: bool,
    ) -> Result<(), String> {
        self.arc(
            checked(circle.world_center())?,
            circle.radius,
            checked(Ocs::new(circle.extrusion))?,
            start,
            sweep,
            closed,
        )
    }
    fn segment(&mut self, segment: PolylineSegment) -> Result<(), String> {
        match segment {
            PolylineSegment::Line { start, end } => self.line(start, end),
            PolylineSegment::Arc {
                center,
                radius,
                ocs,
                start_angle,
                sweep,
            } => self.arc(center, radius, ocs, start_angle, sweep, false),
        }
    }
    fn arc(
        &mut self,
        center: [f64; 3],
        radius: f64,
        ocs: Ocs,
        start: f64,
        sweep: f64,
        closed: bool,
    ) -> Result<(), String> {
        self.parametric(
            center,
            ocs.x.map(|v| v * radius),
            ocs.y.map(|v| v * radius),
            start,
            sweep,
            closed,
        )
    }
    fn parametric(
        &mut self,
        center: [f64; 3],
        major: [f64; 3],
        minor: [f64; 3],
        start: f64,
        sweep: f64,
        closed: bool,
    ) -> Result<(), String> {
        let c = self.point(center)?;
        let mut axis = |basis: [f64; 3]| -> Result<[f64; 2], String> {
            let p = self.point(std::array::from_fn(|i| center[i] + basis[i]))?;
            Ok([p[0] - c[0], p[1] - c[1]])
        };
        let u = axis(major)?;
        let v = axis(minor)?;
        let at = |angle: f64| {
            [
                c[0] + u[0] * angle.cos() + v[0] * angle.sin(),
                c[1] + u[1] * angle.cos() + v[1] * angle.sin(),
            ]
        };
        let ru = u[0].hypot(u[1]);
        let rv = v[0].hypot(v[1]);
        let bound = ru.hypot(rv);
        let max_angle = 2.
            * (1. - TOLERANCE_MM / bound.max(TOLERANCE_MM))
                .clamp(-1., 1.)
                .acos();
        let n = ((sweep.abs() / max_angle).ceil() as usize).max(if closed { 32 } else { 8 });
        if n > CURVE_SEGMENT_LIMIT {
            return Err("DWG: дуга превышает лимит сегментов при точности 0,25 мм".into());
        }
        for i in 0..=n {
            self.push(at(start + sweep * i as f64 / n as f64))?;
        }
        self.nodes.extend([at(start), at(start + sweep), c]);
        let circular = ru > 1e-9
            && (ru - rv).abs() <= 1e-9 * ru.max(rv)
            && (u[0] * v[0] + u[1] * v[1]).abs() <= 1e-9 * ru * rv;
        if closed {
            // The application's ellipse uses orthogonal semi-axes. Eigenvectors
            // of A*A^T preserve even a sheared/projected INSERT circle exactly.
            let xx = u[0] * u[0] + v[0] * v[0];
            let yy = u[1] * u[1] + v[1] * v[1];
            let xy = u[0] * u[1] + v[0] * v[1];
            let theta = 0.5 * (2. * xy).atan2(xx - yy);
            let major = (0.5 * (xx + yy + (xx - yy).hypot(2. * xy))).sqrt();
            let minor = if major > 0. {
                (u[0] * v[1] - u[1] * v[0]).abs() / major
            } else {
                0.
            };
            if minor > 1e-6 {
                self.curves.push(Curve::Ellipse([
                    c,
                    [c[0] + major * theta.cos(), c[1] + major * theta.sin()],
                    [c[0] - minor * theta.sin(), c[1] + minor * theta.cos()],
                ]));
            } else {
                self.approximated = true;
            }
            // Exact same first/last coordinate avoids a redundant closing edge.
            if let Some(last) = self.points.last_mut() {
                *last = at(start);
            }
        } else if circular && sweep.abs() > 1e-12 {
            self.curves.push(Curve::Arc([
                at(start),
                at(start + sweep / 2.),
                at(start + sweep),
            ]));
        } else {
            self.approximated = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: [f64; 2], b: [f64; 2]) {
        for i in 0..2 {
            assert!((a[i] - b[i]).abs() < 1e-7, "{a:?} != {b:?}");
        }
    }
    fn scene() -> dwg::Drawing {
        let text = |s: &str| dwg::CadText::from_unicode(s.to_owned());
        let root = dwg::Block {
            handle: 1,
            name: text("*Model_Space"),
            base: [0.; 3],
            is_xref: false,
            overlaid: false,
            xref_path: text(""),
            description: text(""),
            anonymous: false,
            has_attributes: false,
            begin_entity: 10,
            first_entity: None,
            last_entity: None,
            owned_entities: None,
            end_entity: 11,
            insert_handles: vec![],
            layout_handle: 0,
        };
        let layer = dwg::Layer {
            handle: 2,
            name: text("Стены_Ёж"),
            flags: 0,
            color_index: 3,
            true_color: Some(0x123456),
            xref_index: None,
            xref_dependent: None,
            modern_xref_flags: None,
            linetype_handle: 0,
        };
        dwg::Drawing {
            version: dwg::Version::R2000,
            code_page: 29,
            header: dwg::HeaderVariables {
                units: dwg::Units { insunits: 4 },
                linear_format: 2,
                angular_format: 0,
                modelspace_handle: 1,
                paperspace_handle: 9,
                model_insbase: [0.; 3],
                model_extmin: [0.; 3],
                model_extmax: [0.; 3],
                opaque_suffix_bits: 0,
            },
            layers: BTreeMap::from([(2, layer)]),
            blocks: BTreeMap::from([(1, root)]),
            texts: vec![],
            mtexts: vec![],
            ellipses: vec![],
            hatches: vec![],
            skipped_features: BTreeMap::new(),
            inserts: vec![],
            sections: vec![],
            object_count: 0,
            lines: vec![dwg::Line {
                handle: 3,
                space: dwg::EntitySpace::Model,
                layer_handle: 2,
                start: [1., 2., 0.],
                end: [3., 4., 0.],
                thickness: 0.,
                extrusion: [0., 0., 1.],
                color_index: 256,
                true_color: None,
                transparency: None,
                color_book_handle: None,
                shadow_flags: None,
                shadow_handle: None,
                invisible: false,
            }],
            arcs: vec![],
            circles: vec![],
            polylines: vec![],
            legacy_polylines: vec![],
            vertices: BTreeMap::new(),
            seqends: BTreeMap::new(),
            skipped_object_types: BTreeMap::new(),
        }
    }
    #[test]
    fn vertical_line_is_reported_and_unused_block_is_not_rendered() {
        let mut source = scene();
        let mut vertical = source.lines[0].clone();
        vertical.handle = 4;
        vertical.start = [9., 8., 1.];
        vertical.end = [9., 8., 10.];
        source.lines.push(vertical);
        let mut unused = source.blocks[&1].clone();
        unused.handle = 20;
        unused.name = dwg::CadText::from_unicode("Unused".into());
        source.blocks.insert(20, unused);
        let mut definition = source.lines[0].clone();
        definition.handle = 5;
        definition.space = dwg::EntitySpace::OwnedBy(20);
        definition.start = [100., 100., 0.];
        source.lines.push(definition);
        let result = convert(source, "mixed.dwg").unwrap();
        assert_eq!(result.drawing.paths.len(), 1);
        assert_eq!(result.drawing.paths[0].points, vec![[1., 2.], [3., 4.]]);
        assert!(result
            .drawing
            .skipped
            .keys()
            .any(|s| s.contains("вырожденные")));
        assert_eq!(result.drawing.paths[0].color, Color::Rgb(0x123456));
    }
    #[test]
    fn hidden_layers_names_units_and_atomic_empty_errors() {
        let mut source = scene();
        source.layers.get_mut(&2).unwrap().flags = 3;
        source.header.units.insunits = 1;
        let result = convert(source, "inches.dwg").unwrap();
        assert!(!result.drawing.layers[0].visible);
        assert_eq!(result.drawing.layers[0].name, "Стены_Ёж");
        near(result.drawing.paths[0].points[0], [25.4, 50.8]);
        let mut source = scene();
        source.header.units.insunits = 0;
        assert!(convert(source, "unitless.dwg")
            .unwrap()
            .drawing
            .skipped
            .keys()
            .any(|s| s.contains("единицы не заданы")));
        let mut source = scene();
        source.header.units.insunits = 999;
        assert!(convert(source, "units.dwg").is_err());
        let mut source = scene();
        source.lines.clear();
        assert!(convert(source, "empty.dwg").is_err());
        let mut source = scene();
        source.layers.get_mut(&2).unwrap().name = dwg::CadText {
            bytes: vec![0x98],
            code_page: 29,
        };
        assert!(convert(source, "invalid-name.dwg").is_err());
    }
    #[test]
    fn hidden_insert_suppresses_visible_child_layer_with_diagnostic() {
        let mut source = scene();
        let mut block = source.blocks[&1].clone();
        block.handle = 20;
        block.name = dwg::CadText::from_unicode("Блок".into());
        source.blocks.insert(20, block);
        let mut child = source.lines[0].clone();
        child.handle = 30;
        child.space = dwg::EntitySpace::OwnedBy(20);
        source.lines.push(child);
        let mut layer = source.layers[&2].clone();
        layer.handle = 4;
        layer.name = dwg::CadText::from_unicode("Вставки".into());
        source.layers.insert(4, layer);
        source.inserts.push(dwg::Insert {
            info: dwg::EntityInfo {
                handle: 40,
                space: dwg::EntitySpace::Model,
                layer_handle: 4,
                color_index: 256,
                true_color: None,
                transparency: None,
                color_book_handle: None,
                shadow_flags: None,
                shadow_handle: None,
                invisible: false,
                linetype_scale: 1.,
                lineweight: 31,
                previous_entity: None,
                next_entity: None,
            },
            block_handle: 20,
            position: [100., 200., 0.],
            scale: [1.; 3],
            rotation: 0.,
            extrusion: [0., 0., 1.],
            attributes: None,
            columns: 1,
            rows: 1,
            column_spacing: 0.,
            row_spacing: 0.,
        });
        let visible = convert(source.clone(), "visible-insert.dwg").unwrap();
        assert_eq!(visible.drawing.paths.len(), 2);
        source.layers.get_mut(&4).unwrap().flags = 2;
        let hidden = convert(source, "hidden-insert.dwg").unwrap();
        assert_eq!(hidden.drawing.paths.len(), 1);
        assert!(hidden
            .drawing
            .skipped
            .keys()
            .any(|s| s.contains("INSERT пропущены")));
    }
    #[test]
    fn unsupported_version_and_file_limit_fail_before_import() {
        assert!(from_bytes(b"AC1018", "old.dwg")
            .err()
            .unwrap()
            .contains("UnsupportedVersion"));
        assert!(from_bytes(&vec![0; 32 * 1024 * 1024 + 1], "big.dwg")
            .err()
            .unwrap()
            .contains("32 МиБ"));
    }
    #[test]
    fn reflected_bulge_uses_ocs_and_keeps_exact_arc() {
        let mut s = Shape::new(
            Affine3 {
                rows: [[-2., 0., 0., 10.], [0., 2., 0., 20.], [0., 0., 1., 0.]],
            },
            10.,
        );
        s.arc(
            [0., 0., 3.],
            1.,
            Ocs::new([0., 0., 1.]).unwrap(),
            0.,
            std::f64::consts::PI,
            false,
        )
        .unwrap();
        near(s.points[0], [80., 200.]);
        near(*s.points.last().unwrap(), [120., 200.]);
        match &s.curves[0] {
            Curve::Arc(p) => near(p[1], [100., 220.]),
            _ => panic!("exact arc missing"),
        }
        assert!(s.projected_z);
    }
    #[test]
    fn nonuniform_open_arc_flattens_but_sheared_closed_circle_has_principal_axes() {
        let t = Affine3 {
            rows: [[2., 1., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]],
        };
        let mut s = Shape::new(t, 1.);
        s.arc([0.; 3], 10., Ocs::new([0., 0., 1.]).unwrap(), 0., 1., false)
            .unwrap();
        assert!(s.approximated);
        let mut s = Shape::new(t, 1.);
        s.arc([0.; 3], 10., Ocs::new([0., 0., 1.]).unwrap(), 0., TAU, true)
            .unwrap();
        let Curve::Ellipse([c, a, b]) = &s.curves[0] else {
            panic!("ellipse missing")
        };
        assert!(((a[0] - c[0]) * (b[0] - c[0]) + (a[1] - c[1]) * (b[1] - c[1])).abs() < 1e-8);
        let determinant = ((a[0] - c[0]) * (b[1] - c[1]) - (a[1] - c[1]) * (b[0] - c[0])).abs();
        assert!((determinant - 200.).abs() < 1e-8);
    }
    #[test]
    #[ignore = "requires DWG_READER_FIXTURES public fixture directory"]
    fn real_line_units_blocks_hidden_layers_and_corruption() {
        let root = std::path::PathBuf::from(
            std::env::var_os("DWG_READER_FIXTURES").expect("fixture directory"),
        );
        for version in ["2000", "2007", "2018"] {
            let bytes = std::fs::read(root.join(format!("Line-{version}.dwg"))).unwrap();
            let imported = from_bytes(&bytes, "line.dwg").unwrap();
            let original = imported.drawing.original.as_ref().unwrap();
            assert_eq!(original.name, "line.dwg");
            assert_eq!(original.bytes.as_slice(), bytes.as_slice());
            let restored: Drawing =
                serde_json::from_slice(&serde_json::to_vec(&imported.drawing).unwrap()).unwrap();
            assert_eq!(
                restored.original.unwrap().bytes.as_slice(),
                bytes.as_slice()
            );
            assert_eq!(imported.drawing.paths.len(), 1);
            assert_eq!(imported.drawing.unit_mm, 25.4);
            near(
                imported.drawing.paths[0].points[0],
                [21.607766723020987 * 25.4, 2.811923503435004 * 25.4],
            );
            near(
                imported.drawing.paths[0].points[1],
                [11.030737292854425 * 25.4, 16.637544737991476 * 25.4],
            );
            assert!(from_bytes(&bytes[..bytes.len() / 2], "broken.dwg").is_err());
        }
        let bytes = std::fs::read(root.join("example_2000.dwg")).unwrap();
        let mut source = dwg::read_drawing(&bytes, &limits()).unwrap();
        let handle = source
            .lines
            .iter()
            .find(|l| l.space == dwg::EntitySpace::Model)
            .unwrap()
            .layer_handle;
        source.layers.get_mut(&handle).unwrap().flags |= 3;
        let name = source.layers[&handle].name.to_utf8().unwrap();
        let visible_count = source
            .modelspace_instances(&limits())
            .unwrap()
            .iter()
            .filter(|p| {
                !matches!(
                    p.source,
                    PrimitiveRef::Text(_) | PrimitiveRef::MText(_) | PrimitiveRef::Hatch(_)
                )
            })
            .count();
        let imported = convert(source, "blocks.dwg").unwrap();
        assert!(imported.drawing.paths.len() >= visible_count);
        assert!(
            !imported
                .drawing
                .layers
                .iter()
                .find(|l| l.name == name)
                .unwrap()
                .visible
        );
        assert!(imported.drawing.paths.iter().any(|p| p.layer == name));
        assert!(imported.summary.contains("через INSERT"));
    }
    #[test]
    #[ignore = "requires DWG_READER_FIXTURES public/controlled fixtures"]
    fn complete_annotations_patterns_and_project_roundtrip_from_real_dwg() {
        let root = std::path::PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").unwrap());
        for file in [
            "example_2000.dwg",
            "example-2007.dwg",
            "example-2018.dwg",
            "Text-escape-2000.dwg",
        ] {
            let drawing = from_bytes(&std::fs::read(root.join(file)).unwrap(), file)
                .unwrap()
                .drawing;
            assert_eq!(drawing.labels.len(), 3, "{file}");
            assert!(!drawing.hatch_lines.is_empty(), "{file}");
            assert!(drawing
                .labels
                .iter()
                .all(|l| l.axes.is_some() && !l.text.contains("\\U+")));
            if file.starts_with("Text-escape") {
                assert!(drawing.labels.iter().any(|l| l.text.starts_with('Я')));
            }
            let restored: Drawing =
                serde_json::from_str(&serde_json::to_string(&drawing).unwrap()).unwrap();
            assert_eq!(restored.bounds(), drawing.bounds());
            assert_eq!(restored.hatch_lines.len(), drawing.hatch_lines.len());
            assert_eq!(restored.labels[0].text, drawing.labels[0].text);
        }
    }
}
