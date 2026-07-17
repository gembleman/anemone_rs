mod cache;
mod color;
mod outline_text_renderer;
mod renderer;
mod text;

pub use renderer::D2DRenderer;

#[derive(Clone, Copy)]
pub struct TextBox {
    pub x: f32,
    pub y: f32,
    pub max_width: f32,
    pub max_height: f32,
}
