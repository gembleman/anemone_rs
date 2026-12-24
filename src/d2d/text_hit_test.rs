use windows::{
    Win32::{
        Foundation::{E_UNEXPECTED, RECT},
        Graphics::DirectWrite::*,
    },
    core::*,
};

use super::MeasureSlot;
use super::{
    TextBox,
    cache::{HitTestCache, HitTestKeyRef},
    renderer::D2DRenderer,
    style::TextRenderStyle,
};

impl TextRenderStyle {
    pub(crate) fn hit_inflate(&self) -> f32 {
        let shadow = if self.shadow_enabled {
            self.shadow_offset_x
                .saturating_abs()
                .saturating_add(self.shadow_offset_y.saturating_abs())
        } else {
            0
        };
        let glyph_overhang = if matches!(self.font_style, 2 | 3) {
            self.font_size / 2
        } else {
            self.font_size / 4
        };
        self.outline1_size
            .saturating_add(self.outline2_size)
            .saturating_add(shadow)
            .saturating_add(glyph_overhang)
            .saturating_add(1) as f32
    }
}

impl D2DRenderer {
    pub fn compute_text_line_rects(
        &mut self,
        slot: MeasureSlot,
        text: &str,
        style: &TextRenderStyle,
        bbox: TextBox,
        inflate: f32,
    ) -> Result<&[RECT]> {
        if text.is_empty() {
            self.hit_test_cache[slot as usize] = None;
            return Ok(&[]);
        }

        let TextBox {
            x: origin_x,
            y: origin_y,
            max_width,
            max_height: _,
        } = bbox;
        let key_ref = HitTestKeyRef::from_style(
            text,
            style,
            origin_x,
            origin_y,
            max_width,
            super::MEASURE_MAX_HEIGHT,
            inflate,
        );
        if self.hit_test_cache[slot as usize]
            .as_ref()
            .is_some_and(|cache| key_ref.matches(&cache.key))
        {
            let Some(cache) = self.hit_test_cache[slot as usize].as_ref() else {
                return Err(Error::new(
                    E_UNEXPECTED,
                    "hit-test cache missing after match check",
                ));
            };
            return Ok(&cache.rects);
        }

        let layout =
            self.get_or_create_layout(slot, text, style, max_width, super::MEASURE_MAX_HEIGHT)?;
        let text_len: u32 = text.encode_utf16().count() as u32;

        let metrics: Vec<DWRITE_HIT_TEST_METRICS> = unsafe {
            let mut needed: u32 = 0;
            let probe = layout.HitTestTextRange(0, text_len, 0.0, 0.0, None, &mut needed);
            if needed == 0 {
                return match probe {
                    Ok(()) => {
                        self.hit_test_cache[slot as usize] = None;
                        Ok(&[])
                    }
                    Err(e) => Err(e),
                };
            }
            let mut buf: Vec<DWRITE_HIT_TEST_METRICS> =
                vec![DWRITE_HIT_TEST_METRICS::default(); needed as usize];
            let mut actual: u32 = 0;
            layout.HitTestTextRange(0, text_len, 0.0, 0.0, Some(&mut buf), &mut actual)?;
            buf.truncate(actual as usize);
            buf
        };

        let inflate_i = inflate.ceil() as i32;
        let rects: Vec<RECT> = metrics
            .into_iter()
            .map(|m| {
                let left = (origin_x + m.left).floor() as i32 - inflate_i;
                let top = (origin_y + m.top).floor() as i32 - inflate_i;
                let right = (origin_x + m.left + m.width).ceil() as i32 + inflate_i;
                let bottom = (origin_y + m.top + m.height).ceil() as i32 + inflate_i;
                RECT {
                    left,
                    top,
                    right,
                    bottom,
                }
            })
            .collect();
        let Some(cached_layout) = self.text_cache[slot as usize].as_ref() else {
            return Err(Error::new(
                E_UNEXPECTED,
                "layout cache not populated by get_or_create_layout",
            ));
        };
        let key = key_ref.to_owned_reusing_layout(&cached_layout.key);
        self.hit_test_cache[slot as usize] = Some(HitTestCache { key, rects });
        let Some(cache) = self.hit_test_cache[slot as usize].as_ref() else {
            return Err(Error::new(
                E_UNEXPECTED,
                "hit-test cache missing after insert",
            ));
        };
        Ok(&cache.rects)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/d2d/text_hit_test.rs"]
mod tests;
