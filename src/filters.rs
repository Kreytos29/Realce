//! Filtros propios sobre fotogramas RGB24 en memoria (los que ffmpeg no trae).
//!
//! - `dehalo`: quita los halos claros alrededor de las líneas (típicos de vídeos sobre-afilados),
//!   recortando lo que sobresale por encima del entorno suavizado. No aclara las líneas oscuras.
//! - `blend_original`: mezcla un poco del fotograma original con el resultado de la IA
//!   («Recuperar detalle original» de Topaz) para que no quede tan liso.

const R: usize = 2; // radio del entorno (ventana 5×5)

/// Media móvil 1D de radio `R` (bordes repetidos), sobre `n` muestras separadas por `step`.
fn box_1d(src: &[f32], dst: &mut [f32], start: usize, n: usize, step: usize) {
    let at = |i: isize| src[start + (i.clamp(0, n as isize - 1) as usize) * step];
    let win = (2 * R + 1) as f32;
    let mut sum: f32 = (-(R as isize)..=R as isize).map(at).sum();
    for i in 0..n {
        dst[start + i * step] = sum / win;
        sum += at(i as isize + R as isize + 1) - at(i as isize - R as isize);
    }
}

/// Máximo móvil 1D de radio `R`.
fn max_1d(src: &[f32], dst: &mut [f32], start: usize, n: usize, step: usize) {
    for i in 0..n {
        let lo = i.saturating_sub(R);
        let hi = (i + R).min(n - 1);
        let mut m = f32::MIN;
        for j in lo..=hi {
            m = m.max(src[start + j * step]);
        }
        dst[start + i * step] = m;
    }
}

/// Quita halos claros. `strength` 0..1 (0 = no hace nada).
pub fn dehalo(rgb: &mut [u8], w: u32, h: u32, strength: f32) {
    let s = strength.clamp(0.0, 1.0);
    if s <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let (w, h) = (w as usize, h as usize);
    let n = w * h;
    // los tres canales son independientes: uno por hilo
    let src: &[u8] = rgb;
    let results: Vec<Vec<u8>> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..3)
            .map(|c| sc.spawn(move || dehalo_channel(src, w, h, n, c, s)))
            .collect();
        hs.into_iter().map(|t| t.join().unwrap()).collect()
    });
    for (c, chan) in results.iter().enumerate() {
        for i in 0..n {
            rgb[i * 3 + c] = chan[i];
        }
    }
}

fn dehalo_channel(rgb: &[u8], w: usize, h: usize, n: usize, c: usize, s: f32) -> Vec<u8> {
    let chan: Vec<f32> = (0..n).map(|i| rgb[i * 3 + c] as f32).collect();
    let mut a = vec![0f32; n];
    let mut b = vec![0f32; n];
    // entorno suavizado (caja 5×5)…
    for y in 0..h {
        box_1d(&chan, &mut a, y * w, w, 1);
    }
    for x in 0..w {
        box_1d(&a, &mut b, x, h, w);
    }
    // …y su máximo local (el techo «natural» sin halo)
    for y in 0..h {
        max_1d(&b, &mut a, y * w, w, 1);
    }
    for x in 0..w {
        max_1d(&a, &mut b, x, h, w);
    }
    (0..n)
        .map(|i| {
            let (v, ceil) = (chan[i], b[i]);
            if v > ceil { (v - (v - ceil) * s).round().clamp(0.0, 255.0) as u8 } else { v as u8 }
        })
        .collect()
}

/// Mezcla `orig` (tamaño `ow×oh`) dentro de `ai` (tamaño `aw×ah`) con peso `k` 0..1.
/// El original se agranda con interpolación bilineal si los tamaños no coinciden.
pub fn blend_original(ai: &mut [u8], aw: u32, ah: u32, orig: &[u8], ow: u32, oh: u32, k: f32) {
    let k = k.clamp(0.0, 1.0);
    if k <= 0.0 || aw == 0 || ah == 0 || ow == 0 || oh == 0 {
        return;
    }
    let (aw, ah, ow, oh) = (aw as usize, ah as usize, ow as usize, oh as usize);
    // coordenadas de muestreo precalculadas (centros de píxel alineados)
    let map = |dst: usize, src: usize| -> Vec<(usize, usize, f32)> {
        (0..dst)
            .map(|i| {
                let f = ((i as f32 + 0.5) * src as f32 / dst as f32 - 0.5).clamp(0.0, (src - 1) as f32);
                let i0 = f.floor() as usize;
                (i0, (i0 + 1).min(src - 1), f - i0 as f32)
            })
            .collect()
    };
    let xs = map(aw, ow);
    let ys = map(ah, oh);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    let rows_per = ah.div_ceil(threads);
    let (xs, ys) = (&xs, &ys);
    std::thread::scope(|sc| {
        for (chunk_i, chunk) in ai.chunks_mut(rows_per * aw * 3).enumerate() {
            sc.spawn(move || {
                for (ry, row) in chunk.chunks_mut(aw * 3).enumerate() {
                    let (y0, y1, fy) = ys[chunk_i * rows_per + ry];
                    let (r0, r1) = (&orig[y0 * ow * 3..(y0 + 1) * ow * 3], &orig[y1 * ow * 3..(y1 + 1) * ow * 3]);
                    for (x, &(x0, x1, fx)) in xs.iter().enumerate() {
                        for c in 0..3 {
                            let top = r0[x0 * 3 + c] as f32 * (1.0 - fx) + r0[x1 * 3 + c] as f32 * fx;
                            let bot = r1[x0 * 3 + c] as f32 * (1.0 - fx) + r1[x1 * 3 + c] as f32 * fx;
                            let o = top * (1.0 - fy) + bot * fy;
                            let p = &mut row[x * 3 + c];
                            *p = (*p as f32 * (1.0 - k) + o * k).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let p = f(x, y);
                v[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[p, p, p]);
            }
        }
        v
    }
    fn px(v: &[u8], w: usize, x: usize, y: usize) -> u8 {
        v[(y * w + x) * 3]
    }

    #[test]
    fn dehalo_zero_or_flat_does_nothing() {
        let orig = img(16, 16, |x, _| if x == 8 { 255 } else { 100 });
        let mut a = orig.clone();
        dehalo(&mut a, 16, 16, 0.0);
        assert_eq!(a, orig);
        let flat = img(16, 16, |_, _| 120);
        let mut b = flat.clone();
        dehalo(&mut b, 16, 16, 1.0);
        assert_eq!(b, flat);
    }

    #[test]
    fn dehalo_removes_bright_ring_but_keeps_dark_lines() {
        // borde oscuro→claro con un halo brillante de 1 px en el límite
        let halo = img(24, 8, |x, _| match x { 0..=11 => 50, 12 => 255, _ => 180 });
        let mut a = halo.clone();
        dehalo(&mut a, 24, 8, 1.0);
        assert!(px(&a, 24, 12, 4) < 200, "el halo sigue: {}", px(&a, 24, 12, 4));
        assert_eq!(px(&a, 24, 2, 4), 50);
        assert_eq!(px(&a, 24, 20, 4), 180);
        // una línea oscura (contorno de anime) no se toca
        let line = img(24, 8, |x, _| if x == 12 { 20 } else { 200 });
        let mut b = line.clone();
        dehalo(&mut b, 24, 8, 1.0);
        assert_eq!(b, line);
    }

    #[test]
    fn blend_mixes_and_upscales_original() {
        let mut ai = img(8, 8, |_, _| 200);
        let orig = img(4, 4, |_, _| 100);
        blend_original(&mut ai, 8, 8, &orig, 4, 4, 0.25);
        assert!(ai.iter().all(|&p| p == 175));
        let mut same = img(4, 4, |x, _| (x * 50) as u8);
        let o2 = img(4, 4, |_, y| (y * 60) as u8);
        blend_original(&mut same, 4, 4, &o2, 4, 4, 1.0);
        assert_eq!(same, o2);
        let mut untouched = img(4, 4, |_, _| 9);
        blend_original(&mut untouched, 4, 4, &o2, 4, 4, 0.0);
        assert!(untouched.iter().all(|&p| p == 9));
    }
}
