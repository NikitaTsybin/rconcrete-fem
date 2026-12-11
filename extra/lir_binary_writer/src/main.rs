use lir_binary_writer::{write_beam_profile, BeamProfile};
use std::{env, fs};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    match args.get(1).map(String::as_str) {
  Some("write") if args.len()==4 => {let m:BeamProfile=serde_json::from_slice(&fs::read(&args[2])?)?;let b=write_beam_profile(&m)?;fs::write(&args[3],&b)?;println!("Wrote {} native LIR bytes to {}",b.len(),args[3]);}
  Some("example") if args.len()==3 => {fs::write(&args[2],serde_json::to_vec_pretty(&BeamProfile::default())?)?;}
  Some("inspect") if args.len()==4 => {let b=fs::read(&args[2])?;let model=lir_asp_parser::read_model(&b)?;let loads=lir_asp_parser::physical_loads::probe_file(&b)?;fs::write(&args[3],serde_json::to_vec_pretty(&serde_json::json!({"model":model,"loads":loads}))?)?;}
  _=>return Err("Usage: lir_binary_writer example model.json | write model.json output.lir | inspect input.lir report.json".into()),
 }
    Ok(())
}
