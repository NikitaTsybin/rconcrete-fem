// Inside Collector::finish in the isolated probe only. Cases are sequential.
if !self.cells.is_empty() {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let k = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::path::PathBuf::from(std::env::var_os("CUT_DIR").unwrap());
    let recovered = super::edge_actions::Recovery::nodal_sources(&self.cells);
    let mut records = Vec::with_capacity(self.cells.len());
    for (ci, cell) in self.cells.iter().enumerate() {
        assert!(!cell.kirchhoff && !cell.quadratic);
        let mut edges = Vec::new();
        for (ei, &p) in cell.poly.iter().enumerate() {
            assert_eq!(recovered.error(p), None);
            edges.push(recovered.edges[&(ci, ei)]);
        }
        records.push((&cell.poly, &cell.actions, edges, cell.field));
    }
    eprintln!("LOCAL {k} cells={}", records.len());
    let out = std::fs::File::create(dir.join(format!("cells-{k}.json"))).unwrap();
    serde_json::to_writer(std::io::BufWriter::new(out), &records).unwrap();
}
