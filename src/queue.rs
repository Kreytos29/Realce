//! Cola de trabajos: de UNO EN UNO (varios a la vez saturaban y calentaban la gráfica), sin duplicados.

use crate::pipeline::{run_job, Job, Progress};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Waiting,
    Running,
    Done(PathBuf),
    Failed(String),
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: u64,
    pub job: Job,
    pub status: Status,
    pub progress: Progress,
    cancel: Arc<AtomicBool>,
}

struct Inner {
    items: Mutex<Vec<Item>>,
    wake: Condvar,
    next_id: Mutex<u64>,
}

#[derive(Clone)]
pub struct Queue {
    inner: Arc<Inner>,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub fn new() -> Queue {
        let inner = Arc::new(Inner { items: Mutex::new(Vec::new()), wake: Condvar::new(), next_id: Mutex::new(1) });
        let worker = inner.clone();
        std::thread::spawn(move || worker_loop(worker));
        Queue { inner }
    }

    /// Añade un trabajo; None si ese mismo vídeo con el mismo tipo ya está en cola o procesándose.
    pub fn add(&self, job: Job) -> Option<u64> {
        let mut items = self.inner.items.lock().unwrap();
        let duplicate = items.iter().any(|i| i.job.input == job.input && i.job.kind == job.kind
            && matches!(i.status, Status::Waiting | Status::Running));
        if duplicate {
            return None;
        }
        let mut next = self.inner.next_id.lock().unwrap();
        let id = *next;
        *next += 1;
        items.push(Item { id, job, status: Status::Waiting, progress: Progress::default(),
                          cancel: Arc::new(AtomicBool::new(false)) });
        self.inner.wake.notify_all();
        Some(id)
    }

    pub fn snapshot(&self) -> Vec<Item> {
        self.inner.items.lock().unwrap().clone()
    }

    pub fn cancel(&self, id: u64) {
        let mut items = self.inner.items.lock().unwrap();
        if let Some(item) = items.iter_mut().find(|i| i.id == id) {
            item.cancel.store(true, Ordering::SeqCst);
            if item.status == Status::Waiting {
                item.status = Status::Cancelled;
            }
        }
    }

    pub fn cancel_all(&self) {
        let ids: Vec<u64> = self.snapshot().iter().map(|i| i.id).collect();
        for id in ids {
            self.cancel(id);
        }
    }

    /// Quita de la lista los terminados, fallidos y cancelados.
    pub fn clear_finished(&self) {
        self.inner.items.lock().unwrap().retain(|i| matches!(i.status, Status::Waiting | Status::Running));
    }

    pub fn busy(&self) -> bool {
        self.snapshot().iter().any(|i| matches!(i.status, Status::Waiting | Status::Running))
    }
}

fn worker_loop(inner: Arc<Inner>) {
    loop {
        let (id, job, cancel) = {
            let mut items = inner.items.lock().unwrap();
            loop {
                if let Some(item) = items.iter_mut().find(|i| i.status == Status::Waiting) {
                    item.status = Status::Running;
                    break (item.id, item.job.clone(), item.cancel.clone());
                }
                items = inner.wake.wait(items).unwrap();
            }
        };
        let progress_inner = inner.clone();
        let report = move |p: Progress| {
            if let Some(item) = progress_inner.items.lock().unwrap().iter_mut().find(|i| i.id == id) {
                item.progress = p;
            }
        };
        let result = run_job(&job, &cancel, &report);
        let mut items = inner.items.lock().unwrap();
        if let Some(item) = items.iter_mut().find(|i| i.id == id) {
            item.status = match result {
                _ if cancel.load(Ordering::SeqCst) => Status::Cancelled,
                Ok(path) => {
                    item.progress.percent = 100.0;
                    Status::Done(path)
                }
                Err(e) => Status::Failed(e),
            };
        }
    }
}
