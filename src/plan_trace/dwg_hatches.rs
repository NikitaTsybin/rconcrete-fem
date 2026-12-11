use super::*;
use crate::plan_trace::import::HatchLine;
use dwg::hatch_topology::{self, BoundaryLimits, PatternLimits, TopologyLimits};

pub(super) fn append(
    hatch: &dwg::hatches::Hatch,
    instance: &dwg::PlacedPrimitive,
    unit: f64,
    layer: String,
    ink: Color,
    drawing: &mut Drawing,
    budget: &mut usize,
) -> Result<(), String> {
    if hatch.gradient.as_ref().is_some_and(|g| g.enabled != 0) {
        return Err("градиентная заливка пока не поддержана".into());
    }
    let scale = instance
        .transform
        .rows
        .iter()
        .flat_map(|r| r[..3].iter())
        .map(|v| v * v)
        .sum::<f64>()
        .sqrt()
        * unit;
    if !scale.is_finite() || scale <= 1e-12 {
        return Err("вырожденный масштаб штриховки".into());
    }
    let rings = checked(hatch.boundary_rings_ocs(&BoundaryLimits {
        max_points: POINT_LIMIT.saturating_sub(*budget),
        tolerance_mm: 0.25 / scale,
        join_tolerance_mm: 1e-6 / scale,
        ..Default::default()
    }))?;
    let topology = checked(hatch_topology::classify(
        &rings,
        hatch.style,
        &TopologyLimits {
            tolerance_mm: 1e-6 / scale,
            ..Default::default()
        },
    ))?;
    let ocs = checked(Ocs::new(hatch.extrusion))?;
    let world = |p: [f64; 2]| -> Result<[f64; 2], String> {
        let p = checked(instance.transform.point(checked(ocs.to_world([
            p[0],
            p[1],
            hatch.elevation,
        ]))?))?;
        Ok([p[0] * unit, p[1] * unit])
    };
    if hatch.solid {
        let mut triangles = Vec::new();
        for region in &topology.regions {
            let indices = std::iter::once(region.outer).chain(region.holes.iter().copied());
            let mut flat = Vec::new();
            let mut points = Vec::new();
            let mut holes = Vec::new();
            let mut expected = 0.;
            for (ring_no, index) in indices.enumerate() {
                if ring_no > 0 {
                    holes.push(points.len());
                }
                let projected = rings[index]
                    .iter()
                    .map(|p| world(*p))
                    .collect::<Result<Vec<_>, _>>()?;
                let area = area(&projected).abs();
                expected += if ring_no == 0 { area } else { -area };
                for p in projected {
                    flat.extend(p);
                    points.push(p);
                }
            }
            let tris = earcutr::earcut(&flat, &holes, 2)
                .map_err(|e| format!("не удалось построить заливку: {e:?}"))?;
            if expected <= 1e-12 {
                return Err("вырожденная проекция области".into());
            }
            let mut actual = 0.;
            for t in tris.chunks_exact(3) {
                let tri = [points[t[0]], points[t[1]], points[t[2]]];
                actual += area(&tri).abs();
                triangles.push(tri);
            }
            if (actual - expected).abs() > 1e-6 * expected.max(1.) {
                return Err("при построении заливки изменилась площадь".into());
            }
            if triangles.len().saturating_mul(3) > POINT_LIMIT.saturating_sub(*budget) {
                return Err("превышен бюджет треугольников заливки".into());
            }
        }
        *budget += triangles.len() * 3;
        drawing.fills.push((triangles, ink, layer));
    } else {
        let limits = PatternLimits {
            max_segments: (POINT_LIMIT.saturating_sub(*budget) / 2).min(100_000),
            ..Default::default()
        };
        let segments = checked(hatch.pattern_segments(&rings, &topology, &limits))?;
        let lines = segments
            .into_iter()
            .map(|p| {
                Ok(HatchLine {
                    points: [world(p[0])?, world(p[1])?],
                    layer: layer.clone(),
                    color: ink,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        *budget += lines.len() * 2;
        drawing.hatch_lines.extend(lines);
    }
    Ok(())
}
fn area(p: &[[f64; 2]]) -> f64 {
    // Shift to the first point to keep area accurate at large CAD coordinates.
    let a = p[0];
    p[1..]
        .windows(2)
        .map(|w| ((w[0][0] - a[0]) * (w[1][1] - a[1]) - (w[0][1] - a[1]) * (w[1][0] - a[0])) * 0.5)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hatch() -> dwg::hatches::Hatch {
        use dwg::hatches::*;
        let boundary = |points: Vec<[f64; 2]>| Boundary {
            flags: 2,
            object_handles: vec![],
            geometry: BoundaryGeometry::Polyline {
                closed: true,
                bulges_present: false,
                vertices: points
                    .into_iter()
                    .map(|point| HatchVertex { point, bulge: 0. })
                    .collect(),
            },
        };
        Hatch {
            info: dwg::EntityInfo {
                handle: 3,
                space: dwg::EntitySpace::Model,
                layer_handle: 2,
                color_index: 256,
                true_color: None,
                transparency: None,
                color_book_handle: None,
                shadow_flags: None,
                shadow_handle: None,
                invisible: false,
                linetype_scale: 1.,
                lineweight: 0,
                previous_entity: None,
                next_entity: None,
            },
            elevation: 0.,
            extrusion: [0., 0., 1.],
            name: dwg::CadText::from_unicode("SOLID".into()),
            solid: true,
            associative: false,
            gradient: None,
            paths: vec![
                boundary(vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]]),
                boundary(vec![[3., 3.], [7., 3.], [7., 7.], [3., 7.]]),
            ],
            style: 0,
            pattern_type: 1,
            pattern: None,
            pixel_size: None,
            seeds: vec![],
        }
    }
    fn instance() -> dwg::PlacedPrimitive {
        dwg::PlacedPrimitive {
            source: PrimitiveRef::Hatch(0),
            source_handle: 3,
            transform: Affine3 {
                rows: [[-2., 0., 0., 10.], [0., 3., 0., 20.], [0., 0., 1., 0.]],
            },
            layer_handle: 2,
            color_index: 256,
            true_color: Some(0x123456),
            color_book_handle: None,
            transparency: None,
            insert_path: vec![4],
            block_instance: Some(1),
        }
    }
    #[test]
    fn reflected_nonuniform_solid_keeps_hole_area_color_bounds_and_serialization() {
        let mut drawing = Drawing::default();
        let mut budget = 0;
        append(
            &hatch(),
            &instance(),
            10.,
            "Заливка".into(),
            Color::Rgb(0x123456),
            &mut drawing,
            &mut budget,
        )
        .unwrap();
        let triangles = &drawing.fills[0].0;
        let actual = triangles.iter().map(|t| area(t).abs()).sum::<f64>();
        assert!((actual - 84. * 600.).abs() < 1e-6);
        for t in triangles {
            let x = t.iter().map(|p| p[0]).sum::<f64>() / 3.;
            let y = t.iter().map(|p| p[1]).sum::<f64>() / 3.;
            assert!(!(x > -40. && x < 40. && y > 290. && y < 410.));
        }
        assert_eq!(drawing.fills[0].1, Color::Rgb(0x123456));
        assert_eq!(drawing.bounds(), Some([-100., 200., 100., 500.]));
        let restored: Drawing =
            serde_json::from_str(&serde_json::to_string(&drawing).unwrap()).unwrap();
        assert_eq!(restored.bounds(), drawing.bounds());
        assert_eq!(restored.fills[0].0, triangles.clone());
    }
    #[test]
    fn patterned_hatch_stays_separate_from_generator_paths_and_limit_is_atomic() {
        use dwg::hatches::*;
        let mut source = hatch();
        source.solid = false;
        source.pattern = Some(Pattern {
            angle: 1.,
            scale: 9.,
            double_hatch: false,
            lines: vec![PatternLine {
                angle: 0.,
                origin: [0., 0.],
                offset: [0., 1.],
                dashes: vec![],
            }],
        });
        let mut drawing = Drawing::default();
        let mut budget = 0;
        append(
            &source,
            &instance(),
            1.,
            "H".into(),
            Color::Aci(22),
            &mut drawing,
            &mut budget,
        )
        .unwrap();
        assert!(!drawing.hatch_lines.is_empty());
        assert!(drawing.paths.is_empty());
        assert!(drawing.fills.is_empty());
        for l in &drawing.hatch_lines {
            assert!((l.points[0][1] - l.points[1][1]).abs() < 1e-8);
            assert_eq!(l.color.rgb(), [204, 51, 0]);
        }
        let mut empty = Drawing::default();
        let mut full = POINT_LIMIT - 1;
        assert!(append(
            &source,
            &instance(),
            1.,
            "H".into(),
            Color::Aci(7),
            &mut empty,
            &mut full
        )
        .is_err());
        assert_eq!(full, POINT_LIMIT - 1);
        assert!(empty.hatch_lines.is_empty());
    }
}
