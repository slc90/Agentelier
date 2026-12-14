#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod files;

pub use files::{now, read_record, temporary_record, temporary_write};
