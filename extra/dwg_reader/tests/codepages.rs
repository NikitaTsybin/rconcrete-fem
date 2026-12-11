mod support;
use mini_fem_dwg_reader::{CadText, ErrorKind, Limits};

#[test]
fn strict_cyrillic_and_western_decoding_has_no_replacement_fallback() {
    let text = CadText {
        code_page: 29,
        bytes: vec![0xd1, 0xf2, 0xe5, 0xed, 0xfb, b'_', 0xa8, 0xe6],
    };
    assert_eq!(text.to_utf8().unwrap(), "Стены_Ёж");
    let text = CadText {
        code_page: 30,
        bytes: vec![0xc9, b't', 0xe9, b' ', 0x80],
    };
    assert_eq!(text.to_utf8().unwrap(), "Été €");
    assert_eq!(
        CadText {
            code_page: 29,
            bytes: vec![0x98]
        }
        .to_utf8()
        .unwrap_err()
        .kind,
        ErrorKind::InvalidEncoding
    );
    assert_eq!(
        CadText {
            code_page: 30,
            bytes: vec![0x81]
        }
        .to_utf8()
        .unwrap_err()
        .kind,
        ErrorKind::InvalidEncoding
    );
    assert_eq!(
        CadText {
            code_page: 99,
            bytes: vec![0xd1]
        }
        .to_utf8()
        .unwrap_err()
        .kind,
        ErrorKind::UnsupportedFeature
    );
    assert_eq!(
        CadText {
            code_page: 99,
            bytes: b"ASCII".to_vec()
        }
        .to_utf8()
        .unwrap(),
        "ASCII"
    );
}

#[test]
#[ignore = "requires derived CP1251 wire fixture; run fetch_fixtures.py"]
fn cyrillic_layer_and_block_names_survive_r2000_wire_and_placement() {
    let bytes = std::fs::read(support::path("Cyrillic-2000.dwg")).unwrap();
    let drawing = mini_fem_dwg_reader::read(&bytes, &Limits::default()).unwrap();
    assert_eq!(drawing.code_page, 29);
    assert_eq!(drawing.layers[&0x89].name.to_utf8().unwrap(), "Стены_Ёж");
    let block = drawing
        .blocks
        .values()
        .find(|b| b.name.to_utf8().unwrap() == "Блок1")
        .unwrap();
    assert!(drawing
        .inserts
        .iter()
        .any(|i| i.block_handle == block.handle));
    let placed = drawing.modelspace_instances(&Limits::default()).unwrap();
    assert!(placed.iter().any(|p| p.layer_handle == 0x89));
    assert_eq!(drawing.lines.len(), 68);
    assert_eq!(drawing.polylines.len(), 11);
}
