//! Extract retained source bytes; never substitute a different CAD/image format.
use super::*;
use crate::plan_trace::underlay::{Data, Underlay};
pub(super) fn available(u: &Underlay) -> bool {
    match &u.data {
        Data::Dxf(d) => d.original.as_ref().is_some_and(|s| !s.bytes.is_empty()),
        Data::Pdf { source, .. } => source.as_ref().is_some_and(|s| !s.is_empty()),
        Data::Image(image) => !image.source.is_empty(),
    }
}
pub(super) fn data(u: &Underlay) -> Result<(&'static str, Vec<u8>), String> {
    match &u.data {
        Data::Image(image) => Ok((image.extension, image.source.as_ref().clone())),
        Data::Dxf(d) => {
            let original = d
                .original
                .as_ref()
                .ok_or("Исходный файл не сохранён в проекте")?;
            let ext = if std::path::Path::new(&original.name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dwg"))
            {
                "dwg"
            } else {
                "dxf"
            };
            Ok((ext, original.bytes.as_ref().clone()))
        }
        Data::Pdf {
            source: Some(bytes),
            page,
            ..
        } => Ok((
            "pdf",
            crate::plan_trace::pdf_page::extract(
                bytes.as_ref().clone(),
                page.saturating_sub(1) as usize,
            )?,
        )),
        _ => Err("Исходный файл не сохранён в проекте".into()),
    }
}
impl App {
    pub(super) fn save_underlay_as(&mut self, id: u64) {
        let Some(u) = self
            .underlays
            .iter()
            .find(|u| u.id == id)
            .filter(|u| available(u))
        else {
            return;
        };
        let (ext, bytes) = match data(u) {
            Ok(data) => data,
            Err(e) => {
                self.status = format!("Подложка: {e}");
                return;
            }
        };
        let name = match &u.data {
            Data::Dxf(d) => d.original.as_ref().unwrap().name.clone(),
            Data::Image(_) => {
                let path = std::path::Path::new(&u.name);
                let suffix = path.extension().and_then(|s| s.to_str()).unwrap_or_default();
                let suffix = suffix.to_ascii_lowercase();
                if suffix == ext || matches!((suffix.as_str(), ext), ("jpeg", "jpg") | ("tiff", "tif")) {
                    u.name.clone()
                } else {
                    format!("{}.{ext}", u.name)
                }
            }
            _ => format!("{}.pdf", u.name.trim_end_matches(".pdf")),
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Подложка", &[ext])
            .set_file_name(&name)
            .save_file()
        else {
            return;
        };
        self.status = match crate::plan_trace::platform::write(&path, bytes) {
            Ok(()) => format!("Подложка сохранена: {}", path.display()),
            Err(e) => format!("Сохранение подложки: {e}"),
        };
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_original_disables_extraction_instead_of_substituting_a_bitmap() {
        let mut u = crate::plan_trace::underlay::from_pdf_page(
            crate::plan_trace::pdf_import::test_pdf(1),
            "plan.pdf",
            0,
        )
        .unwrap();
        assert!(available(&u));
        assert_eq!(data(&u).unwrap().0, "pdf");
        if let Data::Pdf { source, .. } = &mut u.data {
            *source = None;
        }
        assert!(!available(&u));
        assert!(data(&u).is_err());
    }
}
