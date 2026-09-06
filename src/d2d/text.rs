use windows::{
    Win32::{
        Foundation::E_UNEXPECTED,
        Graphics::Direct2D::{Common::*, *},
    },
    core::*,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::MeasureSlot;
use super::{
    TextBox,
    cache::{EffectiveOutlineStyle, OutlineBitmapKeyRef},
    renderer::D2DRenderer,
    style::TextRenderStyle,
};

impl D2DRenderer {
    pub fn draw_text(
        &mut self,
        target: &ID2D1RenderTarget,
        slot: MeasureSlot,
        text: &str,
        bbox: TextBox,
        style: &TextRenderStyle,
    ) -> Result<()> {
        let TextBox {
            x,
            y,
            max_width,
            max_height,
        } = bbox;
        let effects = EffectiveOutlineStyle::from_style(style);
        let has_shadow = effects.has_shadow;
        let has_outline = effects.outline_total > 0;

        if !has_outline && !has_shadow {
            let text_layout =
                self.get_or_create_layout(slot, text, style, max_width, super::MEASURE_MAX_HEIGHT)?;
            unsafe {
                let text_brush = self.get_or_create_brush(target, style.color)?;
                target.DrawTextLayout(
                    Vector2::new(x, y),
                    &text_layout,
                    &text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }
            return Ok(());
        }

        let key_ref = OutlineBitmapKeyRef::from_style(text, style, max_width, max_height);

        if self.miss_tracker.is_overloaded(slot) {
            self.outline_bitmap[slot as usize] = None;
            let hit = self
                .miss_tracker
                .last_key(slot)
                .is_some_and(|k| key_ref.matches(k));
            self.miss_tracker.record(slot, !hit);
            let result = self.draw_text_direct(target, slot, text, bbox, style);
            if !hit
                && result.is_ok()
                && let Some(layout) = self.text_cache[slot as usize].as_ref()
            {
                self.miss_tracker
                    .set_last_key(slot, Some(key_ref.to_owned_reusing_layout(&layout.key)));
            }
            return result;
        }

        let (hit, text_layout) =
            match self.ensure_outline_bitmap(slot, target, &key_ref, text, style, max_width) {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    tracing::warn!(
                        "outline bitmap build failed ({error}); falling back to direct rendering"
                    );
                    self.outline_bitmap[slot as usize] = None;
                    self.miss_tracker.record(slot, true);
                    let result = self.draw_text_direct(target, slot, text, bbox, style);
                    if result.is_ok()
                        && let Some(layout) = self.text_cache[slot as usize].as_ref()
                    {
                        self.miss_tracker
                            .set_last_key(slot, Some(key_ref.to_owned_reusing_layout(&layout.key)));
                    }
                    return result;
                }
            };
        self.miss_tracker.record(slot, !hit);
        let need_update_last = self
            .miss_tracker
            .last_key(slot)
            .is_none_or(|k| !key_ref.matches(k));
        if need_update_last {
            self.miss_tracker.set_last_key(
                slot,
                self.outline_bitmap[slot as usize]
                    .as_ref()
                    .map(|bitmap| bitmap.key.clone()),
            );
        }

        unsafe {
            if let Some(bm) = &self.outline_bitmap[slot as usize] {
                let dest_left = x - bm.pad_left;
                let dest_top = y - bm.pad_top;
                let dest = D2D_RECT_F {
                    left: dest_left,
                    top: dest_top,
                    right: dest_left + bm.width,
                    bottom: dest_top + bm.height,
                };
                target.DrawBitmap(
                    &bm.bitmap,
                    Some(&dest),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }

            let text_brush = self.get_or_create_brush(target, style.color)?;
            target.DrawTextLayout(
                Vector2::new(x, y),
                &text_layout,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }

        Ok(())
    }

    fn draw_text_direct(
        &mut self,
        target: &ID2D1RenderTarget,
        slot: MeasureSlot,
        text: &str,
        bbox: TextBox,
        style: &TextRenderStyle,
    ) -> Result<()> {
        let TextBox {
            x,
            y,
            max_width,
            max_height: _,
        } = bbox;
        let effects = EffectiveOutlineStyle::from_style(style);
        let outline_total = effects.outline_total;
        let has_shadow = effects.has_shadow;

        let _ = self.get_or_create_outline_geometry(
            slot,
            text,
            style,
            max_width,
            super::MEASURE_MAX_HEIGHT,
        )?;
        let Some(cached) = self.text_cache[slot as usize].as_ref() else {
            return Err(Error::new(
                E_UNEXPECTED,
                "layout cache not populated by get_or_create_outline_geometry",
            ));
        };
        let text_layout = cached.layout.clone();

        unsafe {
            if has_shadow {
                let sx = x + effects.shadow_offset_x as f32;
                let sy = y + effects.shadow_offset_y as f32;
                let shadow_brush = self.get_or_create_brush(target, effects.shadow_color)?;
                if outline_total > 0 {
                    self.stroke_fill_outline_at(slot, target, sx, sy, outline_total, &shadow_brush);
                }
                target.DrawTextLayout(
                    Vector2::new(sx, sy),
                    &text_layout,
                    &shadow_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            if effects.outline2_size > 0 && outline_total > 0 {
                let brush = self.get_or_create_brush(target, effects.outline2_color)?;
                self.stroke_fill_outline_at(slot, target, x, y, outline_total, &brush);
            }

            if effects.outline1_size > 0 {
                let brush = self.get_or_create_brush(target, effects.outline1_color)?;
                self.stroke_fill_outline_at(slot, target, x, y, effects.outline1_size, &brush);
            }

            let text_brush = self.get_or_create_brush(target, style.color)?;
            target.DrawTextLayout(
                Vector2::new(x, y),
                &text_layout,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }

        Ok(())
    }

    fn stroke_fill_outline_at(
        &mut self,
        slot: MeasureSlot,
        target: &ID2D1RenderTarget,
        x: f32,
        y: f32,
        thickness: i32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let Some(geometry) = self.text_cache[slot as usize]
            .as_ref()
            .and_then(|c| c.outline.as_ref())
            .cloned()
        else {
            debug_assert!(
                false,
                "stroke_fill_outline_at: outline geometry missing — \
                 caller must call get_or_create_outline_geometry first"
            );
            return;
        };
        unsafe {
            target.SetTransform(&Matrix3x2::translation(x, y));
            target.DrawGeometry(
                &geometry,
                brush,
                thickness as f32 * 2.0,
                self.stroke_style.as_ref(),
            );
            target.FillGeometry(&geometry, brush, None);
            target.SetTransform(&Matrix3x2::identity());
        }
    }
}
