use crate::{ConnectionEvent, SubmitError};
use agentelier_agent::worker::{Worker, WorkerCommand};
use std::{
    fmt, io,
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

#[cfg(test)]
mod tests;

pub struct WakeFailed;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryError {
    ResultsClosed,
    WakeFailed,
}

impl fmt::Display for DeliveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ResultsClosed => "Agent 结果队列已关闭",
            Self::WakeFailed => "无法唤醒应用读取 Agent 结果",
        })
    }
}

impl std::error::Error for DeliveryError {}

#[derive(Default)]
struct Delivery {
    closing: bool,
    error: Option<DeliveryError>,
}

pub struct Connection {
    worker: Option<Worker>,
    results: Mutex<mpsc::Receiver<ConnectionEvent>>,
    delivery: Arc<Mutex<Delivery>>,
    next_operation: AtomicU64,
}

impl Connection {
    pub fn start(
        wake: impl Fn() -> Result<(), WakeFailed> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let delivery = Arc::new(Mutex::new(Delivery::default()));
        let (sender, results) = mpsc::channel();
        let thread_delivery = Arc::clone(&delivery);
        let worker = Worker::spawn(move |event| {
            let mut delivery = lock(&thread_delivery);
            if sender.send(event).is_err() {
                delivery.error = Some(DeliveryError::ResultsClosed);
            } else if !delivery.closing && wake().is_err() {
                delivery.error = Some(DeliveryError::WakeFailed);
            }
        })?;
        Ok(Self {
            worker: Some(worker),
            results: Mutex::new(results),
            delivery,
            next_operation: AtomicU64::new(1),
        })
    }

    pub fn restore(&self, directory: Option<PathBuf>) -> Result<(), SubmitError> {
        self.worker().submit(WorkerCommand::Restore(directory))
    }

    pub fn login(&self, directory: PathBuf) -> Result<u64, SubmitError> {
        let operation_id = self
            .next_operation
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .unwrap_or_else(|_| panic!("Bridge operation identifiers exhausted"));
        self.worker().submit(WorkerCommand::Login {
            operation_id,
            directory,
        })?;
        Ok(operation_id)
    }

    pub fn cancel_login(&self, operation_id: u64) -> bool {
        self.worker().cancel_login(operation_id)
    }

    pub fn try_receive(&self) -> Result<Option<ConnectionEvent>, DeliveryError> {
        let result = lock(&self.results).try_recv();
        match result {
            Ok(event) => Ok(Some(event)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) if lock(&self.delivery).closing => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(DeliveryError::ResultsClosed),
        }
    }

    pub fn take_delivery_error(&self) -> Option<DeliveryError> {
        lock(&self.delivery).error.take()
    }

    pub fn begin_close(&self) {
        let mut delivery = lock(&self.delivery);
        self.worker().begin_close();
        delivery.closing = true;
    }

    pub fn is_finished(&self) -> bool {
        self.worker().is_finished()
    }

    pub fn join(mut self) {
        self.close_and_join();
    }

    fn close_and_join(&mut self) {
        if self.worker.is_some() {
            self.begin_close();
            let worker = self
                .worker
                .take()
                .unwrap_or_else(|| panic!("Bridge lost its worker"));
            worker.join();
        }
    }

    fn worker(&self) -> &Worker {
        self.worker
            .as_ref()
            .unwrap_or_else(|| panic!("Bridge worker was already joined"))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.close_and_join();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|_| panic!("Bridge connection lock was poisoned"))
}
