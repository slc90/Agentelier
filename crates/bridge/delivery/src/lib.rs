#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

// Share the Rust standard library with the other development DLLs.
#[cfg(feature = "dev")]
use bevy_dylib as _;

mod result_queue;

pub use result_queue::{DeliveryError, ResultQueue, WakeFailed};
