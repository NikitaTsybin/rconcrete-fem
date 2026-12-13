//! SPF 2021 archive tables. Pure std; no runtime SDK, COM, Python or file access.
//! Input is a native 11.1.3.103 archive or the corresponding complete kind block.
//! Unparsed graphics/library and load-definition bytes are retained from the seed.
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct Material {
    pub id: u64,
    pub guid: String,
    pub name: String,
    pub e_mpa: f64,
    pub nu: f64,
    pub density: f64,
    pub alpha: f64,
}
#[derive(Clone, Debug)]
pub struct Case {
    pub id: u32,
    pub name: String,
    pub action: u32,
    pub gamma: f64,
    pub long_factor: f64,
}
#[derive(Clone, Debug)]
pub struct Combination {
    pub name: String,
    /// Coefficients in the order of the supplied cases, not numeric case IDs.
    pub factors: Vec<f64>,
}
type Res<T> = Result<T, String>;
const BEGIN: &[u8] = b"TagSyncBegin";
const END: &[u8] = b"TagSyncEnd  ";
const MAX_BYTES: usize = 256 * 1024 * 1024;
const MAX_ITEMS: usize = 100_000;
const MAX_COMBOS: usize = 10_000;
const MAX_TEXT: usize = 1_000_000;

struct Read<'a> {
    d: &'a [u8],
    p: usize,
}
impl<'a> Read<'a> {
    fn bytes(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.p.checked_add(n).ok_or("Переполнение длины SPF")?;
        let v = self.d.get(self.p..end).ok_or("Обрезана таблица SPF")?;
        self.p = end;
        Ok(v)
    }
    fn u16(&mut self) -> Res<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Res<u64> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn f64(&mut self) -> Res<f64> {
        Ok(f64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn expect(&mut self, expected: u32) -> Res<()> {
        if self.u32()? != expected {
            return Err("Неподдерживаемая версия/схема таблицы SPF".into());
        }
        Ok(())
    }
    fn count(&mut self, max: usize) -> Res<usize> {
        let n = self.u32()? as usize;
        if n > max {
            return Err("Превышен предел количества записей SPF".into());
        }
        Ok(n)
    }
    fn text(&mut self) -> Res<String> {
        if self.bytes(3)? != [255, 254, 255] {
            return Err("Не распознана UTF16 CString в таблице SPF".into());
        }
        let mut n = self.bytes(1)?[0] as usize;
        if n == 255 {
            n = self.u16()? as usize;
            if n == 65535 {
                n = self.u32()? as usize;
            }
        }
        if n > MAX_TEXT {
            return Err("Слишком длинная строка SPF".into());
        }
        let words: Vec<_> = self
            .bytes(n.checked_mul(2).ok_or("Переполнение UTF16")?)?
            .chunks_exact(2)
            .map(|v| u16::from_le_bytes([v[0], v[1]]))
            .collect();
        String::from_utf16(&words).map_err(|_| "Повреждена UTF16 строка SPF".into())
    }
    fn vector(&mut self) -> Res<Vec<f64>> {
        self.expect(1)?;
        let n = self.count(MAX_COMBOS)?;
        if n > self.d.len().saturating_sub(self.p) / 8 {
            return Err("Обрезана матрица SPF".into());
        }
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            let x = self.f64()?;
            if !x.is_finite() {
                return Err("Нечисловой коэффициент сочетания SPF".into());
            }
            v.push(x);
        }
        Ok(v)
    }
}
fn u32_at(d: &[u8], p: usize) -> Res<u32> {
    Read { d, p }.u32()
}
fn add(out: &mut Vec<u8>, bytes: &[u8]) -> Res<()> {
    if out
        .len()
        .checked_add(bytes.len())
        .is_none_or(|n| n > MAX_BYTES)
    {
        return Err("Таблица SPF превышает256МБ".into());
    }
    out.extend_from_slice(bytes);
    Ok(())
}
fn text(out: &mut Vec<u8>, s: &str) -> Res<()> {
    let n = s.encode_utf16().count();
    if n > MAX_TEXT || s.contains('\0') {
        return Err("Недопустимая длина/нулевой символ в имени SPF".into());
    }
    add(out, &[255, 254, 255])?;
    if n < 255 {
        add(out, &[n as u8])?;
    } else {
        add(out, &[255])?;
        if n < 65535 {
            add(out, &(n as u16).to_le_bytes())?;
        } else {
            add(out, &65535u16.to_le_bytes())?;
            add(out, &(n as u32).to_le_bytes())?;
        }
    }
    if out.len().checked_add(n * 2).is_none_or(|v| v > MAX_BYTES) {
        return Err("Строка превышает размер таблицы SPF".into());
    }
    for v in s.encode_utf16() {
        out.extend_from_slice(&v.to_le_bytes());
    }
    Ok(())
}
fn pad(out: &mut Vec<u8>) -> Res<()> {
    let n = (16 - out.len() % 16) % 16;
    add(out, &b"________________"[..n])
}
fn marker(out: &mut Vec<u8>, tag: &[u8], kind: u32) -> Res<()> {
    add(out, tag)?;
    add(out, &kind.to_le_bytes())
}
fn finish(out: &mut Vec<u8>, kind: u32) -> Res<()> {
    pad(out)?;
    marker(out, END, kind)
}
fn padding(d: &[u8]) -> Res<()> {
    if d.len() > 15 || d.iter().any(|b| *b != b'_') {
        return Err("Неподдерживаемое выравнивание таблицы SPF".into());
    }
    Ok(())
}
fn section(seed: &[u8], wanted: u32) -> Res<&[u8]> {
    if seed.len() > MAX_BYTES {
        return Err("Шаблон SPF превышает256МБ".into());
    }
    let bare = seed.starts_with(BEGIN) && u32_at(seed, 12)? == wanted;
    if !bare
        && (seed.get(32..47) != Some(b"Prog-SAPFIR.EXE") || seed.get(52..62) != Some(b"11.1.3.103"))
    {
        return Err("Таблицы поддерживают только подтверждённый SPF2021 11.1.3.103".into());
    }
    let mut stack = Vec::new();
    let mut found = None;
    let mut p = if bare { 0 } else { 192 };
    let mut count = 0;
    while p + 12 <= seed.len() {
        let begin = &seed[p..p + 12] == BEGIN;
        let end = &seed[p..p + 12] == END;
        if !begin && !end {
            p += 1;
            continue;
        }
        let kind = u32_at(seed, p + 12)?;
        count += 1;
        if count > 1_000_000 || stack.len() > 128 {
            return Err("Превышен предел блоков/вложенности SPF".into());
        }
        if begin {
            if kind == 777 && p + 16 == seed.len() && stack.is_empty() {
                break;
            }
            stack.push((kind, p));
        } else {
            let (old, start) = stack.pop().ok_or("Лишний конец блока SPF")?;
            if old != kind {
                return Err("Не совпадают парные теги SPF".into());
            }
            if kind == wanted && stack.is_empty() {
                if found.is_some() {
                    return Err("Неоднозначный корневой раздел SPF".into());
                }
                if start % 16 != 0 {
                    return Err("Раздел SPF не выровнен на16байт".into());
                }
                found = Some(&seed[start..p + 16]);
            }
        }
        p += 16;
    }
    if !stack.is_empty() {
        return Err("Не завершён блок SPF".into());
    }
    let block = found.ok_or("Не найден корневой раздел SPF")?;
    if bare && block.len() != seed.len() {
        return Err("Лишние данные после отдельного раздела SPF".into());
    }
    Ok(block)
}
fn guid(s: &str) -> Res<[u8; 16]> {
    let s = s
        .strip_prefix('{')
        .and_then(|v| v.strip_suffix('}'))
        .unwrap_or(s);
    let b = s.as_bytes();
    if b.len() != 36 || [8, 13, 18, 23].iter().any(|&p| b[p] != b'-') {
        return Err("Недопустимый GUID материала".into());
    }
    let mut raw = [0; 16];
    let mut digits = b.iter().copied().filter(|v| *v != b'-');
    for value in &mut raw {
        let a = (digits.next().unwrap() as char)
            .to_digit(16)
            .ok_or("Недопустимый GUID")?;
        let z = (digits.next().unwrap() as char)
            .to_digit(16)
            .ok_or("Недопустимый GUID")?;
        *value = (a * 16 + z) as u8;
    }
    raw[..4].reverse();
    raw[4..6].reverse();
    raw[6..8].reverse();
    if raw == [0; 16] {
        return Err("Нулевой GUID материала".into());
    }
    Ok(raw)
}
struct MatRecord {
    id: u64,
    name: String,
    guid: [u8; 16],
    opaque: [u8; 12],
    comment: String,
    tail: [u8; 166],
}
struct MatTable<'a> {
    block: &'a [u8],
    header: usize,
    records: Vec<MatRecord>,
    after: usize,
    child: usize,
}
fn mat_records(d: &[u8], header: usize) -> Res<(Vec<MatRecord>, usize)> {
    let mut r = Read { d, p: header };
    r.expect(8)?;
    if r.u64()? != 1 {
        return Err("Неподдерживаемая физическая библиотека SPF".into());
    }
    let next = r.u32()?;
    let n = r.count(MAX_ITEMS)?;
    if n > r.d.len().saturating_sub(r.p) / 222 {
        return Err("Обрезаны материалы SPF".into());
    }
    if n == 0 {
        return Err("В шаблоне нет записи физического материала".into());
    }
    let mut rows = Vec::with_capacity(n);
    let mut ids = HashSet::new();
    let mut guids = HashSet::new();
    for _ in 0..n {
        r.expect(251)?;
        r.expect(9)?;
        r.expect(1)?;
        let id = r.u64()?;
        if id == 0 || id >= next as u64 || !ids.insert(id) {
            return Err("Некорректный ID/счётчик материала в шаблоне SPF".into());
        }
        let name = r.text()?;
        let guid = r.bytes(16)?.try_into().unwrap();
        if guid == [0; 16] || !guids.insert(guid) {
            return Err("Некорректный/повторный GUID материала в шаблоне".into());
        }
        let opaque = r.bytes(12)?.try_into().unwrap();
        let comment = r.text()?;
        let tail = r.bytes(166)?.try_into().unwrap();
        rows.push(MatRecord {
            id,
            name,
            guid,
            opaque,
            comment,
            tail,
        });
    }
    Ok((rows, r.p))
}
fn mat_table(seed: &[u8]) -> Res<MatTable<'_>> {
    let block = section(seed, 1)?;
    if u32_at(block, 16)? != 16 {
        return Err("Неподдерживаемая версия kind1".into());
    }
    let limit = block.len().checked_sub(16).ok_or("Обрезан kind1")?;
    let mut found = None;
    for p in 20..limit.saturating_sub(20) {
        if block.get(p..p + 12) != Some(&[8, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]) {
            continue;
        }
        let Ok((records, after)) = mat_records(&block[..limit], p) else {
            continue;
        };
        if block.get(after..after + 8) != Some(&[1, 0, 0, 0, 4, 0, 0, 0]) {
            continue;
        }
        let child = (after + 8 + 15) & !15;
        if padding(
            block
                .get(after + 8..child)
                .ok_or("Обрезано выравнивание kind1")?,
        )
        .is_err()
            || block.get(child..child + 12) != Some(BEGIN)
            || u32_at(block, child + 12).ok() != Some(29)
        {
            continue;
        }
        if found.is_some() {
            return Err("Неоднозначная таблица физических материалов kind1".into());
        }
        found = Some(MatTable {
            block,
            header: p,
            records,
            after,
            child,
        });
    }
    found.ok_or("Не распознаны границы физических материалов kind1".into())
}

/// Replaces only the physical material list. Graphic records and nested kind29
/// remain byte-identical; their position is adjusted by native underscore padding.
/// An empty request preserves the native table, including its default materials.
pub fn materials(seed: &[u8], wanted: &[Material]) -> Res<Vec<u8>> {
    let table = mat_table(seed)?;
    if wanted.is_empty() {
        return Ok(table.block.to_vec());
    }
    if wanted.len() > MAX_ITEMS {
        return Err("Слишком много физических материалов".into());
    }
    let mut ids = HashSet::new();
    let mut guids = HashSet::new();
    let mut parsed = Vec::with_capacity(wanted.len());
    let mut next = u32_at(table.block, table.header + 12)?;
    for m in wanted {
        if m.id == 0 || m.id >= u32::MAX as u64 || !ids.insert(m.id) {
            return Err("ID материала повторяется/не помещается в счётчик SPF".into());
        }
        let g = guid(&m.guid)?;
        if !guids.insert(g) {
            return Err("GUID материала повторяется".into());
        }
        if !m.e_mpa.is_finite()
            || m.e_mpa <= 0.
            || !m.nu.is_finite()
            || !(0.0..0.5).contains(&m.nu)
            || !m.density.is_finite()
            || m.density < 0.
            || !m.alpha.is_finite()
        {
            return Err("Недопустимые E/nu/плотность/температурный коэффициент материала".into());
        }
        next = next.max(m.id as u32 + 1);
        parsed.push(g);
    }
    let mut out = table.block[..table.header + 12].to_vec();
    add(&mut out, &next.to_le_bytes())?;
    add(&mut out, &(wanted.len() as u32).to_le_bytes())?;
    for (m, g) in wanted.iter().zip(parsed) {
        let existing = table.records.iter().find(|v| v.guid == g);
        let base = existing.unwrap_or(&table.records[0]);
        for value in [251u32, 9, 1] {
            add(&mut out, &value.to_le_bytes())?;
        }
        add(&mut out, &m.id.to_le_bytes())?;
        text(&mut out, &m.name)?;
        add(&mut out, &g)?;
        add(&mut out, &base.opaque)?;
        text(&mut out, existing.map_or("", |v| v.comment.as_str()))?;
        let mut tail = base.tail;
        // Generic native SAF materials have zero grade/design GUID links here.
        // Existing GUIDs retain their native design metadata; new GUIDs do not
        // inherit an unrelated concrete/steel grade from the seed.
        if existing.is_none() {
            tail[80..].fill(0);
        }
        for (offset, value) in [(0, m.e_mpa), (8, m.nu), (16, m.density), (24, m.alpha)] {
            tail[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        add(&mut out, &tail)?;
    }
    add(&mut out, &table.block[table.after..table.after + 8])?;
    pad(&mut out)?;
    add(&mut out, &table.block[table.child..])?;
    // Empty output lists cannot provide their own template, but remain a valid
    // counted representation. Other output lists are reparsed as a final check.
    if !wanted.is_empty() {
        let check = mat_table(&out)?;
        if check.records.len() != wanted.len()
            || check
                .records
                .iter()
                .zip(wanted)
                .any(|(r, w)| r.id != w.id || r.name != w.name)
        {
            return Err("Не совпал итоговый count материалов".into());
        }
    }
    Ok(out)
}

struct CaseRecord {
    value: Case,
    fixed: [u8; 72],
    factors: Vec<f64>,
}
struct CaseTable<'a> {
    block: &'a [u8],
    rows: Vec<CaseRecord>,
    service_start: usize,
    labels_start: usize,
    names: Vec<String>,
    footer_start: usize,
}
fn service(r: &mut Read<'_>) -> Res<()> {
    r.expect(2)?;
    r.expect(259)?;
    r.expect(28)?;
    for index in 1..=28 {
        r.expect(1)?;
        r.u32()?; // load-category flags, not a case ID
        r.expect(index)?;
        r.text()?;
        if r.vector()?.len() != 14 {
            return Err("Не распознана таблица нормативных коэффициентов".into());
        }
    }
    for _ in 0..3 {
        r.text()?;
    }
    r.expect(1)?;
    r.expect(259)?;
    r.text()?;
    r.expect(9)?;
    for _ in 0..9 {
        r.text()?;
    }
    r.expect(3)?;
    for _ in 0..3 {
        r.expect(1)?;
        r.u32()?;
        r.text()?;
        r.text()?;
        if r.count(MAX_COMBOS)? != 9 {
            return Err("Не распознаны правила сочетаний SPF".into());
        }
        for _ in 0..9 {
            if !r.f64()?.is_finite() {
                return Err("Повреждены нормативные коэффициенты SPF".into());
            }
        }
    }
    Ok(())
}
fn case_table(seed: &[u8]) -> Res<CaseTable<'_>> {
    let block = section(seed, 14)?;
    let limit = block.len().checked_sub(16).ok_or("Обрезан kind14")?;
    let mut r = Read {
        d: &block[..limit],
        p: 16,
    };
    r.expect(7)?;
    let next = r.u32()?;
    let count = r.count(MAX_ITEMS)?;
    if count > r.d.len().saturating_sub(r.p) / 100 {
        return Err("Обрезаны загружения SPF".into());
    }
    let mut rows = Vec::with_capacity(count);
    let mut ids = HashSet::new();
    let mut width = None;
    for _ in 0..count {
        r.expect(9)?;
        let id = r.u32()?;
        if id == 0 || id >= next || !ids.insert(id) {
            return Err("Повторный/некорректный ID или счётчик загружений".into());
        }
        let name = r.text()?;
        let fixed: [u8; 72] = r.bytes(72)?.try_into().unwrap();
        let mut f = Read { d: &fixed, p: 0 };
        let action = f.u32()?;
        f.p = 12;
        let gamma = f.f64()?;
        let long_factor = f.f64()?;
        if !gamma.is_finite() || gamma <= 0. || !long_factor.is_finite() || long_factor < 0. {
            return Err("Повреждены коэффициенты загружения SPF".into());
        }
        let factors = r.vector()?;
        if width.is_some_and(|n| n != factors.len()) {
            return Err("Неодинаковая ширина строк РСН в SPF".into());
        }
        width = Some(factors.len());
        if !r.vector()?.is_empty() {
            return Err("Перезапись таблицы с непустыми РСУ пока не поддерживается".into());
        }
        rows.push(CaseRecord {
            value: Case {
                id,
                name,
                action,
                gamma,
                long_factor,
            },
            fixed,
            factors,
        });
    }
    let service_start = r.p;
    service(&mut r)?;
    let labels_start = r.p;
    let n = r.u16()? as usize;
    if n > MAX_COMBOS || width.is_some_and(|v| v != n) {
        return Err("Число имён РСН не соответствует матрице".into());
    }
    let mut names = Vec::with_capacity(n);
    for _ in 0..n {
        names.push(r.text()?);
    }
    if r.u16()? != 0 {
        return Err("Непустые имена РСУ не поддерживаются".into());
    }
    let footer_start = r.p;
    r.bytes(34)?; // unchanged native service footer
    padding(&r.d[r.p..])?;
    Ok(CaseTable {
        block,
        rows,
        service_start,
        labels_start,
        names,
        footer_start,
    })
}

/// Replaces load cases and explicit RSN matrices/names. Normative load-category
/// definitions, rule expressions and the 34-byte service footer are unchanged.
/// Nonempty RSU tables are rejected rather than silently discarded.
/// Empty cases and combinations preserve the native table verbatim.
pub fn cases(seed: &[u8], wanted: &[Case], combos: &[Combination]) -> Res<Vec<u8>> {
    let table = case_table(seed)?;
    if wanted.is_empty() && combos.is_empty() {
        return Ok(table.block.to_vec());
    }
    if wanted.len() > MAX_ITEMS
        || combos.len() > MAX_COMBOS
        || (wanted.is_empty() && !combos.is_empty())
    {
        return Err("Недопустимое число загружений/сочетаний".into());
    }
    let mut ids = HashSet::new();
    let mut next = u32_at(table.block, 20)?;
    for c in wanted {
        if c.id == 0 || c.id == u32::MAX || !ids.insert(c.id) {
            return Err("Повторный/некорректный ID загружения".into());
        }
        if !c.gamma.is_finite() || c.gamma <= 0. || !c.long_factor.is_finite() || c.long_factor < 0.
        {
            return Err("Недопустимый коэффициент загружения".into());
        }
        next = next.max(c.id + 1);
    }
    for c in combos {
        if c.factors.len() != wanted.len() || c.factors.iter().any(|v| !v.is_finite()) {
            return Err("Коэффициенты РСН не соответствуют порядку/числу cases".into());
        }
    }
    let mut out = table.block[..20].to_vec();
    add(&mut out, &next.to_le_bytes())?;
    add(&mut out, &(wanted.len() as u32).to_le_bytes())?;
    for (i, c) in wanted.iter().enumerate() {
        let base = table
            .rows
            .iter()
            .find(|v| v.value.id == c.id && v.value.action == c.action)
            .or_else(|| table.rows.iter().find(|v| v.value.action == c.action))
            .or_else(|| table.rows.last())
            .ok_or("В шаблоне нет загружения для клонирования")?;
        add(&mut out, &9u32.to_le_bytes())?;
        add(&mut out, &c.id.to_le_bytes())?;
        text(&mut out, &c.name)?;
        let mut fixed = base.fixed;
        fixed[..4].copy_from_slice(&c.action.to_le_bytes());
        fixed[12..20].copy_from_slice(&c.gamma.to_le_bytes());
        fixed[20..28].copy_from_slice(&c.long_factor.to_le_bytes());
        add(&mut out, &fixed)?;
        add(&mut out, &1u32.to_le_bytes())?;
        add(&mut out, &(combos.len() as u32).to_le_bytes())?;
        for combo in combos {
            add(&mut out, &combo.factors[i].to_le_bytes())?;
        }
        add(&mut out, &1u32.to_le_bytes())?;
        add(&mut out, &0u32.to_le_bytes())?;
    }
    add(
        &mut out,
        &table.block[table.service_start..table.labels_start],
    )?;
    add(&mut out, &(combos.len() as u16).to_le_bytes())?;
    for combo in combos {
        text(&mut out, &combo.name)?;
    }
    add(&mut out, &0u16.to_le_bytes())?;
    add(
        &mut out,
        &table.block[table.footer_start..table.footer_start + 34],
    )?;
    finish(&mut out, 14)?;
    let check = case_table(&out)?;
    if check.rows.len() != wanted.len() || check.names.len() != combos.len() {
        return Err("Не совпали итоговые счётчики загружений/РСН".into());
    }
    for (i, row) in check.rows.iter().enumerate() {
        if row.value.id != wanted[i].id
            || row
                .factors
                .iter()
                .enumerate()
                .any(|(j, v)| *v != combos[j].factors[i])
        {
            return Err("Не совпал итоговый порядок cases/коэффициентов РСН".into());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(v: &mut Vec<u8>, n: u32) {
        v.extend(n.to_le_bytes());
    }
    fn guid_text(mut v: [u8; 16]) -> String {
        v[..4].reverse();
        v[4..6].reverse();
        v[6..8].reverse();
        let h: String = v.iter().map(|b| format!("{b:02x}")).collect();
        format!(
            "{}-{}-{}-{}-{}",
            &h[..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..]
        )
    }
    fn material(id: u64, name: &str) -> Material {
        Material {
            id,
            guid: "12345678-abcd-4abc-8102-1234567890ab".into(),
            name: name.into(),
            e_mpa: 32000.,
            nu: 0.21,
            density: 2450.,
            alpha: 1.1e-5,
        }
    }
    fn small_materials() -> Vec<u8> {
        let mut v = Vec::new();
        marker(&mut v, BEGIN, 1).unwrap();
        put(&mut v, 16);
        v.extend([0x37; 12]);
        for n in [8, 1, 0, 2, 1, 251, 9, 1] {
            put(&mut v, n);
        }
        v.extend(1u64.to_le_bytes());
        text(&mut v, "original").unwrap();
        v.extend(guid("11111111-2222-4333-8444-555555555555").unwrap());
        v.extend([0x63; 12]);
        text(&mut v, "native comment").unwrap();
        let mut tail = [0; 166];
        for (p, f) in [(0, 30000f64), (8, 0.2), (16, 2500.), (24, 1.5e-5)] {
            tail[p..p + 8].copy_from_slice(&f.to_le_bytes());
        }
        tail[76..80].copy_from_slice(&5u32.to_le_bytes());
        tail[80..96].fill(0xba);
        v.extend(tail);
        put(&mut v, 1);
        put(&mut v, 4);
        pad(&mut v).unwrap();
        marker(&mut v, BEGIN, 29).unwrap();
        v.extend(b"opaque native library");
        finish(&mut v, 29).unwrap();
        v.extend(b"footer");
        finish(&mut v, 1).unwrap();
        v
    }
    fn vector(v: &mut Vec<u8>, n: usize) {
        put(v, 1);
        put(v, n as u32);
        for i in 0..n {
            v.extend((i as f64 / 10.).to_le_bytes());
        }
    }
    fn small_cases() -> Vec<u8> {
        let mut v = Vec::new();
        marker(&mut v, BEGIN, 14).unwrap();
        for n in [7, 9, 1, 9, 1] {
            put(&mut v, n);
        }
        text(&mut v, "old case").unwrap();
        let mut fixed = [0; 72];
        fixed[12..20].copy_from_slice(&1.2f64.to_le_bytes());
        fixed[20..28].copy_from_slice(&1f64.to_le_bytes());
        fixed[44..52].fill(255);
        v.extend(fixed);
        vector(&mut v, 1);
        vector(&mut v, 0);
        for n in [2, 259, 28] {
            put(&mut v, n);
        }
        for i in 1..=28 {
            for n in [1, 0, i] {
                put(&mut v, n);
            }
            text(&mut v, "preset").unwrap();
            vector(&mut v, 14);
        }
        for _ in 0..3 {
            text(&mut v, "native").unwrap();
        }
        put(&mut v, 1);
        put(&mut v, 259);
        text(&mut v, "").unwrap();
        put(&mut v, 9);
        for _ in 0..9 {
            text(&mut v, "symbol").unwrap();
        }
        put(&mut v, 3);
        for _ in 0..3 {
            put(&mut v, 1);
            put(&mut v, 5);
            text(&mut v, "rule").unwrap();
            text(&mut v, "expr").unwrap();
            put(&mut v, 9);
            for _ in 0..9 {
                v.extend(0.5f64.to_le_bytes());
            }
        }
        v.extend(1u16.to_le_bytes());
        text(&mut v, "old combo").unwrap();
        v.extend(0u16.to_le_bytes());
        for _ in 0..3 {
            v.extend(1f64.to_le_bytes());
        }
        v.extend(0u16.to_le_bytes());
        v.extend(1.3f32.to_le_bytes());
        v.extend(1f32.to_le_bytes());
        finish(&mut v, 14).unwrap();
        v
    }
    #[test]
    fn materials_preserve_library_and_align_after_variable_unicode() {
        let seed = small_materials();
        let old = mat_table(&seed).unwrap();
        for name in ["Я😀".repeat(87), "short".into(), "z".repeat(255)] {
            let m = material(45, &name);
            let out = materials(&seed, &[m]).unwrap();
            let new = mat_table(&out).unwrap();
            assert_eq!(new.records[0].id, 45);
            assert_eq!(new.records[0].name, name);
            assert_eq!(&new.block[..new.header], &old.block[..old.header]);
            assert_eq!(&new.block[new.child..], &old.block[old.child..]);
            assert_eq!(new.child % 16, 0);
            assert_eq!(u32_at(new.block, new.header + 12).unwrap(), 46);
            assert!(new.records[0].tail[80..].iter().all(|v| *v == 0));
            assert_eq!(
                Read {
                    d: &new.records[0].tail,
                    p: 0
                }
                .f64()
                .unwrap(),
                32000.
            );
        }
        assert_eq!(materials(&seed, &[]).unwrap(), seed);
    }
    #[test]
    fn rsn_rows_follow_cases_order_and_service_is_unchanged() {
        let seed = small_cases();
        let old = case_table(&seed).unwrap();
        let wanted = [
            Case {
                id: 17,
                name: "нагрузка😀".repeat(40),
                action: 6,
                gamma: 1.15,
                long_factor: 1.,
            },
            Case {
                id: 83,
                name: "second".into(),
                action: 0x200000,
                gamma: 1.4,
                long_factor: 0.35,
            },
        ];
        let combos = [
            Combination {
                name: "РСН😀".repeat(100),
                factors: vec![1.1, -0.5],
            },
            Combination {
                name: "other".into(),
                factors: vec![0., 2.],
            },
        ];
        let out = cases(&seed, &wanted, &combos).unwrap();
        let new = case_table(&out).unwrap();
        assert_eq!(new.rows[0].value.id, 17);
        assert_eq!(new.rows[1].value.id, 83);
        assert_eq!(new.rows[0].value.name, wanted[0].name);
        assert_eq!(new.names[0], combos[0].name);
        assert_eq!(new.rows[0].factors, vec![1.1, 0.]);
        assert_eq!(new.rows[1].factors, vec![-0.5, 2.]);
        assert_eq!(new.rows[1].value.gamma, 1.4);
        assert_eq!(new.rows[1].value.long_factor, 0.35);
        assert_eq!(
            &old.block[old.service_start..old.labels_start],
            &new.block[new.service_start..new.labels_start]
        );
        assert_eq!(
            &old.block[old.footer_start..old.footer_start + 34],
            &new.block[new.footer_start..new.footer_start + 34]
        );
        assert_eq!(out.len() % 16, 0);
        assert_eq!(u32_at(&out, 20).unwrap(), 84);
        assert_eq!(cases(&seed, &[], &[]).unwrap(), seed);
    }
    #[test]
    fn cstring_native_short_word_and_dword_lengths() {
        for n in [0, 254, 255, 65534, 65535] {
            let s = "Я".repeat(n);
            let mut v = Vec::new();
            text(&mut v, &s).unwrap();
            let mut r = Read { d: &v, p: 0 };
            assert_eq!(r.text().unwrap(), s);
            assert_eq!(r.p, v.len());
            if n == 255 {
                assert_eq!(&v[..6], &[255, 254, 255, 255, 255, 0]);
            }
            if n == 65535 {
                assert_eq!(&v[..6], &[255, 254, 255, 255, 255, 255]);
            }
        }
    }
    #[test]
    fn rejects_corrupt_tables_duplicate_ids_guids_and_bad_coefficients() {
        let m = small_materials();
        let c = small_cases();
        assert!(materials(&m[..m.len() - 1], &[material(45, "x")]).is_err());
        assert!(materials(&m, &[material(45, "x"), material(46, "y")]).is_err());
        let mut bad = material(45, "x");
        bad.nu = 0.5;
        assert!(materials(&m, &[bad]).is_err());
        let good = Case {
            id: 1,
            name: "x".into(),
            action: 0,
            gamma: 1.,
            long_factor: 1.,
        };
        assert!(cases(
            &c,
            &[good.clone()],
            &[Combination {
                name: "x".into(),
                factors: vec![]
            }]
        )
        .is_err());
        assert!(cases(&c, &[good.clone(), good.clone()], &[]).is_err());
        let mut broken = c.clone();
        broken[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(cases(&broken, &[good.clone()], &[]).is_err());
        for n in [0, 12, 16, 28, c.len() - 1] {
            assert!(cases(&c[..n], &[good.clone()], &[]).is_err());
        }
        assert!(cases(
            &c,
            &[good],
            &[Combination {
                name: "x".into(),
                factors: vec![f64::NAN]
            }]
        )
        .is_err());
    }
    #[test]
    #[ignore = "requires MINI_FEM_SPF_TABLE_FIXTURE"]
    fn real_seed_or_control_identity_opt_in() {
        let path =
            std::env::var("MINI_FEM_SPF_TABLE_FIXTURE").expect("set MINI_FEM_SPF_TABLE_FIXTURE");
        let d = std::fs::read(path).unwrap();
        let m = mat_table(&d).unwrap();
        let wanted: Vec<_> = m
            .records
            .iter()
            .map(|v| {
                let mut r = Read { d: &v.tail, p: 0 };
                Material {
                    id: v.id,
                    guid: guid_text(v.guid),
                    name: v.name.clone(),
                    e_mpa: r.f64().unwrap(),
                    nu: r.f64().unwrap(),
                    density: r.f64().unwrap(),
                    alpha: r.f64().unwrap(),
                }
            })
            .collect();
        assert_eq!(materials(&d, &wanted).unwrap(), m.block);
        let c = case_table(&d).unwrap();
        let wanted: Vec<_> = c.rows.iter().map(|v| v.value.clone()).collect();
        let combos: Vec<_> = c
            .names
            .iter()
            .enumerate()
            .map(|(i, s)| Combination {
                name: s.clone(),
                factors: c.rows.iter().map(|v| v.factors[i]).collect(),
            })
            .collect();
        assert_eq!(cases(&d, &wanted, &combos).unwrap(), c.block);
        let out = cases(
            &d,
            &[Case {
                id: 51,
                name: "arbitrary😀длина".repeat(30),
                action: 6,
                gamma: 1.2,
                long_factor: 0.7,
            }],
            &[Combination {
                name: "new".into(),
                factors: vec![1.1],
            }],
        )
        .unwrap();
        assert_eq!(case_table(&out).unwrap().rows[0].value.id, 51);
        let out = materials(&d, &[material(57, &"Новый😀материал".repeat(30))]).unwrap();
        assert_eq!(mat_table(&out).unwrap().records[0].id, 57);
    }
}
