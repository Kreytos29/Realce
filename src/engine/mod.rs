//! Motor de IA: modelos ncnn (Vulkan) que agrandan/limpian imágenes RGB24.
//!
//! Cada modelo se MIDE al cargarlo (en vez de suponerlo): con entradas de 64 y 96 px se calcula
//! su escala `a` y el borde que pierde `b` (Real-CUGAN recorta; ESRGAN no): salida = a·entrada − b.
//! La imagen se procesa por teselas con margen (reflejado en los bordes) para no agotar la VRAM.

mod ffi;

use ffi::*;
use serde::Deserialize;
use std::ffi::CString;
use std::path::{Path, PathBuf};

pub const DEFAULT_TILE: u32 = 256;
const OVERLAP: u32 = 12; // contexto extra por lado, en px de entrada
const WORKERS: usize = 2; // teselas en paralelo (la gráfica no espera a la CPU)

#[derive(Debug, Clone, Deserialize)]
struct Info {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    license: String,
    input: String,
    output: String,
}

/// Un modelo instalado, para mostrarlo en la interfaz.
#[derive(Debug, Clone)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub license: String,
    pub dir: PathBuf,
}

pub fn models_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share/realce/models")
}

pub fn list_models() -> Vec<ModelEntry> {
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(models_dir()) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if let Ok(info) = read_info(&dir) {
                out.push(ModelEntry {
                    id: entry.file_name().to_string_lossy().into_owned(),
                    name: info.name,
                    description: info.description,
                    license: info.license,
                    dir,
                });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn read_info(dir: &Path) -> Result<Info, String> {
    let text = std::fs::read_to_string(dir.join("info.json"))
        .map_err(|e| format!("No se encontró el modelo en {}: {e}", dir.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("info.json inválido en {}: {e}", dir.display()))
}

pub struct Model {
    net: ncnn_net_t,
    opt: ncnn_option_t,
    input: CString,
    output: CString,
    scale: u32,
    lost: u32, // px de salida que el modelo recorta en total (ambos lados)
}

// ncnn permite varios extractores a la vez sobre la misma red (cada uno con su comando de Vulkan).
unsafe impl Send for Model {}
unsafe impl Sync for Model {}

impl Drop for Model {
    fn drop(&mut self) {
        unsafe {
            ffi::ncnn_net_destroy(self.net);
            ffi::ncnn_option_destroy(self.opt);
        }
    }
}

impl Model {
    pub fn load(dir: &Path, gpu: bool) -> Result<Model, String> {
        let info = read_info(dir)?;
        let param = CString::new(dir.join("model.param").to_string_lossy().as_bytes()).unwrap();
        let bin = CString::new(dir.join("model.bin").to_string_lossy().as_bytes()).unwrap();
        let (net, opt) = unsafe {
            let opt = ncnn_option_create();
            ncnn_option_set_use_vulkan_compute(opt, gpu as i32);
            ncnn_option_set_num_threads(opt, 4);
            let net = ncnn_net_create();
            ncnn_net_set_option(net, opt);
            (net, opt)
        };
        let mut model = Model {
            net,
            opt,
            input: CString::new(info.input).unwrap(),
            output: CString::new(info.output).unwrap(),
            scale: 1,
            lost: 0,
        };
        unsafe {
            if ncnn_net_load_param(net, param.as_ptr()) != 0 || ncnn_net_load_model(net, bin.as_ptr()) != 0 {
                return Err(format!("No se pudo cargar el modelo de {}", dir.display()));
            }
        }
        let gray = vec![128u8; 96 * 96 * 3];
        let (o64, _) = model.run(&gray[..64 * 64 * 3], 64, 64)?;
        let (o96, _) = model.run(&gray, 96, 96)?;
        let scale = (o96.0 - o64.0) / 32;
        if scale == 0 {
            return Err("El modelo no agranda la imagen".into());
        }
        model.scale = scale;
        model.lost = scale * 64 - o64.0;
        Ok(model)
    }

    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// Ejecuta la red sobre una imagen RGB24 tal cual. Devuelve ((ancho, alto), píxeles RGB24).
    fn run(&self, rgb: &[u8], w: u32, h: u32) -> Result<((u32, u32), Vec<u8>), String> {
        unsafe {
            let input = ncnn_mat_from_pixels(rgb.as_ptr(), NCNN_MAT_PIXEL_RGB, w as i32, h as i32, (w * 3) as i32,
                                             std::ptr::null_mut());
            let norm = [1.0f32 / 255.0; 3];
            ncnn_mat_substract_mean_normalize(input, std::ptr::null(), norm.as_ptr());
            let ex = ncnn_extractor_create(self.net);
            ncnn_extractor_input(ex, self.input.as_ptr(), input);
            let mut out: ncnn_mat_t = std::ptr::null_mut();
            let code = ncnn_extractor_extract(ex, self.output.as_ptr(), &mut out);
            ncnn_extractor_destroy(ex);
            ncnn_mat_destroy(input);
            if code != 0 || out.is_null() {
                return Err("La IA falló al procesar (¿falta memoria de la gráfica?)".into());
            }
            let (ow, oh) = (ncnn_mat_get_w(out) as u32, ncnn_mat_get_h(out) as u32);
            let denorm = [255.0f32; 3];
            ncnn_mat_substract_mean_normalize(out, std::ptr::null(), denorm.as_ptr());
            let mut pixels = vec![0u8; (ow * oh * 3) as usize];
            ncnn_mat_to_pixels(out, pixels.as_mut_ptr(), NCNN_MAT_PIXEL_RGB, (ow * 3) as i32);
            ncnn_mat_destroy(out);
            Ok(((ow, oh), pixels))
        }
    }

    pub fn upscale(&self, rgb: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
        self.upscale_with_tile(rgb, w, h, DEFAULT_TILE)
    }

    /// Agranda por teselas de `tile` px (núcleo) con margen; la salida mide w·escala × h·escala.
    pub fn upscale_with_tile(&self, rgb: &[u8], w: u32, h: u32, tile: u32) -> Result<Vec<u8>, String> {
        if rgb.len() != (w * h * 3) as usize {
            return Err("Tamaño de imagen inconsistente".into());
        }
        let a = self.scale;
        let lost_in = (self.lost + 2 * a - 1) / (2 * a); // px de entrada que se pierden por lado
        let ctx = OVERLAP + lost_in;
        let padded = reflect_pad(rgb, w, h, ctx);
        let pw = w + 2 * ctx;
        let (ow, oh) = (w * a, h * a);
        // lista de teselas (x0, y0, ancho, alto) del núcleo
        let mut tiles = Vec::new();
        let mut y0 = 0;
        while y0 < h {
            let th = tile.min(h - y0);
            let mut x0 = 0;
            while x0 < w {
                let tw = tile.min(w - x0);
                tiles.push((x0, y0, tw, th));
                x0 += tw;
            }
            y0 += th;
        }
        let off = a * ctx - self.lost / 2;
        let ph = h + 2 * ctx;
        let next = std::sync::atomic::AtomicUsize::new(0);
        // varios hilos: mientras la gráfica procesa una tesela, la CPU prepara/copia la siguiente
        let results: Vec<Result<Vec<(u32, u32, u32, u32, u32, Vec<u8>)>, String>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..WORKERS).map(|_| scope.spawn(|| {
                let mut done = Vec::new();
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(&(x0, y0, tw, th)) = tiles.get(i) else { break };
                    let rw = align4(tw + 2 * ctx);
                    let rh = align4(th + 2 * ctx);
                    let region = crop_clamped(&padded, pw, ph, x0, y0, rw, rh);
                    let ((rw_out, _), result) = self.run(&region, rw, rh)?;
                    done.push((x0, y0, tw, th, rw_out, result));
                }
                Ok(done)
            })).collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut out = vec![0u8; (ow * oh * 3) as usize];
        for batch in results {
            for (x0, y0, tw, th, rw_out, result) in batch? {
                for row in 0..th * a {
                    let src = (((off + row) * rw_out + off) * 3) as usize;
                    let dst = (((y0 * a + row) * ow + x0 * a) * 3) as usize;
                    let len = (tw * a * 3) as usize;
                    out[dst..dst + len].copy_from_slice(&result[src..src + len]);
                }
            }
        }
        Ok(out)
    }
}

fn align4(v: u32) -> u32 {
    v.div_ceil(4) * 4
}

/// Rellena la imagen con `p` px reflejados por cada lado.
fn reflect_pad(rgb: &[u8], w: u32, h: u32, p: u32) -> Vec<u8> {
    let (pw, ph) = (w + 2 * p, h + 2 * p);
    let mut out = vec![0u8; (pw * ph * 3) as usize];
    let reflect = |v: i64, n: i64| -> i64 {
        let mut v = v;
        if n == 1 {
            return 0;
        }
        while v < 0 || v >= n {
            v = if v < 0 { -v } else { 2 * (n - 1) - v };
        }
        v
    };
    for y in 0..ph {
        let sy = reflect(y as i64 - p as i64, h as i64) as u32;
        for x in 0..pw {
            let sx = reflect(x as i64 - p as i64, w as i64) as u32;
            let s = ((sy * w + sx) * 3) as usize;
            let d = ((y * pw + x) * 3) as usize;
            out[d..d + 3].copy_from_slice(&rgb[s..s + 3]);
        }
    }
    out
}

/// Recorta (x, y, w, h) de una imagen; lo que se salga repite el último píxel.
fn crop_clamped(img: &[u8], iw: u32, ih: u32, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 3) as usize];
    for row in 0..h {
        let sy = (y + row).min(ih - 1);
        for col in 0..w {
            let sx = (x + col).min(iw - 1);
            let s = ((sy * iw + sx) * 3) as usize;
            let d = ((row * w + col) * 3) as usize;
            out[d..d + 3].copy_from_slice(&img[s..s + 3]);
        }
    }
    out
}
