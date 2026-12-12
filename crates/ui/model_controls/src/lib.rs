#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod channel;
mod fast;
mod load_error;
mod picker;
mod readout;
mod row;
pub use channel::ChatChannelChanged;
pub use row::{ModelControls, ModelControlsPlugin, ModelSelectionChanged, model_controls};
