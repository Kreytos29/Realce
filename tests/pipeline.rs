use realce::pipeline::{self, Job, JobKind};
use realce::settings::{EnhanceSettings, ExportSettings, InterpSettings, ScaleMode};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn tmpdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("realce-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn clip(dir: &Path, name: &str, size: &str, secs: u32, fps: u32, audio: bool) -> PathBuf {
    let out = dir.join(name);
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc2=s={size}:r={fps}:d={secs}")]);
    if audio {
        cmd.args(["-f", "lavfi", "-i", &format!("sine=d={secs}"), "-shortest"]);
    }
    cmd.args(["-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(&out);
    assert!(cmd.status().unwrap().success());
    out
}

fn fast_enhance() -> EnhanceSettings {
    EnhanceSettings { model: Some("animejanai-v3-rapido".into()), ..Default::default() }
}

fn job(kind: JobKind, input: &Path, enhance: EnhanceSettings) -> Job {
    Job { kind, input: input.to_path_buf(), output: pipeline::output_path(input, &ExportSettings::default(), kind),
          enhance, interp: InterpSettings::default(), export: ExportSettings::default() }
}

fn run(j: &Job) -> Result<PathBuf, String> {
    pipeline::run_job(j, &Arc::new(AtomicBool::new(false)), &|_p| {})
}

#[test]
fn probe_reads_size_and_audio() {
    let d = tmpdir("probe");
    let info = pipeline::probe(&clip(&d, "a.mp4", "320x240", 1, 10, true)).unwrap();
    assert_eq!((info.width, info.height), (320, 240));
    assert!(info.has_audio && (info.fps - 10.0).abs() < 0.01 && info.frames >= 9);
}

#[test]
fn enhance_keeps_size_with_keep_mode() {
    let d = tmpdir("keep");
    let src = clip(&d, "a.mp4", "160x90", 1, 10, true);
    let out = run(&job(JobKind::Enhance, &src, fast_enhance())).unwrap();
    let info = pipeline::probe(&out).unwrap();
    assert_eq!((info.width, info.height), (160, 90));
    assert!(info.has_audio);
    assert!((info.frames as i64 - 10).abs() <= 1, "fotogramas {}", info.frames);
}

#[test]
fn enhance_without_audio_and_2x() {
    let d = tmpdir("noaudio");
    let src = clip(&d, "a.mp4", "160x90", 1, 10, false);
    let mut s = fast_enhance();
    s.scale = ScaleMode::Factor(2.0);
    let info = pipeline::probe(&run(&job(JobKind::Enhance, &src, s)).unwrap()).unwrap();
    assert_eq!((info.width, info.height, info.has_audio), (320, 180, false));
}

#[test]
fn odd_size_ok() {
    let d = tmpdir("odd");
    let src = clip(&d, "a.mp4", "176x122", 1, 10, false);
    // tamaño impar real: recortado con ffmpeg a 175x121
    let odd = d.join("odd.mkv");
    assert!(Command::new("ffmpeg").args(["-v", "error", "-y", "-i"]).arg(&src)
        .args(["-vf", "crop=175:121:0:0", "-c:v", "libx264rgb"]).arg(&odd).status().unwrap().success());
    let info = pipeline::probe(&run(&job(JobKind::Enhance, &odd, fast_enhance())).unwrap()).unwrap();
    assert_eq!((info.width, info.height), (174, 120));
}

#[test]
fn filters_only_without_model() {
    let d = tmpdir("nomodel");
    let src = clip(&d, "a.mp4", "160x90", 1, 10, false);
    let s = EnhanceSettings { model: None, sharpen: 1.0, saturation: 1.3, ..Default::default() };
    let info = pipeline::probe(&run(&job(JobKind::Enhance, &src, s)).unwrap()).unwrap();
    assert_eq!((info.width, info.height), (160, 90));
}

#[test]
fn interpolate_doubles_fps() {
    let d = tmpdir("rife");
    let src = clip(&d, "a.mp4", "160x90", 1, 10, false);
    let info = pipeline::probe(&run(&job(JobKind::Interpolate, &src, fast_enhance())).unwrap()).unwrap();
    assert!((info.fps - 20.0).abs() < 0.1, "fps {}", info.fps);
}

#[test]
fn preview_sizes() {
    let d = tmpdir("preview");
    let src = clip(&d, "a.mp4", "320x180", 1, 10, false);
    let model = realce::engine::Model::load(&realce::engine::models_dir().join("animejanai-v3-rapido"), true).unwrap();
    let p = pipeline::preview(&src, 0.5, &fast_enhance(), Some(&model)).unwrap();
    assert_eq!((p.width, p.height), (320, 180));
    assert_eq!(p.before.len(), 320 * 180 * 3);
    assert_eq!(p.after.len(), 320 * 180 * 3);
    assert_ne!(p.before, p.after);
}

#[test]
fn cancel_leaves_nothing() {
    let d = tmpdir("cancel");
    let src = clip(&d, "a.mp4", "640x360", 4, 30, true);
    let j = job(JobKind::Enhance, &src, fast_enhance());
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let result = pipeline::run_job(&j, &cancel, &move |p| {
        if p.percent > 10.0 {
            c2.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    });
    assert!(result.is_err());
    assert!(!j.output.exists(), "quedó la salida a medias");
    let left = Command::new("pgrep").args(["-f", &format!("^ffmpeg.*{}", d.display())]).output().unwrap();
    assert!(left.stdout.is_empty(), "quedaron procesos: {}", String::from_utf8_lossy(&left.stdout));
}

#[test]
fn rotated_phone_video() {
    // vídeo con metadato de rotación (como los verticales del celular): 160x90 girado 90° = 90x160
    let d = tmpdir("rot");
    let src = clip(&d, "a.mp4", "160x90", 1, 10, false);
    let rotated = d.join("rot.mp4");
    assert!(Command::new("ffmpeg").args(["-v", "error", "-y", "-display_rotation", "90", "-i"]).arg(&src)
        .args(["-c", "copy"]).arg(&rotated).status().unwrap().success());
    let info = pipeline::probe(&rotated).unwrap();
    assert_eq!((info.width, info.height), (90, 160), "probe debe dar el tamaño ya girado");
    let out = run(&job(JobKind::Enhance, &rotated, fast_enhance())).unwrap();
    let o = pipeline::probe(&out).unwrap();
    assert_eq!((o.width, o.height), (90, 160));
}
