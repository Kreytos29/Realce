fn main() {
    let m = realce::engine::Model::load(&realce::engine::models_dir().join(std::env::args().nth(1).unwrap()), true).unwrap();
    let (w, h) = (1920u32, 1080u32);
    let img: Vec<u8> = (0..w * h * 3).map(|i| (i % 251) as u8).collect();
    for tile in [256u32, 512] {
        let _ = m.upscale_with_tile(&img, w, h, tile);
        let t = std::time::Instant::now();
        for _ in 0..3 { m.upscale_with_tile(&img, w, h, tile).unwrap(); }
        eprintln!("tesela {tile}: {:.0} ms/fotograma", t.elapsed().as_secs_f64() * 1000.0 / 3.0);
    }
}
