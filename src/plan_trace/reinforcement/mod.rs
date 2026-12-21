//! FEM adapter. Plate and wall mechanics live in rconcrete-rc-shell.
pub mod column;
#[cfg(any(test, feature = "inference-bench"))]
pub use rconcrete_rc_shell::benchmark_strength_model;
#[cfg(all(feature = "inference-bench", target_arch = "wasm32"))]
pub use rconcrete_rc_shell::ml;
#[cfg(target_arch = "wasm32")]
pub use rconcrete_rc_shell::Snapshot;
#[cfg(test)]
pub use rconcrete_rc_shell::{benchmark_batch, benchmark_ml_vs_mechanics};
pub use rconcrete_rc_shell::{
    ndm, run, AreaView, Forces, Group, Input, Method, Output, Progress, Settings as ShellSettings,
    Wall, CONCRETE, STAGES, STEEL,
};
#[cfg(target_arch = "wasm32")]
use {
    rconcrete_rc_shell::DesignJob,
    std::sync::{atomic::AtomicBool, Arc},
};

/// Preserve the flat JSON representation of design records in FEM projects.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    #[serde(default, skip_serializing_if = "column::Layout::is_default")]
    pub column: column::Layout,
    #[serde(flatten)]
    pub shell: ShellSettings,
}

impl std::ops::Deref for Settings {
    type Target = ShellSettings;
    fn deref(&self) -> &Self::Target {
        &self.shell
    }
}
impl std::ops::DerefMut for Settings {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.shell
    }
}

/// FEM owns the load factors, including fixed variants for recovered loads.
pub(super) fn combinations(
    combinations: &[super::load_combinations::Combination],
    cases: &[super::loads::LoadCase],
) -> Result<Vec<rconcrete_rc_shell::Combination>, String> {
    use super::load_combinations::Variant;
    combinations
        .iter()
        .map(|c| {
            Ok(rconcrete_rc_shell::Combination {
                id: c.id,
                design: c.weights(cases, Variant::Design)?,
                design_long: c.weights(cases, Variant::DesignLong)?,
                normative: c.weights(cases, Variant::Normative)?,
                normative_long: c.weights(cases, Variant::NormativeLong)?,
            })
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
pub fn worker_run(
    text: &str,
    callback: &js_sys::Function,
) -> Result<String, wasm_bindgen::JsValue> {
    let error = |e: String| wasm_bindgen::JsValue::from_str(&e);
    let input: Input = serde_json::from_str(text).map_err(|e| error(e.to_string()))?;
    let progress = Arc::new(Progress::default());
    let report = || -> Result<(), wasm_bindgen::JsValue> {
        let json =
            serde_json::to_string(&Snapshot::read(&progress)).map_err(|e| error(e.to_string()))?;
        callback.call1(
            &wasm_bindgen::JsValue::NULL,
            &wasm_bindgen::JsValue::from_str(&json),
        )?;
        Ok(())
    };
    report()?;
    let mut job =
        DesignJob::new(input, progress.clone(), Arc::new(AtomicBool::new(false))).map_err(error)?;
    let mut last = web_time::Instant::now();
    let mut stage = 0;
    while job.step().map_err(error)? {
        if last.elapsed().as_millis() >= 80 || job.stage() != stage {
            report()?;
            last = web_time::Instant::now();
            stage = job.stage();
        }
    }
    report()?;
    serde_json::to_string(&job.finish()).map_err(|e| error(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_trace::{
        load_combinations::{Combination, Variant},
        loads::LoadCase,
    };

    #[test]
    fn shell_input_uses_fem_weights_and_fixed_variants() {
        let mut load = LoadCase::new(17);
        load.gamma_f = 1.25;
        load.gamma_l = 0.5;
        let mut c = Combination::new(3, [17]);
        c.coefficients.insert(17, 2.);
        let mut fixed = c.clone();
        fixed.id = 4;
        fixed.fixed_variant = Some(Variant::NormativeLong);
        let out = combinations(&[c, fixed], &[load]).unwrap();
        assert_eq!(out[0].design, [(17, 2.)]);
        assert_eq!(out[0].design_long, [(17, 1.)]);
        assert_eq!(out[0].normative, [(17, 1.6)]);
        assert_eq!(out[0].normative_long, [(17, 0.8)]);
        assert_eq!(out[1].design, [(17, 0.8)]);
        assert_eq!(out[1].normative_long, out[1].design);
    }

    #[test]
    fn legacy_flat_layout_keeps_plate_and_column_data() {
        let settings: Settings =
            serde_json::from_str(r#"{"asby":42.5,"column":{"symmetric":false}}"#).unwrap();
        assert_eq!(settings.asby, 42.5);
        assert_eq!(settings.asty, ShellSettings::default().asty);
        assert!(!settings.column.symmetric);
        let saved = serde_json::to_value(settings).unwrap();
        assert!(saved.get("shell").is_none());
        assert_eq!(saved["asby"], 42.5);
        assert_eq!(saved["column"]["symmetric"], false);
        assert_eq!(serde_json::from_value::<Settings>(saved).unwrap(), settings);
    }
}
