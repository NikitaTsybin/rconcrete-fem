//! Lossless page extraction: retain PDF operators/fonts/images, never rasterize.
pub(super) fn extract(bytes: Vec<u8>, index: usize) -> Result<Vec<u8>, String> {
    let count = super::pdf_import::page_count(&bytes)?;
    if index >= count {
        return Err("PDF: страница отсутствует".into());
    }
    if count == 1 {
        return Ok(bytes);
    }
    let mut doc =
        lopdf::Document::load_mem(&bytes).map_err(|e| format!("PDF: выделение страницы: {e}"))?;
    let pages = doc.get_pages();
    let catalog_properties = [
        b"OCProperties".as_slice(),
        b"OutputIntents",
        b"Version",
        b"Lang",
    ]
    .into_iter()
    .filter_map(|key| {
        doc.catalog()
            .ok()?
            .get(key)
            .ok()
            .map(|value| (key.to_vec(), value.clone()))
    })
    .collect::<Vec<_>>();
    let page = *pages
        .get(&(index as u32 + 1))
        .ok_or("PDF: страница отсутствует")?;
    // Page attributes can live in any ancestor, including a shared Pages root.
    let mut inherited = Vec::new();
    for key in [b"Resources".as_slice(), b"MediaBox", b"CropBox", b"Rotate"] {
        let mut id = page;
        let mut value = None;
        for _ in 0..128 {
            let dictionary = doc
                .get_object(id)
                .and_then(|o| o.as_dict())
                .map_err(|e| e.to_string())?;
            if let Ok(v) = dictionary.get(key) {
                value = Some(v.clone());
                break;
            }
            let Ok(parent) = dictionary.get(b"Parent").and_then(|o| o.as_reference()) else {
                break;
            };
            id = parent;
        }
        if let Some(value) = value {
            inherited.push((key.to_vec(), value));
        }
    }
    let remove = pages
        .keys()
        .copied()
        .filter(|n| *n != index as u32 + 1)
        .collect::<Vec<_>>();
    doc.delete_pages(&remove);
    let parent = doc.new_object_id();
    let root = doc.new_object_id();
    let dictionary = doc
        .get_object_mut(page)
        .and_then(|o| o.as_dict_mut())
        .map_err(|e| e.to_string())?;
    for (key, value) in inherited {
        dictionary.set(key, value);
    }
    dictionary.set("Parent", parent);
    doc.objects.insert(parent,lopdf::dictionary! {"Type"=>"Pages","Kids"=>vec![lopdf::Object::Reference(page)],"Count"=>1}.into());
    let mut catalog = lopdf::dictionary! {"Type"=>"Catalog","Pages"=>parent};
    for (key, value) in catalog_properties {
        catalog.set(key, value);
    }
    doc.objects.insert(root, catalog.into());
    doc.trailer.set("Root", root);
    doc.trailer.remove(b"Prev");
    doc.trailer.remove(b"XRefStm");
    doc.prune_objects();
    doc.renumber_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|e| format!("PDF: запись страницы: {e}"))?;
    if super::pdf_import::page_count(&out)? != 1 {
        return Err("PDF: не удалось выделить единственную страницу".into());
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_pdf_page_keeps_vector_operators_and_renders_identically() {
        let bytes = super::super::pdf_import::test_pdf(2);
        let expected = super::super::pdf_import::decode_page(bytes.clone(), 1).unwrap();
        let out = extract(bytes, 1).unwrap();
        let doc = lopdf::Document::load_mem(&out).unwrap();
        assert_eq!(doc.get_pages().len(), 1);
        assert_eq!(
            doc.objects
                .values()
                .filter(|o| o.as_dict().is_ok_and(|d| d
                    .get(b"Type")
                    .and_then(|o| o.as_name())
                    .is_ok_and(|n| n == b"Page")))
                .count(),
            1
        );
        let page = *doc.get_pages().get(&1).unwrap();
        let content = doc.get_page_content(page).unwrap();
        assert!(content.windows(4).any(|w| w == b"re f"));
        let actual = super::super::pdf_import::decode_page(out.clone(), 0).unwrap();
        assert_eq!(
            (expected.width, expected.height, expected.size_mm),
            (actual.width, actual.height, actual.size_mm)
        );
        assert_eq!(expected.rgba, actual.rgba);
        if let Ok(dir) = std::env::var("FEM_CAD_QA_DIR") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(std::path::Path::new(&dir).join("selected-page.pdf"), out).unwrap();
        }
    }
    #[test]
    fn single_page_source_is_retained_byte_for_byte_and_invalid_page_is_rejected() {
        let bytes = super::super::pdf_import::test_pdf(1);
        assert_eq!(extract(bytes.clone(), 0).unwrap(), bytes);
        assert!(extract(bytes, 1).is_err());
    }
    #[test]
    fn inherited_page_resources_and_geometry_survive_pruning_other_pages() {
        let mut doc = lopdf::Document::load_mem(&super::super::pdf_import::test_pdf(2)).unwrap();
        let page = *doc.get_pages().get(&1).unwrap();
        let parent = doc
            .get_object(page)
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"Parent")
            .unwrap()
            .as_reference()
            .unwrap();
        let font = doc.add_object(
            lopdf::dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"},
        );
        let resources = lopdf::dictionary! {"Font"=>lopdf::dictionary! {"F1"=>font}};
        doc.get_object_mut(page)
            .unwrap()
            .as_dict_mut()
            .unwrap()
            .remove(b"MediaBox");
        let root = doc.get_object_mut(parent).unwrap().as_dict_mut().unwrap();
        root.set("Resources", resources);
        root.set("MediaBox", vec![0.into(), 0.into(), 200.into(), 100.into()]);
        root.set("Rotate", 90);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let out = extract(bytes, 0).unwrap();
        let doc = lopdf::Document::load_mem(&out).unwrap();
        let page = *doc.get_pages().get(&1).unwrap();
        let page = doc.get_object(page).unwrap().as_dict().unwrap();
        assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), 90);
        assert_eq!(page.get(b"MediaBox").unwrap().as_array().unwrap().len(), 4);
        let res = page.get(b"Resources").unwrap().as_dict().unwrap();
        let font = res
            .get(b"Font")
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"F1")
            .unwrap()
            .as_reference()
            .unwrap();
        assert_eq!(
            doc.get_object(font)
                .unwrap()
                .as_dict()
                .unwrap()
                .get(b"BaseFont")
                .unwrap()
                .as_name()
                .unwrap(),
            b"Helvetica"
        );
    }
}
