use super::mesh::append_string;

/// Name length supported by LIRA 2021's combination editor.
pub const RSN_NAME_LIMIT: usize = 48;
pub(super) const SP20_NORM_CODE: u16 = 7;

#[derive(Default)]
pub struct Rsn {
    pub columns: Vec<LoadCombination>,
    /// One pair of load parameters per case, in export order.
    pub case_factors: Vec<LoadCaseFactors>,
}

pub struct LoadCaseFactors {
    pub reliability: f64,
    pub duration_fraction: f64,
}

/// An editable column in LIRA's table of calculated load combinations (РСН).
pub struct LoadCombination {
    pub name: String,
    /// One signed factor per exported load case, in export order.
    pub factors: Vec<f64>,
}

pub(super) struct RsnTables {
    pub legacy: Vec<u8>,
    pub current: Vec<u8>,
    pub column_count: usize,
}

// Defaults saved by the SP 20 generator in LIRA 2021 R2.3.1.
// The exported user columns carry their own factors in the load case rows.
const SP20_NORM_FACTORS: [[f32; 9]; 7] = [
    [1., 1., 0.95, 1., 0.9, 0.7, 0., 0., 0.7],
    [0.9, 0.8, 0.8, 0.5, 0.5, 0.5, 1., 0., 0.5],
    [1., 1., 0.95, 0.8, 0.8, 0.8, 0., 1., 0.8],
    [0.; 9],
    [0.; 9],
    [0.; 9],
    [0.; 9],
];

impl RsnTables {
    pub fn norm_factors() -> impl Iterator<Item = u8> {
        [7u32, 9].into_iter().flat_map(u32::to_le_bytes).chain(
            SP20_NORM_FACTORS
                .into_iter()
                .flatten()
                .flat_map(f32::to_le_bytes),
        )
    }

    pub fn encode(cases: &[&str], rsn: &Rsn) -> Result<Option<Self>, String> {
        let combinations = &rsn.columns;
        if combinations.is_empty() {
            return Ok(None);
        }
        if combinations.len() > 1000 {
            return Err("Таблица РСН ЛИРА вмещает до 1000 колонок".into());
        }
        if rsn.case_factors.len() != cases.len() {
            return Err("Число строк параметров РСН не совпадает с числом загружений".into());
        }
        let column_count = combinations.len() as u32;
        let case_count = cases.len() as u32;
        let mut legacy = Vec::new();
        for value in [
            1u32,
            u32::from(SP20_NORM_CODE),
            0,
            1,
            1,
            column_count,
            case_count,
        ] {
            legacy.extend(value.to_le_bytes());
        }
        legacy.extend(Self::norm_factors());
        for combination in combinations {
            if combination.factors.len() != cases.len() {
                return Err(format!(
                    "РСН «{}»: число коэффициентов не совпадает с числом загружений",
                    combination.name
                ));
            }
            if combination.name.chars().any(char::is_control) {
                return Err(format!(
                    "РСН «{}»: имя содержит управляющий символ",
                    combination.name
                ));
            }
            if combination.name.chars().count() > RSN_NAME_LIMIT {
                return Err(format!(
                    "РСН «{}»: имя должно содержать до {RSN_NAME_LIMIT} символов",
                    combination.name
                ));
            }
            append_string(&mut legacy, &combination.name)
                .map_err(|err| format!("РСН «{}»: {err}", combination.name))?;
        }
        legacy.extend(case_count.to_le_bytes());
        let mut current = legacy.clone();
        for (i, name) in cases.iter().enumerate() {
            let start = legacy.len();
            legacy.extend((i as u32 + 1).to_le_bytes());
            append_string(&mut legacy, name)?;
            legacy.extend([0; 16]);
            legacy.extend(column_count.to_le_bytes());
            legacy.extend([0; 4]);
            for combination in combinations {
                let factor = combination.factors[i];
                let encoded = factor as f32;
                if !encoded.is_finite() || (encoded == 0. && factor != 0.) {
                    return Err(format!(
                        "РСН «{}»: коэффициент для загружения {name} вне диапазона ЛИРА",
                        combination.name
                    ));
                }
                legacy.extend(encoded.to_le_bytes());
            }
            let parameters = &rsn.case_factors[i];
            for (label, factor) in [
                ("коэффициент надёжности", parameters.reliability),
                ("доля длительности", parameters.duration_fraction),
            ] {
                let encoded = factor as f32;
                if factor < 0. || !encoded.is_finite() || (encoded == 0. && factor != 0.) {
                    return Err(format!("Загружение «{name}»: {label} вне диапазона ЛИРА"));
                }
                legacy.extend(encoded.to_le_bytes());
            }
            current.extend(&legacy[start..]);
            current.extend([0; 8]);
        }
        current.resize(current.len() + 4 * combinations.len(), 0);
        current.extend(1u32.to_le_bytes());
        current.extend(1u32.to_le_bytes());
        append_string(&mut current, "СП 20.13330.2011/2016_1")?;
        current.extend([0; 4]);
        Ok(Some(Self {
            legacy,
            current,
            column_count: combinations.len(),
        }))
    }
}
