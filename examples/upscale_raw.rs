//! Prueba manual: cargo run --example upscale_raw -- MODELO entrada.rgb ANCHO ALTO salida.rgb
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let model = realce::engine::Model::load(&realce::engine::models_dir().join(&a[1]), true).unwrap();
    let (w, h): (u32, u32) = (a[3].parse().unwrap(), a[4].parse().unwrap());
    let input = std::fs::read(&a[2]).unwrap();
    let t = std::time::Instant::now();
    let out = model.upscale(&input, w, h).unwrap();
    eprintln!("{}: {}x{} → {}x{} en {:?}", a[1], w, h, w * model.scale(), h * model.scale(), t.elapsed());
    std::fs::write(&a[5], out).unwrap();
}
