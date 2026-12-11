use realce::engine::Model;
use std::path::PathBuf;

fn model(id: &str) -> PathBuf {
    dirs_home().join(".local/share/realce/models").join(id)
}
fn dirs_home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap())
}

/// Imagen de prueba: degradado con formas (para que la IA tenga bordes).
fn test_image(w: u32, h: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let ring = (((x as i32 - w as i32 / 2).pow(2) + (y as i32 - h as i32 / 2).pow(2)) as f32).sqrt() as u32;
            v.push(((x * 255) / w.max(1)) as u8);
            v.push(if (ring / 12) % 2 == 0 { 230 } else { 30 });
            v.push(((y * 255) / h.max(1)) as u8);
        }
    }
    v
}

#[test]
fn loads_bundled_model() {
    let m = Model::load(&model("realesr-animevideov3-x2"), true).expect("carga");
    assert_eq!(m.scale(), 2);
}

#[test]
fn upscale_doubles_size() {
    let m = Model::load(&model("animejanai-v3"), true).unwrap();
    let out = m.upscale(&test_image(64, 48), 64, 48).unwrap();
    assert_eq!(out.len(), 128 * 96 * 3);
    let mean = out.iter().map(|&v| v as f64).sum::<f64>() / out.len() as f64;
    assert!(mean > 40.0 && mean < 220.0, "media {mean}");
}

#[test]
fn cugan_crops_its_border_correctly() {
    let m = Model::load(&model("realcugan-conservative"), true).unwrap();
    assert_eq!(m.scale(), 2);
    let out = m.upscale(&test_image(70, 50), 70, 50).unwrap();
    assert_eq!(out.len(), 140 * 100 * 3);
}

#[test]
fn tiles_match_whole() {
    let m = Model::load(&model("animejanai-v3"), true).unwrap();
    let (w, h) = (600, 400);
    let img = test_image(w, h);
    let tiled = m.upscale_with_tile(&img, w, h, 128).unwrap();
    let whole = m.upscale_with_tile(&img, w, h, 1024).unwrap();
    let err = tiled.iter().zip(&whole).map(|(a, b)| (*a as i32 - *b as i32).abs() as f64).sum::<f64>()
        / tiled.len() as f64;
    assert!(err < 2.0, "error medio {err}");
}

#[test]
fn missing_model_is_error() {
    assert!(Model::load(&model("no-existe"), true).is_err());
}

#[test]
fn lists_installed_models() {
    let all = realce::engine::list_models();
    assert!(all.iter().any(|m| m.id == "openproteus" && m.name == "Open Proteus"));
}
