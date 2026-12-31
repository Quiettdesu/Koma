//! Pool mínimo de hilos de trabajo para operaciones bloqueantes (HTTP, disco).
//!
//! Los trabajos se ejecutan fuera del hilo de UI. Cada trabajo debe enviar su
//! resultado por un canal `mpsc` y despertar a egui con `Context::request_repaint`.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Once};
use std::thread;

type Job = Box<dyn FnOnce() + Send + 'static>;

/// Pool de hilos con cola compartida, sin dependencias externas. Los hilos se
/// crean con el primer trabajo y viven hasta que se destruye el pool.
pub struct BgPool {
    sender: Sender<Job>,
    receiver: Arc<Mutex<Receiver<Job>>>,
    start: Once,
    threads: usize,
    name: &'static str,
}

impl BgPool {
    /// Crea un pool con `threads` hilos trabajadores (mínimo uno).
    pub fn new(threads: usize, name: &'static str) -> Self {
        let (sender, receiver) = mpsc::channel::<Job>();
        Self {
            sender,
            receiver: Arc::new(Mutex::new(receiver)),
            start: Once::new(),
            threads: threads.max(1),
            name,
        }
    }

    fn start(&self) {
        for index in 0..self.threads {
            let receiver = Arc::clone(&self.receiver);
            let thread_name = format!("koma-{}-{index}", self.name);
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
    }

    /// Encola un trabajo. Si el pool ya fue destruido, se ignora.
    pub fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        self.start.call_once(|| self.start());
        let _ = self.sender.send(Box::new(job));
    }
}
