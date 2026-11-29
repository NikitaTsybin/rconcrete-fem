# Native SPF 2021 constructor defaults

Used by `src/plan_trace/spf_writer.rs` on native and WASM. These are measured
serialization defaults from our own small laboratory models saved by SAPFIR
2021 R2.3, format **11.1.3.103**. No user project is embedded.

`base.spf` supplies document, graphics and standard library records. The writer
replaces the model tree, physical materials, cases, RSN and section records.
The `.bin` files supply individual native object constructors; names, IDs,
geometry, material references and load data are replaced. The line constructor's
original beam connection is explicitly removed when writing a free load.

Source of `base.spf` / `area.bin`: laboratory `native-seed.spf` (SHA256
`fb570f69fddad9d44934679ce21796dd778df6dada6d18b067cc5aab7d6ecebd`).
Other constructors: our earlier `FEM_SAF_2021_imported.spf` control model.
These resources are required source assets, not runtime dependencies on SAPFIR.
Other file versions and unknown native classes are not inferred from them.
