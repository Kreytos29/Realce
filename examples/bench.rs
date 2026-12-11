use realce::pipeline::*;
use realce::settings::*;
use std::sync::{atomic::AtomicBool, Arc};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let input = std::path::PathBuf::from(&a[1]);
    let enhance = EnhanceSettings { model: Some(a[2].clone()), ..Default::default() };
    let export = ExportSettings { folder: Some("/tmp".into()), ..Default::default() };
    let job = Job { kind: JobKind::Enhance, output: output_path(&input, &export, JobKind::Enhance), input,
                    enhance, interp: InterpSettings::default(), export };
    let t = std::time::Instant::now();
    let last = std::sync::Mutex::new(Progress::default());
    let r = run_job(&job, &Arc::new(AtomicBool::new(false)), &|p| *last.lock().unwrap() = p);
    let p = last.lock().unwrap().clone();
    eprintln!("{:?} · {} fotogramas en {:.1}s = {:.2} fps", r.as_ref().map(|p| p.display().to_string()), p.frame, t.elapsed().as_secs_f64(), p.fps);
    if let Ok(o) = r { std::fs::remove_file(o).ok(); }
}
