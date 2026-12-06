#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod code;
mod link;
mod parse;
mod view;

pub use view::scene;
