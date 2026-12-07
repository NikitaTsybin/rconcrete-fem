//! Exercise the real archive parser and application restore, not a Python schema.
use super::*;

#[test]
fn reference_source_models_open_and_restore() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("verification/models");
    let mut paths = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "zip"))
        .collect::<Vec<_>>();
    paths.sort();
    assert_eq!(paths.len(), 13);
    for path in paths {
        let source =
            Project::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let expected = source.contours.clone();
        let mut app = App::new_project();
        app.load_project_path(path.clone())
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert_eq!(app.contours, expected, "{}", path.display());
        assert!(app.building.enabled);
        assert!(!app.load_cases.is_empty());
    }
}
