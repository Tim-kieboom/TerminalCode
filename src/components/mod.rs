#[cfg(test)]
mod tests;

pub mod completion_box;
pub mod debug;
pub mod editor;
pub mod errors;
pub mod explorer;
pub mod hover_box;
pub(crate) mod list_cursor;
pub mod menu_bar;
pub mod notifications;
pub mod popups;
mod render;
pub mod scroll_text;
pub mod signature_box;
pub mod status_view;
pub mod terminal;
pub(crate) mod text;
pub(crate) mod text_field;
pub mod workspace;
pub(crate) use render::plugin_popup_area;
pub use render::prepare_and_render;
