#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod microphone;
pub mod voice;

pub use microphone::{Microphone, MicrophoneEvent, MicrophoneMode};
