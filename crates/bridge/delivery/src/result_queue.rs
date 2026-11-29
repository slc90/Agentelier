use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard, mpsc},
};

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

pub struct ResultQueue<T> {
    receiver: Mutex<mpsc::Receiver<T>>,
    delivery: Arc<Mutex<Delivery>>,
}

impl<T: Send + 'static> ResultQueue<T> {
    pub fn channel(
        wake: impl Fn() -> Result<(), WakeFailed> + Send + Sync + 'static,
    ) -> (Self, impl Fn(T) + Send + Sync + 'static) {
        let (sender, receiver) = mpsc::channel();
        let delivery = Arc::new(Mutex::new(Delivery::default()));
        let thread_delivery = Arc::clone(&delivery);
        let deliver = move |event| {
            let mut delivery = lock(&thread_delivery);
            if sender.send(event).is_err() {
                delivery.error = Some(DeliveryError::ResultsClosed);
            } else if !delivery.closing && wake().is_err() {
                delivery.error = Some(DeliveryError::WakeFailed);
            }
        };
        (
            Self {
                receiver: Mutex::new(receiver),
                delivery,
            },
            deliver,
        )
    }

    pub fn try_receive(&self) -> Result<Option<T>, DeliveryError> {
        let result = lock(&self.receiver).try_recv();
        match result {
            Ok(event) => Ok(Some(event)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) if lock(&self.delivery).closing => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(DeliveryError::ResultsClosed),
        }
    }

    pub fn take_error(&self) -> Option<DeliveryError> {
        lock(&self.delivery).error.take()
    }

    pub fn begin_close(&self, stop_worker: impl FnOnce()) {
        // Hold the lock across the stop request so no result can wake the UI during shutdown.
        let mut delivery = lock(&self.delivery);
        stop_worker();
        delivery.closing = true;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|_| panic!("Bridge delivery lock was poisoned"))
}
