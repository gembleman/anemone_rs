use windows::{Win32::Graphics::DirectWrite::*, core::*};

use super::MeasureSlot;
use super::{cache::MeasureKeyRef, renderer::D2DRenderer, style::TextRenderStyle};

impl D2DRenderer {
    pub fn measure_text_height(
        &mut self,
        slot: MeasureSlot,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
    ) -> Result<f32> {
        let key_ref = MeasureKeyRef::from_style(text, style, max_width);
        if let Some(height) = self.measure_cache.get(slot, &key_ref) {
            return Ok(height);
        }
        let layout =
            self.get_or_create_layout(slot, text, style, max_width, super::MEASURE_MAX_HEIGHT)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            layout.GetMetrics(&mut metrics)?;
        }
        let height = metrics.height.max(style.font_size.max(1) as f32);
        self.measure_cache.insert(slot, key_ref.to_owned(), height);
        Ok(height)
    }
}
