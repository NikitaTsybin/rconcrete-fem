#![allow(dead_code)]
//! Independent ASCII DXF oracle extraction, never used by the DWG reader.
use std::path::PathBuf;
#[derive(Debug)]
pub struct Record {
    pub kind: String,
    pub fields: Vec<(i32, String)>,
}
impl Record {
    pub fn text(&self, code: i32) -> Option<&str> {
        self.fields
            .iter()
            .find(|(c, _)| *c == code)
            .map(|(_, s)| s.as_str())
    }
    pub fn number(&self, code: i32, default: f64) -> f64 {
        self.text(code).map_or(default, |s| s.parse().unwrap())
    }
    pub fn point(&self, base: i32, default: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| self.number(base + i as i32 * 10, default[i]))
    }
    pub fn handle(&self) -> u64 {
        u64::from_str_radix(self.text(5).unwrap(), 16).unwrap()
    }
}
pub fn path(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").expect("fixture directory")).join(name)
}
pub fn drawing() -> mini_fem_dwg_reader::Drawing {
    drawing_file("example_2000.dwg")
}
pub fn drawing_file(name: &str) -> mini_fem_dwg_reader::Drawing {
    mini_fem_dwg_reader::read(&std::fs::read(path(name)).unwrap(), &Default::default()).unwrap()
}
pub fn records() -> Vec<Record> {
    records_file("example_2000.dxf")
}
pub fn records_file(name: &str) -> Vec<Record> {
    let bytes = std::fs::read(path(name)).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len() % 2, 0);
    let mut out: Vec<Record> = Vec::new();
    for p in lines.chunks_exact(2) {
        let code = p[0].trim().parse().unwrap();
        let value = p[1].trim();
        if code == 0 {
            out.push(Record {
                kind: value.into(),
                fields: Vec::new(),
            });
        } else if let Some(last) = out.last_mut() {
            last.fields.push((code, value.into()));
        }
    }
    out
}
pub fn close(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{a} vs {b}");
}
pub fn point(a: [f64; 3], b: [f64; 3]) {
    for (a, b) in a.into_iter().zip(b) {
        close(a, b);
    }
}
