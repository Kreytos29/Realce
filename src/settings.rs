//! Ajustes de Realce y su traducción a filtros de ffmpeg.
//!
//! Antes de la IA (limpiar la entrada): reducción de ruido (hqdn3d) y arreglo de compresión (deblock).
//! Después de la IA: escalado final (lanczos), nitidez (unsharp), quitar bandas (deband), grano (noise)
//! y color (eq). «Quitar halos» y «Mezclar original» se aplican en Rust (ver filters.rs).
//! Un valor en su posición neutra no añade ningún filtro.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ScaleMode {
    /// Mismo tamaño que el original (mejorar sin agrandar: «Topaz 1x»).
    Keep,
    /// Multiplicar el tamaño original (1,5×, 2×, 4×…).
    Factor(f32),
    /// Tamaño exacto (por ejemplo 1080×1920).
    Fixed(u32, u32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)] // los presets viejos (sin los campos nuevos) siguen cargando
pub struct EnhanceSettings {
    /// id del modelo en ~/.local/share/realce/models; None = sin IA (solo filtros).
    pub model: Option<String>,
    pub scale: ScaleMode,
    pub denoise: f32,    // 0..10
    pub deblock: f32,    // 0..10
    pub sharpen: f32,    // 0..3
    pub deband: f32,     // 0..1
    pub grain: f32,      // 0..20
    pub brightness: f32, // -0.3..0.3 (0 neutro)
    pub contrast: f32,   // 0.5..2 (1 neutro)
    pub saturation: f32, // 0..3 (1 neutro)
    pub gamma: f32,      // 0.5..2 (1 neutro)
    pub dehalo: f32,     // 0..1 quitar halos claros (antes de la IA)
    pub detail: f32,     // 0..1 recuperar detalle / contraste local (después de la IA)
    pub recover_original: f32, // 0..1 mezclar el original con el resultado de la IA
}

impl Default for EnhanceSettings {
    fn default() -> Self {
        EnhanceSettings {
            model: Some("animejanai-v3".into()),
            scale: ScaleMode::Keep,
            denoise: 0.0,
            deblock: 0.0,
            sharpen: 0.0,
            deband: 0.0,
            grain: 0.0,
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            gamma: 1.0,
            dehalo: 0.0,
            detail: 0.0,
            recover_original: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterpSettings {
    pub model: String,        // rife-v4.6, rife-v4.25…
    pub multiplier: u32,      // 2..4
    pub scene_threshold: u32, // 10..100 (% de cambio que cuenta como corte de escena)
}

impl Default for InterpSettings {
    fn default() -> Self {
        InterpSettings { model: "rife-v4.6".into(), multiplier: 2, scene_threshold: 10 }
    }
}

pub const RIFE_MODELS: [&str; 6] = ["rife-v4.6", "rife-v4.25", "rife-v4.25-lite", "rife-v4", "rife-anime", "rife-UHD"];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Codec {
    H264,
    H265,
    ProRes,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportSettings {
    pub codec: Codec,
    pub crf: u32,          // calidad: menos = mejor (H.264/H.265)
    pub preset: String,    // ultrafast..veryslow
    pub audio: bool,
    pub folder: Option<PathBuf>, // None = junto al original
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings { codec: Codec::H264, crf: 14, preset: "slow".into(), audio: true, folder: None }
    }
}

impl ExportSettings {
    pub fn encoder_args(&self) -> Vec<String> {
        let v: Vec<&str> = match self.codec {
            Codec::H264 => vec!["-c:v", "libx264", "-profile:v", "high", "-pix_fmt", "yuv420p"],
            Codec::H265 => vec!["-c:v", "libx265", "-pix_fmt", "yuv420p", "-tag:v", "hvc1"],
            Codec::ProRes => vec!["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"],
        };
        let mut args: Vec<String> = v.into_iter().map(String::from).collect();
        if self.codec != Codec::ProRes {
            args.extend(["-crf".into(), self.crf.to_string(), "-preset".into(), self.preset.clone()]);
        }
        args
    }

    pub fn extension(&self) -> &'static str {
        if self.codec == Codec::ProRes { "mov" } else { "mp4" }
    }

    pub fn audio_args(&self) -> Vec<String> {
        let codec = if self.codec == Codec::ProRes { "pcm_s16le" } else { "aac" };
        let mut v = vec!["-c:a".to_string(), codec.to_string()];
        if codec == "aac" {
            v.extend(["-b:a".into(), "320k".into()]);
        }
        v
    }
}

fn even(v: f32) -> u32 {
    let v = v.round().max(2.0) as u32;
    v - v % 2
}

/// Tamaño final del vídeo según el modo de escala (siempre par: los códecs lo exigen).
pub fn target_size(scale: ScaleMode, src: (u32, u32)) -> (u32, u32) {
    match scale {
        ScaleMode::Keep => (even(src.0 as f32), even(src.1 as f32)),
        ScaleMode::Factor(f) => (even(src.0 as f32 * f), even(src.1 as f32 * f)),
        ScaleMode::Fixed(w, h) => (even(w as f32), even(h as f32)),
    }
}

/// ¿Supera lo que la mayoría de decodificadores por hardware leen bien (H.264 nivel 5.2)?
/// Por encima, reproductores con aceleración (la RX 7600, celulares, TikTok) muestran bloques
/// corruptos aunque el archivo esté perfecto.
pub fn too_heavy_for_playback(w: u32, h: u32, fps: f64) -> bool {
    let mbs = (w.div_ceil(16) * h.div_ceil(16)) as f64;
    mbs > 36_864.0 || mbs * fps > 2_073_600.0
}

fn join(filters: Vec<String>) -> String {
    filters.into_iter().filter(|f| !f.is_empty()).collect::<Vec<_>>().join(",")
}

/// Filtros antes de la IA: limpiar ruido y bloques de compresión.
pub fn pre_filters(s: &EnhanceSettings) -> String {
    let mut f = Vec::new();
    if s.deblock > 0.0 {
        let alpha = 0.02 + s.deblock * 0.018;
        f.push(format!("deblock=filter=strong:block=8:alpha={alpha:.3}:beta={:.3}:gamma={:.3}:delta={:.3}",
                       alpha * 0.6, alpha * 0.6, alpha * 0.6));
    }
    if s.denoise > 0.0 {
        let d = s.denoise;
        f.push(format!("hqdn3d={:.2}:{:.2}:{:.2}:{:.2}", d * 0.8, d * 0.6, d * 1.2, d * 0.9));
    }
    join(f)
}

/// Filtros después de la IA. `ai` = tamaño que sale de la IA (o el original si no hay IA).
pub fn post_filters(s: &EnhanceSettings, src: (u32, u32), ai: (u32, u32)) -> String {
    let mut f = Vec::new();
    let (tw, th) = target_size(s.scale, src);
    if (tw, th) != ai {
        f.push(format!("scale={tw}:{th}:flags=lanczos"));
    }
    if s.detail > 0.0 {
        // contraste local de radio grande: realza textura y detalle sin afilar los bordes
        f.push(format!("unsharp=13:13:{:.2}:3:3:0", s.detail * 0.8));
    }
    if s.sharpen > 0.0 {
        f.push(format!("unsharp=5:5:{:.2}:5:5:{:.2}", s.sharpen, s.sharpen * 0.4));
    }
    if s.deband > 0.0 {
        let t = 0.005 + 0.04 * s.deband;
        f.push(format!("deband=1thr={t:.4}:2thr={t:.4}:3thr={t:.4}:range=16:blur=1"));
    }
    let color_changed = s.brightness != 0.0 || s.contrast != 1.0 || s.saturation != 1.0 || s.gamma != 1.0;
    if color_changed {
        f.push(format!("eq=brightness={:.3}:contrast={:.3}:saturation={:.3}:gamma={:.3}",
                       s.brightness, s.contrast, s.saturation, s.gamma));
    }
    if s.grain > 0.0 {
        f.push(format!("noise=alls={:.1}:allf=t", s.grain));
    }
    join(f)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub enhance: EnhanceSettings,
    pub interp: InterpSettings,
    pub export: ExportSettings,
}

pub fn config_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/realce")
}

pub fn factory_presets() -> Vec<Preset> {
    let base = |name: &str, model: Option<&str>| Preset {
        name: name.into(),
        enhance: EnhanceSettings { model: model.map(String::from), ..Default::default() },
        interp: InterpSettings::default(),
        export: ExportSettings::default(),
    };
    let mut nitido = base("Anime nítido (AnimeJaNai V3)", Some("animejanai-v3"));
    nitido.enhance.sharpen = 0.4;
    let mut limpio = base("Anime con ruido (Real-CUGAN ruido 2)", Some("realcugan-denoise2x"));
    limpio.enhance.deblock = 3.0;
    let mut viejo = base("Anime viejo o 480p (AnimeJaNai SD, ×2)", Some("animejanai-sd"));
    viejo.enhance.scale = ScaleMode::Factor(2.0);
    viejo.enhance.deblock = 4.0;
    let real = base("Vídeo real (Open Proteus)", Some("openproteus"));
    let mut edit = base("Edit terminado (nitidez + color, sin IA)", None);
    edit.enhance.sharpen = 0.6;
    edit.enhance.saturation = 1.1;
    vec![nitido, limpio, viejo, real, edit]
}

pub fn load_presets_from(path: &std::path::Path) -> Vec<Preset> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_presets_to(path: &std::path::Path, presets: &[Preset]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(presets).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_values_add_no_filters() {
        let s = EnhanceSettings::default();
        assert_eq!(pre_filters(&s), "");
        assert_eq!(post_filters(&s, (1920, 1080), (1920, 1080)), "");
    }

    #[test]
    fn keep_mode_scales_ai_output_back_to_original() {
        let s = EnhanceSettings::default();
        assert_eq!(post_filters(&s, (1920, 1080), (3840, 2160)), "scale=1920:1080:flags=lanczos");
    }

    #[test]
    fn odd_sizes_become_even() {
        assert_eq!(target_size(ScaleMode::Keep, (575, 721)), (574, 720));
        assert_eq!(target_size(ScaleMode::Factor(1.5), (575, 721)), (862, 1082));
        assert_eq!(target_size(ScaleMode::Fixed(1081, 1921), (10, 10)), (1080, 1920));
    }

    #[test]
    fn filters_follow_the_sliders() {
        let s = EnhanceSettings { denoise: 4.0, deblock: 2.0, sharpen: 1.0, deband: 0.5, grain: 6.0,
                                  saturation: 1.2, ..Default::default() };
        let pre = pre_filters(&s);
        assert!(pre.starts_with("deblock=") && pre.contains(",hqdn3d=3.20:2.40:4.80:3.60"));
        let post = post_filters(&s, (1280, 720), (1280, 720));
        assert!(post.contains("unsharp=5:5:1.00:5:5:0.40"));
        assert!(post.contains("deband=1thr=0.0250"));
        assert!(post.contains("eq=brightness=0.000:contrast=1.000:saturation=1.200:gamma=1.000"));
        assert!(post.ends_with("noise=alls=6.0:allf=t"));
    }

    #[test]
    fn detail_slider_adds_local_contrast() {
        let s = EnhanceSettings { detail: 0.5, ..Default::default() };
        assert_eq!(post_filters(&s, (1280, 720), (1280, 720)), "unsharp=13:13:0.40:3:3:0");
    }

    #[test]
    fn old_presets_without_new_fields_still_load() {
        let old = r#"{"model":"animejanai-v3","scale":"Keep","denoise":1.0,"deblock":0.0,"sharpen":0.4,
            "deband":0.0,"grain":0.0,"brightness":0.0,"contrast":1.0,"saturation":1.0,"gamma":1.0}"#;
        let s: EnhanceSettings = serde_json::from_str(old).unwrap();
        assert_eq!((s.denoise, s.dehalo, s.detail, s.recover_original), (1.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn heavy_outputs_are_detected() {
        assert!(!too_heavy_for_playback(1080, 1200, 60.0));
        assert!(!too_heavy_for_playback(2160, 2400, 60.0));
        assert!(!too_heavy_for_playback(3840, 2160, 60.0));
        assert!(too_heavy_for_playback(2160, 2400, 120.0)); // el vídeo de Kanna que salía con bloques
        assert!(too_heavy_for_playback(3840, 2160, 120.0));
        assert!(too_heavy_for_playback(7680, 4320, 30.0));
    }

    #[test]
    fn encoder_args_per_codec() {
        let mut e = ExportSettings::default();
        assert!(e.encoder_args().join(" ").contains("libx264 -profile:v high -pix_fmt yuv420p -crf 14 -preset slow"));
        assert_eq!(e.extension(), "mp4");
        e.codec = Codec::ProRes;
        assert!(!e.encoder_args().contains(&"-crf".to_string()));
        assert_eq!(e.extension(), "mov");
        assert_eq!(e.audio_args()[1], "pcm_s16le");
    }

    #[test]
    fn presets_round_trip() {
        let dir = std::env::temp_dir().join(format!("realce-test-{}", std::process::id()));
        let path = dir.join("presets.json");
        let presets = factory_presets();
        save_presets_to(&path, &presets).unwrap();
        assert_eq!(load_presets_from(&path), presets);
        assert!(load_presets_from(&dir.join("no-existe.json")).is_empty());
        std::fs::remove_dir_all(dir).ok();
    }
}
