use realce::settings::*;
fn main() {
    let s = EnhanceSettings { denoise: 4.0, deblock: 2.0, sharpen: 1.0, deband: 0.5, grain: 6.0, saturation: 1.2,
                              brightness: 0.05, contrast: 1.1, gamma: 0.9, ..Default::default() };
    println!("{}", pre_filters(&s));
    println!("{}", post_filters(&s, (640, 360), (1280, 720)));
}
