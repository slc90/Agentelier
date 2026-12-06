#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod code;
mod link;
mod math;
mod parse;
mod raster;
mod selection;
mod view;

pub use selection::install;
#[cfg(feature = "brp")]
pub use selection::selected_text;
pub use view::scene;
