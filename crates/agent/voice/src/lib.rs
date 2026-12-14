#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod inference;
#[expect(
    unsafe_code,
    reason = "The versioned Windows DLL boundary requires native callbacks"
)]
mod native;

pub use inference::{Job, Packet, run, submit};
