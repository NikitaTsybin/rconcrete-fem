//! Bounded native LIR writer. Service sections come from our own model saved
//! by LIRA-SAPPHIRE 2026; physical fields are written by Rust without COM/TXT.
//! This is a research profile, not general LIR serialization.
use serde::{Deserialize, Serialize};
use std::io::Read;

const COMPRESSED_TEMPLATE: &[u8] = include_bytes!("../fixtures/beam-3n-2e.lir.gz");
fn template() -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(COMPRESSED_TEMPLATE)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Invalid embedded native template: {e}"))?;
    Ok(bytes)
}
const NODE_GEOMETRY: usize = 163;
const NODE_OBJECTS: [usize; 3] = [517, 565, 623];
const ELEMENT_OBJECTS: [usize; 2] = [2963, 3101];
const RECTANGLE: usize = 3333;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct NodalLoad {
    /// Native1=X,2=Y,3=Z,4=Mx,5=My,6=Mz; positive Z load acts downward.
    pub direction: u16,
    pub value_tf_or_tf_m: f32,
}
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct UniformLoad {
    /// Global direction1=X,2=Y,3=Z.
    pub direction: u16,
    pub value_tf_per_m: f32,
}
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct Rectangle {
    pub e_tf_per_m2: f32,
    pub density_tf_per_m3: f32,
    pub width_mm: f32,
    pub height_mm: f32,
}
/// Three nodes, two type10 bars(1--2,2--3), one rectangle, one case Vertical.
/// One nodal load belongs to node2. Poisson ratio is fixed at0.2 in this profile.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct BeamProfile {
    pub nodes_m: [[f64; 3]; 3],
    /// Bits0..5 constrain translations XYZ and rotations XYZ respectively.
    pub restraint_masks: [u16; 3],
    pub section: Rectangle,
    pub node2_load: NodalLoad,
    pub uniform_loads: [UniformLoad; 2],
}
impl Default for BeamProfile {
    fn default() -> Self {
        Self {
            nodes_m: [[0., 0., 0.], [3., 0., 0.], [6., 0., 0.]],
            restraint_masks: [47, 0, 6],
            section: Rectangle {
                e_tf_per_m2: 900_000.,
                density_tf_per_m3: 2.75,
                width_mm: 1000.,
                height_mm: 200.,
            },
            node2_load: NodalLoad {
                direction: 3,
                value_tf_or_tf_m: 10.,
            },
            uniform_loads: [
                UniformLoad {
                    direction: 3,
                    value_tf_per_m: 1.,
                },
                UniformLoad {
                    direction: 3,
                    value_tf_per_m: 1.,
                },
            ],
        }
    }
}
fn put<const N: usize>(out: &mut [u8], at: usize, value: [u8; N]) {
    out[at..at + N].copy_from_slice(&value);
}
fn validate(m: &BeamProfile) -> Result<(), String> {
    if m.nodes_m.iter().flatten().any(|v| !v.is_finite()) {
        return Err("Nonfinite coordinate".into());
    }
    if m.restraint_masks.iter().any(|v| v & !63 != 0) {
        return Err("Only six restraint DOFs are supported".into());
    }
    for p in m.nodes_m.windows(2) {
        let l2: f64 = (0..3).map(|i| (p[0][i] - p[1][i]).powi(2)).sum();
        if l2 < 1e-14 {
            return Err("Zero-length bar".into());
        }
    }
    let s = &m.section;
    if ![s.e_tf_per_m2, s.width_mm, s.height_mm]
        .iter()
        .all(|v| v.is_finite() && *v > 0.)
        || !s.density_tf_per_m3.is_finite()
        || s.density_tf_per_m3 < 0.
    {
        return Err("Invalid rectangle".into());
    }
    if !(1..=6).contains(&m.node2_load.direction) || !m.node2_load.value_tf_or_tf_m.is_finite() {
        return Err("Invalid nodal load".into());
    }
    if m.uniform_loads
        .iter()
        .any(|v| !(1..=3).contains(&v.direction) || !v.value_tf_per_m.is_finite())
    {
        return Err("Invalid global uniform load".into());
    }
    Ok(())
}
/// Physical fields are serialized directly; unsupported topology is not exposed.
pub fn write_beam_profile(m: &BeamProfile) -> Result<Vec<u8>, String> {
    validate(m)?;
    let mut out = template()?;
    for (i, xyz) in m.nodes_m.iter().enumerate() {
        for (axis, value) in xyz.iter().enumerate() {
            put(
                &mut out,
                NODE_GEOMETRY + i * 28 + axis * 8,
                value.to_le_bytes(),
            );
            put(
                &mut out,
                NODE_OBJECTS[i] + 8 + axis * 8,
                value.to_le_bytes(),
            );
        }
        put(
            &mut out,
            NODE_OBJECTS[i] + 36,
            m.restraint_masks[i].to_le_bytes(),
        );
    }
    // Native files use1..6. Do not copy the reader's101..106-only assumption.
    put(
        &mut out,
        NODE_OBJECTS[1] + 40,
        m.node2_load.direction.to_le_bytes(),
    );
    put(
        &mut out,
        NODE_OBJECTS[1] + 44,
        m.node2_load.value_tf_or_tf_m.to_le_bytes(),
    );
    for (i, l) in m.uniform_loads.iter().enumerate() {
        put(
            &mut out,
            ELEMENT_OBJECTS[i] + 30,
            (160 + l.direction).to_le_bytes(),
        );
        put(
            &mut out,
            ELEMENT_OBJECTS[i] + 36,
            l.value_tf_per_m.to_le_bytes(),
        );
    }
    put(
        &mut out,
        RECTANGLE + 8,
        m.section.density_tf_per_m3.to_le_bytes(),
    );
    put(
        &mut out,
        RECTANGLE + 12,
        m.section.e_tf_per_m2.to_le_bytes(),
    );
    // Native rectangle dimensions are centimetres; geometry is metres.
    put(
        &mut out,
        RECTANGLE + 16,
        (m.section.width_mm / 10.).to_le_bytes(),
    );
    put(
        &mut out,
        RECTANGLE + 20,
        (m.section.height_mm / 10.).to_le_bytes(),
    );
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_reproduces_native_golden_byte_for_byte() {
        assert_eq!(
            write_beam_profile(&BeamProfile::default()).unwrap(),
            template().unwrap()
        );
    }
    #[test]
    fn changed_geometry_reads_as_two_native_bars() {
        let mut m = BeamProfile::default();
        m.nodes_m = [[1., 2., 3.], [4., 2., 4.], [7., 2., 5.]];
        m.node2_load.direction = 4;
        m.node2_load.value_tf_or_tf_m = -12.;
        m.uniform_loads[0].direction = 2;
        let read = lir_asp_parser::read_model(&write_beam_profile(&m).unwrap()).unwrap();
        assert_eq!(read.nodes, m.nodes_m);
        assert_eq!(read.elements.len(), 2);
        assert!(read.elements.iter().all(|e| e.kind == 10));
        assert_eq!(read.skipped_invalid, 0);
    }
    #[test]
    fn rejects_bad_input() {
        let mut m = BeamProfile::default();
        m.nodes_m[1] = m.nodes_m[0];
        assert!(write_beam_profile(&m).is_err());
        m = BeamProfile::default();
        m.nodes_m[0][1] = f64::NAN;
        assert!(write_beam_profile(&m).is_err());
        m = BeamProfile::default();
        m.restraint_masks[0] = 64;
        assert!(write_beam_profile(&m).is_err());
    }
}

mod mesh;
mod rsn;
pub use mesh::{
    document_name, write_mesh_with_blocks, write_mesh_with_combinations, write_mesh_with_progress,
    write_mesh_with_section_styles, SectionStyle,
};
pub use rsn::{LoadCaseFactors, LoadCombination, Rsn, RSN_NAME_LIMIT};
