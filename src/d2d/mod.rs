mod cache;
mod color;
mod composition;
mod outline_text_renderer;
mod renderer;
mod style;
mod text;

pub use composition::{CompositionRenderer, WaitOutcome};
pub use renderer::D2DRenderer;
pub(crate) use style::TextRenderStyle;

#[derive(Clone, Copy)]
pub struct TextBox {
    pub x: f32,
    pub y: f32,
    pub max_width: f32,
    pub max_height: f32,
}
