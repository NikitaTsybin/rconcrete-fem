//! Small OOXML writer for SAF tables. Shared strings/default namespaces/dimensions
//! are intentional: the legacy NanoXLSX reader in SAPFIR 2021 needs this layout.
use std::collections::BTreeMap;
use std::io::{Cursor, Write};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Cell {
    Text(String),
    Number(f64),
    Empty,
}
impl From<&str> for Cell {
    fn from(v: &str) -> Self {
        Self::Text(v.into())
    }
}
impl From<String> for Cell {
    fn from(v: String) -> Self {
        Self::Text(v)
    }
}
impl From<f64> for Cell {
    fn from(v: f64) -> Self {
        Self::Number(v)
    }
}
#[derive(Clone)]
pub(super) struct Table {
    pub name: String,
    pub rows: Vec<Vec<Cell>>,
}
pub(super) fn xml(s: &str) -> String {
    s.chars()
        .filter(|&c| c >= ' ' || matches!(c, '\n' | '\r' | '\t'))
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn column(mut n: usize) -> String {
    let mut out = String::new();
    while n > 0 {
        n -= 1;
        out.insert(0, (b'A' + (n % 26) as u8) as char);
        n /= 26;
    }
    out
}
const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
// SAPFIR 2021's NanoXLSX reader unconditionally reads this part, even when
// no cell requests a style. An absent styles.xml aborts before any sheet is read.
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;
pub(super) fn encode(tables: &[Table]) -> Result<Vec<u8>, String> {
    let mut strings = Vec::new();
    let mut ids = BTreeMap::new();
    let mut references = 0usize;
    for table in tables {
        if table.rows.len() > 1_048_576 {
            return Err("SAF: превышен лимит строк XLSX".into());
        }
        for row in &table.rows {
            for cell in row {
                if let Cell::Text(s) = cell {
                    references += 1;
                    if s.chars().count() > 32_767 {
                        return Err("SAF: слишком длинное значение ячейки".into());
                    }
                    if !ids.contains_key(s) {
                        ids.insert(s.clone(), strings.len());
                        strings.push(s.clone());
                    }
                }
                if matches!(cell, Cell::Number(n) if !n.is_finite()) {
                    return Err("SAF: нечисловое/бесконечное значение".into());
                }
            }
        }
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut put = |name: &str, text: String| -> Result<(), String> {
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        zip.write_all(text.as_bytes()).map_err(|e| e.to_string())
    };
    put("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>".into())?;
    let mut workbook = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"{NS}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>");
    let mut rels =
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">"
            .to_owned();
    let mut content = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml\"/>".to_owned();
    for (index, table) in tables.iter().enumerate() {
        let i = index + 1;
        workbook.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{i}\" r:id=\"rId{i}\"/>",
            xml(&table.name)
        ));
        rels.push_str(&format!("<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"));
        content.push_str(&format!("<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"));
        let cols = table.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
        if cols > 16_384 {
            return Err("SAF: превышен лимит столбцов XLSX".into());
        }
        let mut sheet = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"{NS}\"><dimension ref=\"A1:{}{}\"/><sheetData>", column(cols), table.rows.len().max(1));
        for (r, row) in table.rows.iter().enumerate() {
            sheet.push_str(&format!("<row r=\"{}\">", r + 1));
            for (c, cell) in row.iter().enumerate() {
                let at = format!("{}{}", column(c + 1), r + 1);
                match cell {
                    Cell::Empty => {}
                    Cell::Number(n) => sheet.push_str(&format!("<c r=\"{at}\"><v>{n}</v></c>")),
                    Cell::Text(s) => {
                        sheet.push_str(&format!("<c r=\"{at}\" t=\"s\"><v>{}</v></c>", ids[s]))
                    }
                }
            }
            sheet.push_str("</row>");
        }
        sheet.push_str("</sheetData></worksheet>");
        put(&format!("xl/worksheets/sheet{i}.xml"), sheet)?;
    }
    workbook.push_str("</sheets></workbook>");
    rels.push_str("<Relationship Id=\"styles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>");
    rels.push_str("<Relationship Id=\"strings\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/></Relationships>");
    content.push_str("<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>");
    content.push_str("</Types>");
    let mut shared = format!(
        "<sst xmlns=\"{NS}\" count=\"{}\" uniqueCount=\"{}\">",
        references,
        strings.len()
    );
    for s in strings {
        shared.push_str(&format!(
            "<si><t xml:space=\"preserve\">{}</t></si>",
            xml(&s)
        ));
    }
    shared.push_str("</sst>");
    put("xl/workbook.xml", workbook)?;
    put("xl/styles.xml", STYLES.into())?;
    put("xl/_rels/workbook.xml.rels", rels)?;
    put("xl/sharedStrings.xml", shared)?;
    put("[Content_Types].xml", content)?;
    zip.finish()
        .map(|c| c.into_inner())
        .map_err(|e| e.to_string())
}
