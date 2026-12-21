//! Read-only, local MCP over stdio. One explicitly supplied immutable FEM snapshot.
use rconcrete_rc_shell::{Input, CONCRETE, STEEL};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

#[derive(Deserialize)]
struct Snapshot {
    format: String,
    object_ids: Vec<Option<u64>>,
    input: Input,
}

const GUIDE:&str="Начните с fem_project и fem_sections. Снимок неизменяемый. section_index относится только к этому снимку. Местные оси оболочки, растяжение положительно. Порядок площадей в см²/м [X низ, X верх, Y низ, Y верх]. Для независимой проверки в НДМ используйте fem_ndm_strip. Не увеличивайте момент повторно. Подбор по одной полосе не проверяет всю оболочку.";
fn tools() -> Value {
    let idx = json!({"type":"integer","minimum":0,"description":"section_index из fem_sections"});
    let areas = json!({"type":"array","items":{"type":"number","exclusiveMinimum":0},"minItems":4,"maxItems":4,"description":"X низ, X верх, Y низ, Y верх, см²/м"});
    let tool = |name: &str, description: &str, props: Value, required: &[&str]| {
        json!({
            "name":name,"description":description,"annotations":{"readOnlyHint":true,"openWorldHint":false},
            "inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}
        })
    };
    let page = json!({"type":"integer","minimum":0});
    json!([
        tool(
            "fem_project",
            "Состав расчётного снимка и единицы.",
            json!({}),
            &[]
        ),
        tool(
            "fem_sections",
            "Список физических КЭ. Фильтры по объекту и типу, offset начинается с 0.",
            json!({
                "kind":{"enum":["wall","plate"]},"object_id":page,"offset":page,"limit":{"type":"integer","minimum":1,"maximum":100}
            }),
            &[]
        ),
        tool(
            "fem_forces",
            "Усилия по сочетаниям до поправки стены, параметры сечения.",
            json!({"section_index":idx,"combination_id":page}),
            &["section_index"]
        ),
        tool(
            "fem_design",
            "Подбор НДМ по всем сочетаниям с повторной проверкой.",
            json!({"section_index":idx}),
            &["section_index"]
        ),
        tool(
            "fem_check",
            "Проверка четырёх заданных площадей без подбора.",
            json!({"section_index":idx,"areas_cm2_m":areas}),
            &["section_index", "areas_cm2_m"]
        ),
        tool(
            "fem_ndm_strip",
            "Эквивалентная полоса 1 м для сопоставления с НДМ. Угол в градусах от местной X к Y.",
            json!({
                "section_index":idx,"combination_id":page,"angle_deg":{"type":"number","minimum":0,"maximum":180},"areas_cm2_m":areas
            }),
            &[
                "section_index",
                "combination_id",
                "angle_deg",
                "areas_cm2_m"
            ]
        )
    ])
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
impl Snapshot {
    fn validate(&self) -> Result<(), String> {
        if self.format != "rconcrete.fem.shell.v1"
            || self.input.groups.is_empty()
            || self.object_ids.len() != self.input.groups.len()
            || self.input.combinations.is_empty()
        {
            return Err("Нужен снимок FEM с рассчитанными оболочками и сочетаниями".into());
        }
        for g in &self.input.groups {
            g.settings.validate_source()?;
            g.settings.validate(g.h)?;
            if g.displays.is_empty() || g.displays.iter().any(|&i| i >= self.input.display_count) {
                return Err("Неверный индекс КЭ".into());
            }
        }
        Ok(())
    }
    fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        let catalog = tools();
        let schema = &catalog
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .ok_or("Неизвестный инструмент")?["inputSchema"];
        let obj = args.as_object().ok_or("Нужен объект аргументов")?;
        if obj
            .iter()
            .any(|(k, v)| schema["properties"].get(k).is_none() || v.is_null())
        {
            return Err("Неизвестный или пустой аргумент".into());
        }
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
            json!({"section_index":i,"element_id":input.groups[i].id,
            "object_id":self.object_ids[i],"kind":kind(i),"thickness_mm":input.groups[i].h})
        };
        if name == "fem_project" {
            let walls = input.groups.iter().filter(|g| g.wall.is_some()).count();
            return Ok(
                json!({"format":self.format,"walls":walls,"plates":input.groups.len()-walls,
                "load_cases":input.cases.len(),"combinations":input.combinations.iter().map(|c|c.id).collect::<Vec<_>>(),
                "second_order":input.nonlinear_offset.is_some(),"instructions":GUIDE}),
            );
        }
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

#[derive(Default)]
enum State {
    #[default]
    New,
    Initializing,
    Ready,
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
fn dispatch(s: &Snapshot, state: &mut State, msg: Value) -> Option<Value> {
    let Some(method) = msg["method"].as_str().filter(|_| msg["jsonrpc"] == "2.0") else {
        return Some(error(&Value::Null, -32600, "Invalid request"));
    };
    let Some(id) = msg.get("id") else {
        if method == "notifications/initialized" && matches!(state, State::Initializing) {
            *state = State::Ready;
        }
        return None;
    };
    if !id.is_string() && !id.is_number() {
        return Some(error(&Value::Null, -32600, "Invalid id"));
    }
    let p = &msg["params"];
    let result = match method {
        "initialize" if matches!(state, State::New) => {
            let Some(version) = p["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Missing protocolVersion"));
            };
            let protocol = match version {
                "2025-03-26" | "2025-06-18" | "2025-11-25" => version,
                _ => "2025-11-25",
            };
            *state = State::Initializing;
            json!({"protocolVersion":protocol,"capabilities":{"tools":{"listChanged":false}},
                "serverInfo":{"name":"rconcrete-fem","version":env!("CARGO_PKG_VERSION")},"instructions":GUIDE})
        }
        "ping" => json!({}),
        _ if !matches!(state, State::Ready) => return Some(error(id, -32002, "Not initialized")),
        "tools/list" => json!({"tools":tools()}),
        "tools/call" => {
            let Some(name) = p["name"].as_str() else {
                return Some(error(id, -32602, "Missing name"));
            };
            let args = p.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match s.call(name, args) {
                Ok(v) => {
                    json!({"content":[{"type":"text","text":v.to_string()}],"structuredContent":v,"isError":false})
                }
                Err(e) => json!({"content":[{"type":"text","text":e}],"isError":true}),
            }
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("Usage: fem_mcp <model.fem-mcp.json>")?;
    let snapshot: Snapshot =
        serde_json::from_reader(io::BufReader::new(std::fs::File::open(path)?))?;
    snapshot.validate()?;
    let mut state = State::New;
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let reply = match serde_json::from_str(&line) {
            Ok(v) => dispatch(&snapshot, &mut state, v),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(v) = reply {
            writeln!(out, "{v}")?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn example() -> Snapshot {
        serde_json::from_value(json!({"format":"rconcrete.fem.shell.v1","object_ids":[977],"input":{
            "groups":[{"id":11,"displays":[0],"h":200,"settings":{"wall_height":true,"asby":35},
                "wall":{"surface":0,"height_m":3,"effective_m":3}}],
            "display_count":1,"cases":{"1":[{"n":[0,-1000,0],"m":[0,0,0]}]},
            "combinations":[{"id":4,"design":[[1,1]],"design_long":[[1,1]],"normative":[[1,1]],"normative_long":[[1,1]]}]
        }})).unwrap()
    }
    #[test]
    fn lifecycle_and_scope() {
        let s = example();
        s.validate().unwrap();
        let mut state = State::New;
        let mut send = |v| dispatch(&s, &mut state, v);
        let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
        assert!(send(list.clone()).unwrap()["error"].is_object());
        assert_eq!(send(json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})).unwrap()["result"]["protocolVersion"],"2025-06-18");
        assert!(send(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        assert_eq!(
            send(list).unwrap()["result"]["tools"]
                .as_array()
                .unwrap()
                .len(),
            6
        );
        assert!(s.call("fem_project", json!({"path":"other"})).is_err());
        assert!(s
            .call(
                "fem_check",
                json!({"section_index":0,"areas_cm2_m":[1,2,3,-4]})
            )
            .is_err());
        assert_eq!(
            s.call("fem_sections", json!({"kind":"wall","object_id":977}))
                .unwrap()["sections"][0]["element_id"],
            11
        );
    }
    #[test]
    fn round_trip_and_signed_strip() {
        let s = example();
        let v = s.call("fem_design", json!({"section_index":0})).unwrap();
        let check = s
            .call(
                "fem_check",
                json!({"section_index":0,"areas_cm2_m":v["areas_cm2_m"]}),
            )
            .unwrap();
        assert_eq!(check["passed"], true);
        let strip=s.call("fem_ndm_strip",json!({"section_index":0,"combination_id":4,"angle_deg":90,"areas_cm2_m":[5,5,5,5]})).unwrap();
        let my = strip["design"]["my_kn_m"].as_f64().unwrap();
        assert!((my - 13.02658).abs() < 1e-4);
        assert_eq!(strip["design_reverse"]["my_kn_m"], -my);
        assert_eq!(strip["design"]["n_kn"], -1000.);
        assert_eq!(strip["normative"]["my_kn_m"], 0.);
    }
}
