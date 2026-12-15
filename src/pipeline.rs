//! Tubería de vídeo.
//!
//! Mejorar: `ffmpeg` decodifica (con los filtros previos) a RGB24 crudo → la IA procesa cada fotograma
//! en memoria → `ffmpeg` codifica (filtros posteriores + audio del original). Tres hilos en cadena
//! (decodificar · IA · codificar) para que la gráfica no espere. Sin archivos intermedios.
//! Interpolar: `video2x -p rife` (dentro de una pseudo-terminal con `script` para leer su progreso).

use crate::engine::{models_dir, Model};
use crate::filters::{blend_original, dehalo};
use crate::settings::{post_filters, pre_filters, target_size, EnhanceSettings, ExportSettings, InterpSettings, Codec};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

#[derive(Debug, Clone)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub fps_str: String,
    pub frames: u64,
    pub duration: f64,
    pub has_audio: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Enhance,
    Interpolate,
    Both,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub kind: JobKind,
    pub input: PathBuf,
    pub output: PathBuf,
    pub enhance: EnhanceSettings,
    pub interp: InterpSettings,
    pub export: ExportSettings,
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub percent: f64,
    pub frame: u64,
    pub total: u64,
    pub fps: f64,
    pub remaining_s: f64,
    pub stage: String,
}

pub struct Preview {
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

pub fn probe(path: &Path) -> Result<VideoInfo, String> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries",
               "stream=codec_type,width,height,avg_frame_rate,r_frame_rate,nb_frames:stream_side_data=rotation\
                :stream_tags=rotate:format=duration",
               "-of", "json"])
        .arg(path).output().map_err(|e| format!("No se pudo ejecutar ffprobe: {e}"))?;
    let json: serde_json::Value = serde_json::from_slice(&out.stdout)
        .map_err(|_| format!("No es un vídeo válido: {}", path.display()))?;
    let streams = json["streams"].as_array().cloned().unwrap_or_default();
    let video = streams.iter().find(|s| s["codec_type"] == "video")
        .ok_or_else(|| format!("No tiene vídeo: {}", path.display()))?;
    let rate = |key: &str| -> Option<(String, f64)> {
        let s = video[key].as_str()?;
        let (n, d) = s.split_once('/')?;
        let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
        (n > 0.0 && d > 0.0).then(|| (s.to_string(), n / d))
    };
    let (fps_str, fps) = rate("avg_frame_rate").or_else(|| rate("r_frame_rate")).unwrap_or(("30/1".into(), 30.0));
    let duration: f64 = json["format"]["duration"].as_str().and_then(|d| d.parse().ok()).unwrap_or(0.0);
    let frames = video["nb_frames"].as_str().and_then(|n| n.parse().ok())
        .unwrap_or((duration * fps).round() as u64);
    // vídeos girados (verticales del celular): ffmpeg entrega los fotogramas ya girados
    let rotation = video["side_data_list"].as_array().and_then(|l| l.iter().find_map(|s| s["rotation"].as_f64()))
        .or_else(|| video["tags"]["rotate"].as_str().and_then(|r| r.parse().ok()))
        .unwrap_or(0.0);
    let (mut width, mut height) = (video["width"].as_u64().unwrap_or(0) as u32, video["height"].as_u64().unwrap_or(0) as u32);
    if (rotation.abs().round() as i64) % 180 == 90 {
        std::mem::swap(&mut width, &mut height);
    }
    Ok(VideoInfo {
        width,
        height,
        fps, fps_str, frames, duration,
        has_audio: streams.iter().any(|s| s["codec_type"] == "audio"),
    })
}

/// Nombre de salida junto al original (o en la carpeta elegida): «clip - realce.mp4».
pub fn output_path(input: &Path, export: &ExportSettings, kind: JobKind) -> PathBuf {
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let tag = match kind {
        JobKind::Enhance => "realce",
        JobKind::Interpolate => "fluido",
        JobKind::Both => "realce fluido",
    };
    let folder = export.folder.clone().unwrap_or_else(|| input.parent().unwrap_or(Path::new(".")).to_path_buf());
    let mut path = folder.join(format!("{stem} - {tag}.{}", export.extension()));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{stem} - {tag} ({n}).{}", export.extension()));
        n += 1;
    }
    path
}

fn ffmpeg_frame(path: &Path, t: f64, vf: &str) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-ss", &format!("{t:.3}")]).arg("-i").arg(path).args(["-frames:v", "1"]);
    if !vf.is_empty() {
        cmd.args(["-vf", vf]);
    }
    let out = cmd.args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().map_err(|e| e.to_string())?;
    if out.stdout.is_empty() {
        return Err(format!("No se pudo leer el fotograma: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

fn ffmpeg_raw_filter(rgb: &[u8], size: (u32, u32), vf: &str) -> Result<Vec<u8>, String> {
    if vf.is_empty() {
        return Ok(rgb.to_vec());
    }
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", size.0, size.1),
               "-i", "-", "-vf", vf, "-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().unwrap();
    let data = rgb.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&data));
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = writer.join();
    if out.stdout.is_empty() {
        return Err(format!("Filtro inválido: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

/// Antes/después de un fotograma, ambos al tamaño final (el «antes» se escala con lanczos para comparar).
pub fn preview(path: &Path, t: f64, s: &EnhanceSettings, model: Option<&Model>) -> Result<Preview, String> {
    let info = probe(path)?;
    let src = (info.width, info.height);
    let (tw, th) = target_size(s.scale, src);
    let before = ffmpeg_frame(path, t, &format!("scale={tw}:{th}:flags=lanczos"))?;
    let mut cleaned = ffmpeg_frame(path, t, &pre_filters(s))?;
    dehalo(&mut cleaned, src.0, src.1, s.dehalo);
    let (ai_rgb, ai_size) = match model {
        Some(m) => {
            let size = (src.0 * m.scale(), src.1 * m.scale());
            let mut out = m.upscale(&cleaned, src.0, src.1)?;
            blend_original(&mut out, size.0, size.1, &cleaned, src.0, src.1, s.recover_original);
            (out, size)
        }
        None => (cleaned, src),
    };
    let after = ffmpeg_raw_filter(&ai_rgb, ai_size, &post_filters(s, src, ai_size))?;
    Ok(Preview { before, after, width: tw, height: th })
}

/// Mata el grupo de procesos de un hijo (lanzado con su propio grupo).
fn kill_group(child: &mut Child) {
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.wait();
}

fn spawn_group(cmd: &mut Command) -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    cmd.process_group(0).spawn()
}

pub fn run_job(job: &Job, cancel: &Arc<AtomicBool>, progress: &(dyn Fn(Progress) + Sync)) -> Result<PathBuf, String> {
    let result = match job.kind {
        JobKind::Enhance => enhance(&job.input, &job.output, &job.enhance, &job.export, cancel, progress, (0.0, 100.0)),
        JobKind::Interpolate => interpolate(&job.input, &job.output, &job.interp, &job.export, cancel, progress,
                                            (0.0, 100.0)),
        JobKind::Both => {
            let tmp = job.output.with_file_name(format!(".realce-tmp-{}.mkv", std::process::id()));
            let mut lossless = job.export.clone();
            lossless.codec = Codec::H264;
            lossless.crf = 8;
            lossless.preset = "veryfast".into();
            let r = enhance(&job.input, &tmp, &job.enhance, &lossless, cancel, progress, (0.0, 60.0))
                .and_then(|_| interpolate(&tmp, &job.output, &job.interp, &job.export, cancel, progress, (60.0, 100.0)));
            let _ = std::fs::remove_file(&tmp);
            r
        }
    };
    if result.is_err() {
        let _ = std::fs::remove_file(&job.output);
    }
    result.map(|_| job.output.clone())
}

#[allow(clippy::too_many_arguments)]
fn enhance(input: &Path, output: &Path, s: &EnhanceSettings, export: &ExportSettings, cancel: &Arc<AtomicBool>,
           progress: &(dyn Fn(Progress) + Sync), range: (f64, f64)) -> Result<(), String> {
    let info = probe(input)?;
    let src = (info.width, info.height);
    let model = match &s.model {
        Some(id) => Some(Arc::new(Model::load(&models_dir().join(id), true)?)),
        None => None,
    };
    let ai = model.as_ref().map(|m| (src.0 * m.scale(), src.1 * m.scale())).unwrap_or(src);
    let frame_bytes = (src.0 * src.1 * 3) as usize;

    let mut dec_cmd = Command::new("ffmpeg");
    dec_cmd.args(["-v", "error", "-i"]).arg(input).args(["-map", "0:v:0", "-fps_mode", "cfr", "-r", &info.fps_str]);
    let pre = pre_filters(s);
    if !pre.is_empty() {
        dec_cmd.args(["-vf", &pre]);
    }
    dec_cmd.args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut decoder = spawn_group(&mut dec_cmd).map_err(|e| format!("No se pudo abrir ffmpeg: {e}"))?;

    let mut enc_cmd = Command::new("ffmpeg");
    enc_cmd.args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", ai.0, ai.1),
                  "-r", &info.fps_str, "-i", "-"]);
    let audio = export.audio && info.has_audio;
    if audio {
        enc_cmd.arg("-i").arg(input).args(["-map", "0:v:0", "-map", "1:a:0"]);
    }
    let post = post_filters(s, src, ai);
    if !post.is_empty() {
        enc_cmd.args(["-vf", &post]);
    }
    enc_cmd.args(export.encoder_args());
    if audio {
        enc_cmd.args(export.audio_args()).arg("-shortest");
    }
    if export.codec != Codec::ProRes {
        enc_cmd.args(["-movflags", "+faststart"]);
    }
    enc_cmd.arg(output).stdin(Stdio::piped()).stderr(Stdio::piped());
    let mut encoder = match spawn_group(&mut enc_cmd) {
        Ok(e) => e,
        Err(e) => {
            kill_group(&mut decoder);
            return Err(format!("No se pudo abrir el codificador: {e}"));
        }
    };

    // decodificar → IA → codificar, cada etapa en su hilo con colas cortas
    let (raw_tx, raw_rx) = mpsc::sync_channel::<Vec<u8>>(4);
    let (done_tx, done_rx) = mpsc::sync_channel::<Vec<u8>>(4);
    let mut dec_out = decoder.stdout.take().unwrap();
    let cancel_dec = cancel.clone();
    let reader = std::thread::spawn(move || {
        loop {
            if cancel_dec.load(Ordering::SeqCst) {
                break;
            }
            let mut buf = vec![0u8; frame_bytes];
            if dec_out.read_exact(&mut buf).is_err() || raw_tx.send(buf).is_err() {
                break;
            }
        }
    });
    let model_ai = model.clone();
    let cancel_ai = cancel.clone();
    let (halo, mix) = (s.dehalo, s.recover_original);
    let worker = std::thread::spawn(move || -> Result<(), String> {
        for mut frame in raw_rx {
            if cancel_ai.load(Ordering::SeqCst) {
                break;
            }
            dehalo(&mut frame, src.0, src.1, halo);
            let out = match &model_ai {
                Some(m) => {
                    let mut up = m.upscale(&frame, src.0, src.1)?;
                    blend_original(&mut up, ai.0, ai.1, &frame, src.0, src.1, mix);
                    up
                }
                None => frame,
            };
            if done_tx.send(out).is_err() {
                break;
            }
        }
        Ok(())
    });
    let mut enc_in = encoder.stdin.take().unwrap();
    let start = Instant::now();
    let total = info.frames.max(1);
    let mut written = 0u64;
    let mut write_error = None;
    for frame in done_rx {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        if let Err(e) = enc_in.write_all(&frame) {
            write_error = Some(e.to_string());
            break;
        }
        written += 1;
        if written % 3 == 0 || written == total {
            let elapsed = start.elapsed().as_secs_f64();
            let fps = written as f64 / elapsed.max(0.001);
            let share = (written as f64 / total as f64).min(1.0);
            progress(Progress {
                percent: range.0 + share * (range.1 - range.0), frame: written, total, fps,
                remaining_s: (total.saturating_sub(written)) as f64 / fps.max(0.001),
                stage: "Mejorando con IA".into(),
            });
        }
    }
    drop(enc_in);
    if cancel.load(Ordering::SeqCst) {
        kill_group(&mut decoder);
        kill_group(&mut encoder);
        let _ = reader.join();
        let _ = worker.join();
        let _ = std::fs::remove_file(output);
        return Err("Cancelado".into());
    }
    let ai_result = worker.join().unwrap_or(Err("La IA se detuvo".into()));
    let _ = reader.join();
    let _ = decoder.wait();
    let enc = encoder.wait_with_output().map_err(|e| e.to_string())?;
    ai_result?;
    if !enc.status.success() || write_error.is_some() {
        let tail: String = String::from_utf8_lossy(&enc.stderr).lines().rev().take(3).collect::<Vec<_>>().join(" | ");
        return Err(format!("Falló al guardar el vídeo: {tail}"));
    }
    Ok(())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[allow(clippy::too_many_arguments)]
fn interpolate(input: &Path, output: &Path, s: &InterpSettings, export: &ExportSettings, cancel: &Arc<AtomicBool>,
               progress: &(dyn Fn(Progress) + Sync), range: (f64, f64)) -> Result<(), String> {
    let mut args: Vec<String> = vec!["video2x".into(), "-i".into(), input.to_string_lossy().into(), "-o".into(),
        output.to_string_lossy().into(), "-p".into(), "rife".into(), "--rife-model".into(), s.model.clone(),
        "-m".into(), s.multiplier.to_string(), "-t".into(), s.scene_threshold.to_string()];
    match export.codec {
        Codec::H264 => args.extend(["-c", "libx264", "--pix-fmt", "yuv420p"].map(String::from)),
        Codec::H265 => args.extend(["-c", "libx265", "--pix-fmt", "yuv420p"].map(String::from)),
        Codec::ProRes => args.extend(["-c", "prores_ks", "--pix-fmt", "yuv422p10le", "-e", "profile=3"].map(String::from)),
    }
    if export.codec != Codec::ProRes {
        args.extend(["-e".into(), format!("crf={}", export.crf), "-e".into(), format!("preset={}", export.preset)]);
    }
    if !export.audio {
        args.push("--no-copy-streams".into());
    }
    let line = args.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ");
    // `script` da a video2x una terminal: solo así escribe su barra de progreso
    let mut cmd = Command::new("script");
    cmd.args(["-qfec", &line, "/dev/null"]).stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null());
    let mut child = spawn_group(&mut cmd).map_err(|e| format!("No se pudo abrir video2x: {e}"))?;
    let mut out = child.stdout.take().unwrap();
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut last_error = String::new();
    loop {
        if cancel.load(Ordering::SeqCst) {
            kill_group(&mut child);
            let _ = std::fs::remove_file(output);
            return Err("Cancelado".into());
        }
        let n = match out.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        buffer.extend_from_slice(&chunk[..n]);
        while let Some(pos) = buffer.iter().position(|&b| b == b'\r' || b == b'\n') {
            let raw: Vec<u8> = buffer.drain(..=pos).collect();
            let text = String::from_utf8_lossy(&raw);
            if text.contains("[error]") || text.contains("[critical]") {
                last_error = text.trim().to_string();
            }
            if let Some(p) = parse_video2x(&text) {
                progress(Progress { percent: range.0 + p.percent / 100.0 * (range.1 - range.0), stage: "Interpolando (RIFE)".into(), ..p });
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() || !output.exists() {
        return Err(format!("video2x falló: {last_error}"));
    }
    Ok(())
}

/// «frame=1234/34560 (3.57%); fps=14.20; elapsed=00:01:27; remaining=00:39:10»
pub fn parse_video2x(line: &str) -> Option<Progress> {
    let clean: String = {
        let mut out = String::new();
        let mut esc = false;
        for c in line.chars() {
            if c == '\x1b' { esc = true; continue; }
            if esc { if c.is_ascii_alphabetic() { esc = false; } continue; }
            out.push(c);
        }
        out
    };
    let rest = clean.split("frame=").nth(1)?;
    let (frames, rest) = rest.split_once(' ')?;
    let (frame, total) = frames.split_once('/')?;
    let percent: f64 = rest.split_once('(')?.1.split_once('%')?.0.parse().ok()?;
    let fps: f64 = rest.split("fps=").nth(1).and_then(|f| f.split(';').next()).and_then(|f| f.parse().ok())
        .filter(|f: &f64| f.is_finite()).unwrap_or(0.0);
    let remaining = rest.split("remaining=").nth(1).map(|r| r.trim()).unwrap_or("00:00:00");
    let secs: f64 = remaining.split(':').filter_map(|p| p.parse::<f64>().ok()).fold(0.0, |acc, v| acc * 60.0 + v);
    Some(Progress { percent, frame: frame.parse().ok()?, total: total.parse().ok()?, fps, remaining_s: secs,
                    stage: String::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_video2x_progress() {
        let p = parse_video2x("\x1b[Kframe=1234/34560 (3.57%); fps=14.20; elapsed=00:01:27; remaining=00:39:10").unwrap();
        assert_eq!((p.frame, p.total), (1234, 34560));
        assert!((p.percent - 3.57).abs() < 1e-9 && (p.fps - 14.2).abs() < 1e-9);
        assert_eq!(p.remaining_s, 39.0 * 60.0 + 10.0);
        assert_eq!(parse_video2x("frame=0/90 (0.00%); fps=-nan; elapsed=00:00:00; remaining=00:00:00").unwrap().fps, 0.0);
        assert!(parse_video2x("[info] Processing file").is_none());
    }
}
