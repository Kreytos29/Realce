use realce::pipeline::{output_path, Job, JobKind};
use realce::queue::{Queue, Status};
use realce::settings::{EnhanceSettings, ExportSettings, InterpSettings};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn clip(name: &str, secs: u32) -> PathBuf {
    let d = std::env::temp_dir().join(format!("realce-queue-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let out = d.join(name);
    assert!(Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "lavfi", "-i",
        &format!("testsrc2=s=320x180:r=15:d={secs}"), "-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(&out)
        .status().unwrap().success());
    out
}

fn job(input: &Path) -> Job {
    let export = ExportSettings::default();
    Job { kind: JobKind::Enhance, output: output_path(input, &export, JobKind::Enhance), input: input.into(),
          enhance: EnhanceSettings { model: Some("animejanai-v3-rapido".into()), ..Default::default() },
          interp: InterpSettings::default(), export }
}

fn wait_until(q: &Queue, done: impl Fn(&[Status]) -> bool) -> Vec<Status> {
    let start = Instant::now();
    loop {
        let s: Vec<Status> = q.snapshot().into_iter().map(|i| i.status).collect();
        if done(&s) || start.elapsed() > Duration::from_secs(120) {
            return s;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn runs_one_at_a_time_and_finishes_all() {
    let q = Queue::new();
    q.add(job(&clip("a.mp4", 2)));
    q.add(job(&clip("b.mp4", 1)));
    let mut saw_both_running = false;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(120) {
        let s: Vec<Status> = q.snapshot().into_iter().map(|i| i.status).collect();
        saw_both_running |= s.iter().filter(|s| matches!(s, Status::Running)).count() > 1;
        if s.iter().all(|s| matches!(s, Status::Done(_))) { break; }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!saw_both_running, "dos trabajos a la vez");
    let s = wait_until(&q, |s| s.iter().all(|s| matches!(s, Status::Done(_))));
    assert!(s.iter().all(|s| matches!(s, Status::Done(p) if p.exists())), "{s:?}");
}

#[test]
fn same_video_twice_is_ignored() {
    let q = Queue::new();
    let c = clip("dup.mp4", 1);
    assert!(q.add(job(&c)).is_some());
    assert!(q.add(job(&c)).is_none());
    assert_eq!(q.snapshot().len(), 1);
    q.cancel_all();
}

#[test]
fn cancel_waiting_and_running() {
    let q = Queue::new();
    let a = q.add(job(&clip("c1.mp4", 6))).unwrap();
    let b = q.add(job(&clip("c2.mp4", 1))).unwrap();
    wait_until(&q, |s| matches!(s[0], Status::Running));
    q.cancel(b);
    q.cancel(a);
    let s = wait_until(&q, |s| s.iter().all(|s| matches!(s, Status::Cancelled)));
    assert!(s.iter().all(|s| matches!(s, Status::Cancelled)), "{s:?}");
}
