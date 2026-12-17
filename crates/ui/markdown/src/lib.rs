#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod code;
mod copy;
mod diagram;
mod image_reference;
mod inline;
mod link;
mod math;
pub use inline::EmbedResolver;
pub use view::{PlainSource, embedded_scene, plain_embedded_scene};
mod parse;
mod raster;
mod selection;
mod view;

pub use copy::{COPY_SPACE, copy_button, plain_copy_button};
pub use image_reference::{ImageReference, ResolvedImage, resolved_image_scene};
#[cfg(feature = "brp")]
pub use link::LinkPreview;
pub use parse::top_level_paragraphs;
pub use selection::selectable;
#[cfg(feature = "brp")]
pub use selection::selected_text;
pub(crate) use view::INK;
pub use view::{SingleParagraph, artifact_scene, message_ink, scene, scene_range};

pub fn install(app: &mut bevy::prelude::App) {
    link::install(app);
    selection::install(app);
    inline::install(app);
    diagram::install(app);
}
