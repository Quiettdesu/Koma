//! Pool mínimo de hilos de trabajo para operaciones bloqueantes (HTTP, disco).
//!
//! Los trabajos se ejecutan fuera del hilo de UI. Cada trabajo debe enviar su
//! resultado por un canal `mpsc` y despertar a egui con `Context::request_repaint`.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

type Job = Box<dyn FnOnce() + Send + 'static>;

/// Pool de hilos con cola compartida, sin dependencias externas.
pub struct BgPool {
    sender: Sender<Job>,
}

impl BgPool {
    /// Crea un pool con `threads` hilos trabajadores (mínimo uno).
    pub fn new(threads: usize, name: &str) -> Self {
        let (sender, receiver) = mpsc::channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));

        for index in 0..threads.max(1) {
            let receiver = Arc::clone(&receiver);
            let thread_name = format!("koma-{name}-{index}");
            let _ = thread::Builder::new().name(thread_name).spawn(move || {
                loop {
                    let job = {
                        let Ok(queue) = receiver.lock() else {
                            break;
                        };
                        match queue.recv() {
                            Ok(job) => job,
                            Err(_) => break,
                        }
                    };
                    job();
                }
            });
        }

        Self { sender }
    }

    /// Encola un trabajo. Si el pool ya fue destruido, se ignora.
    pub fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.sender.send(Box::new(job));
    }
}
