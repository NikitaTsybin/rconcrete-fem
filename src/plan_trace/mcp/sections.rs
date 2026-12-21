use rconcrete_rc_shell::{Input, CONCRETE, STEEL};
use serde::Deserialize;
use serde_json::{json, Value};

pub(in crate::plan_trace::app) struct Sections {
    pub(in crate::plan_trace::app) object_ids: Vec<Option<u64>>,
    pub(in crate::plan_trace::app) input: Input,
    pub(in crate::plan_trace::app) calculated: Option<std::sync::Arc<rconcrete_rc_shell::Output>>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    section_index: Option<usize>,
    object_id: Option<u64>,
    kind: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
    combination_id: Option<u64>,
    angle_deg: Option<f64>,
    areas_cm2_m: Option<[f64; 4]>,
}
impl Sections {
    pub(super) fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        let a: Args = serde_json::from_value(args).map_err(|e| e.to_string())?;
        let input = &self.input;
        let kind = |i: usize| {
            if input.groups[i].wall.is_some() {
                "wall"
            } else {
                "plate"
            }
        };
        let row = |i: usize| {
            let calculated = self
                .calculated
                .as_ref()
                .and_then(|output| output.cells.get(*input.groups[i].displays.first()?));
            json!({"calculated":calculated,"section_index":i,"element_id":input.groups[i].id,
            "object_id":self.object_ids[i],"kind":kind(i),"thickness_mm":input.groups[i].h})
        };
        if name == "fem_sections" {
            let limit = a.limit.unwrap_or(30);
            if !(1..=100).contains(&limit)
                || !matches!(a.kind.as_deref(), None | Some("wall" | "plate"))
            {
                return Err("Проверьте тип и limit".into());
            }
            let offset = a.offset.unwrap_or(0);
            let mut it = (0..input.groups.len())
                .filter(|&i| {
                    a.kind.as_deref().is_none_or(|v| v == kind(i))
                        && a.object_id.is_none_or(|id| self.object_ids[i] == Some(id))
                })
                .skip(offset);
            let rows: Vec<_> = it.by_ref().take(limit).map(row).collect();
            let next = it.next().map(|_| offset + rows.len());
            return Ok(json!({"sections":rows,"next_offset":next}));
        }
        let i = a.section_index.ok_or("Укажите section_index")?;
        let (s, demands) = input.section(i)?;
        let settings = s.settings;
        let material =
            json!({"concrete":CONCRETE[settings.concrete].0,"steel":STEEL[settings.steel].0});
        let demand = |id: u64| {
            demands
                .iter()
                .find(|d| d.id == id)
                .copied()
                .ok_or("Нет такого сочетания")
        };
        let supplied = || a.areas_cm2_m.ok_or("Укажите четыре площади areas_cm2_m");
        match name {
            "fem_forces" => {
                let rows = match a.combination_id {
                    Some(id) => vec![demand(id)?],
                    None => demands.clone(),
                };
                Ok(
                    json!({"section":row(i),"material":material,"settings":settings,"wall":s.wall,
                    "second_order":s.second_order,"before_wall_correction":true,
                    "units":"n [X,Y,XY] kN/m, m [X,Y,XY] kN m/m","demands":rows}),
                )
            }
            "fem_ndm_strip" => {
                let d = demand(a.combination_id.ok_or("Укажите combination_id")?)?;
                let deg = a
                    .angle_deg
                    .filter(|x| (0.0..=180.0).contains(x))
                    .ok_or("Укажите angle_deg от 0 до 180")?;
                let strip = s.strip(d, supplied()?, deg.to_radians())?;
                let action = |v: [f64; 2]| json!({"n_kn":v[0],"my_kn_m":v[1],"mz_kn_m":0.});
                Ok(
                    json!({"section":row(i),"material":material,"angle_deg":deg,"combination_id":d.id,
                    "width_mm":1000,"height_mm":s.thickness_mm,"areas_bottom_top_cm2":strip.areas_cm2,
                    "covers_bottom_top_mm":strip.covers_mm,"wall_effects":strip.wall_effects,
                    "design":action(strip.design),"design_reverse":strip.design_reverse.map(action),
                    "design_long":action(strip.design_long),"design_long_reverse":strip.design_long_reverse.map(action),
                    "normative":action(strip.normative),"normative_long":action(strip.normative_long),
                    "instructions":"N<0 — сжатие, My>0 растягивает низ. В НДМ отключить повторный продольный изгиб. Для design_long множитель Rb = 0.9. Эквивалентные площади не задают фактическую раскладку стержней."}),
                )
            }
            "fem_design" | "fem_check" => {
                let selected = if name == "fem_design" {
                    Some(s.design(&demands)?)
                } else {
                    None
                };
                let areas = match &selected {
                    Some(c) => c.areas,
                    None => supplied()?,
                };
                let v = s.check(&demands, areas)?;
                let passed = v.passed();
                let cracks = match v.cracks {
                    Ok(c) => {
                        json!({"short_mm":c.crack_short,"long_mm":c.crack_long,"utilization":c.utilization,
                        "critical_combination":c.critical.map(|p|p.combination),"angle_deg":c.critical.map(|p|p.angle_rad.to_degrees())})
                    }
                    Err(e) => json!({"error":e}),
                };
                Ok(
                    json!({"section":row(i),"method":"NDM","passed":passed,"areas_cm2_m":areas,
                    "strength_areas_cm2_m":selected.and_then(|c|c.strength_areas),"within_area_limits":v.within_area_limits,
                    "strength_failure":v.strength_failure.map(|p|json!({"combination_id":p.combination,"angle_deg":p.angle_rad.to_degrees()})),
                    "cracks":cracks,"wall_effects":v.wall_effects}),
                )
            }
            _ => Err("Неизвестный инструмент".into()),
        }
    }
}
