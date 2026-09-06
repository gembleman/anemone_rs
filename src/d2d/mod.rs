mod cache;
mod color;
mod composition;
mod outline_text_renderer;
mod renderer;
mod style;
mod text;
mod text_bitmap;
mod text_hit_test;
mod text_measure;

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

pub(crate) const MEASURE_MAX_HEIGHT: f32 = 1_000_000.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MeasureSlot {
    Name = 0,
    Original = 1,
    Translation = 2,
    Notice = 3,
}

impl MeasureSlot {
    pub(crate) const COUNT: usize = 4;

    pub(crate) const ALL: [MeasureSlot; Self::COUNT] =
        [Self::Name, Self::Original, Self::Translation, Self::Notice];
}

const _: () = {
    let mut index = 0;
    while index < MeasureSlot::COUNT {
        assert!(MeasureSlot::ALL[index] as usize == index);
        index += 1;
    }
    const fn _exhaustive(slot: MeasureSlot) {
        match slot {
            MeasureSlot::Name
            | MeasureSlot::Original
            | MeasureSlot::Translation
            | MeasureSlot::Notice => {}
        }
    }
};
