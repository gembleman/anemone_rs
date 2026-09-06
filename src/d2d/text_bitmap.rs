use windows::{
    Win32::{
        Foundation::E_UNEXPECTED,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
    },
    core::*,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::MeasureSlot;
use super::{
    cache::{EffectiveOutlineStyle, OutlineBitmap, OutlineBitmapKey, OutlineBitmapKeyRef},
    color::argb_to_color_f,
    renderer::D2DRenderer,
    style::TextRenderStyle,
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct OutlineBitmapBounds {
    width: f32,
    height: f32,
    layout_origin_x: f32,
    layout_origin_y: f32,
}

#[allow(clippy::too_many_arguments)]
fn compute_outline_bitmap_bounds(
    content_width: f32,
    content_height: f32,
    overhang: DWRITE_OVERHANG_METRICS,
    outline_total: f32,
    shadow_dx: f32,
    shadow_dy: f32,
) -> OutlineBitmapBounds {
    let effect_left = outline_total + (-shadow_dx).max(0.0);
    let effect_top = outline_total + (-shadow_dy).max(0.0);
    let effect_right = outline_total + shadow_dx.max(0.0);
    let effect_bottom = outline_total + shadow_dy.max(0.0);
    let overhang_left = overhang.left.max(0.0);
    let overhang_top = overhang.top.max(0.0);
    let overhang_right = overhang.right.max(0.0);
    let overhang_bottom = overhang.bottom.max(0.0);
    let layout_origin_x = effect_left + overhang_left;
    let layout_origin_y = effect_top + overhang_top;

    OutlineBitmapBounds {
        width: (layout_origin_x + content_width.max(0.0) + overhang_right + effect_right)
            .ceil()
            .max(1.0),
        height: (layout_origin_y + content_height.max(0.0) + overhang_bottom + effect_bottom)
            .ceil()
            .max(1.0),
        layout_origin_x,
        layout_origin_y,
    }
}

struct BitmapLayerContext<'a> {
    slot: MeasureSlot,
    text: &'a str,
    style: &'a TextRenderStyle,
    max_width: f32,
    layout: &'a IDWriteTextLayout,
    effects: EffectiveOutlineStyle,
    origin_x: f32,
    origin_y: f32,
}

impl D2DRenderer {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ensure_outline_bitmap(
        &mut self,
        slot: MeasureSlot,
        target: &ID2D1RenderTarget,
        key_ref: &OutlineBitmapKeyRef<'_>,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
    ) -> Result<(bool, IDWriteTextLayout)> {
        if let Some(c) = &self.outline_bitmap[slot as usize]
            && key_ref.matches(&c.key)
        {
            return Ok((true, c.layout.clone()));
        }
        let layout =
            self.get_or_create_layout(slot, text, style, max_width, super::MEASURE_MAX_HEIGHT)?;
        let Some(cached) = self.text_cache[slot as usize].as_ref() else {
            return Err(Error::new(
                E_UNEXPECTED,
                "layout cache not populated by get_or_create_layout",
            ));
        };
        let owned_key = key_ref.to_owned_reusing_layout(&cached.key);
        let bm = self.build_outline_bitmap(slot, target, style, owned_key, &layout)?;
        self.outline_bitmap[slot as usize] = Some(bm);
        Ok((false, layout))
    }

    fn build_outline_bitmap(
        &mut self,
        slot: MeasureSlot,
        target: &ID2D1RenderTarget,
        style: &TextRenderStyle,
        key: OutlineBitmapKey,
        layout: &IDWriteTextLayout,
    ) -> Result<OutlineBitmap> {
        let text = key.text.as_ref();
        let max_width = f32::from_bits(key.max_width_bits);
        let max_height = f32::from_bits(key.max_height_bits);
        let effects = EffectiveOutlineStyle::from_style(style);
        let outline_total = effects.outline_total as f32;
        let shadow_dx = effects.shadow_offset_x as f32;
        let shadow_dy = effects.shadow_offset_y as f32;
        let mut tm = DWRITE_TEXT_METRICS::default();
        let overhang = unsafe {
            layout.GetMetrics(&mut tm)?;
            layout.GetOverhangMetrics()?
        };
        let bounds = compute_outline_bitmap_bounds(
            tm.width.max(tm.layoutWidth + overhang.right),
            tm.height
                .max(tm.layoutHeight + overhang.bottom)
                .min(max_height),
            overhang,
            outline_total,
            shadow_dx,
            shadow_dy,
        );
        let bm_w = bounds.width;
        let bm_h = bounds.height;
        let pad_left = bounds.layout_origin_x;
        let pad_top = bounds.layout_origin_y;

        unsafe {
            let size = D2D_SIZE_F {
                width: bm_w,
                height: bm_h,
            };
            let bm_rt = target.CreateCompatibleRenderTarget(
                Some(&size),
                None,
                None,
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )?;
            let inner_rt: &ID2D1RenderTarget = &bm_rt;

            inner_rt.BeginDraw();
            inner_rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            inner_rt.Clear(Some(&argb_to_color_f(0)));

            let draw_result = self.paint_outline_bitmap_layers(
                inner_rt,
                BitmapLayerContext {
                    slot,
                    text,
                    style,
                    max_width,
                    layout,
                    effects,
                    origin_x: pad_left,
                    origin_y: pad_top,
                },
            );
            let end_result = inner_rt.EndDraw(None, None);
            draw_result?;
            end_result?;

            let bitmap: ID2D1Bitmap = bm_rt.GetBitmap()?;

            Ok(OutlineBitmap {
                key,
                bitmap,
                layout: layout.clone(),
                width: bm_w,
                height: bm_h,
                pad_left,
                pad_top,
            })
        }
    }

    fn paint_outline_bitmap_layers(
        &mut self,
        inner_rt: &ID2D1RenderTarget,
        ctx: BitmapLayerContext<'_>,
    ) -> Result<()> {
        let effects = ctx.effects;
        let outline_total = effects.outline_total as f32;
        let shadow_dx = effects.shadow_offset_x as f32;
        let shadow_dy = effects.shadow_offset_y as f32;

        unsafe {
            if effects.has_shadow {
                let sx = ctx.origin_x + shadow_dx;
                let sy = ctx.origin_y + shadow_dy;
                let shadow_brush =
                    inner_rt.CreateSolidColorBrush(&argb_to_color_f(effects.shadow_color), None)?;

                if outline_total > 0.0 {
                    self.draw_outline_only(
                        ctx.slot,
                        inner_rt,
                        ctx.text,
                        ctx.style,
                        ctx.max_width,
                        super::MEASURE_MAX_HEIGHT,
                        sx,
                        sy,
                        outline_total as i32,
                        &shadow_brush,
                    )?;
                }
                inner_rt.DrawTextLayout(
                    Vector2::new(sx, sy),
                    ctx.layout,
                    &shadow_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            if effects.outline2_size > 0 && outline_total > 0.0 {
                let brush = inner_rt
                    .CreateSolidColorBrush(&argb_to_color_f(effects.outline2_color), None)?;
                self.draw_outline_only(
                    ctx.slot,
                    inner_rt,
                    ctx.text,
                    ctx.style,
                    ctx.max_width,
                    super::MEASURE_MAX_HEIGHT,
                    ctx.origin_x,
                    ctx.origin_y,
                    outline_total as i32,
                    &brush,
                )?;
            }

            if effects.outline1_size > 0 {
                let brush = inner_rt
                    .CreateSolidColorBrush(&argb_to_color_f(effects.outline1_color), None)?;
                self.draw_outline_only(
                    ctx.slot,
                    inner_rt,
                    ctx.text,
                    ctx.style,
                    ctx.max_width,
                    super::MEASURE_MAX_HEIGHT,
                    ctx.origin_x,
                    ctx.origin_y,
                    effects.outline1_size,
                    &brush,
                )?;
            }
            Ok(())
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_outline_only(
        &mut self,
        slot: MeasureSlot,
        target: &ID2D1RenderTarget,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
        x: f32,
        y: f32,
        thickness: i32,
        brush: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        let path_geometry =
            self.get_or_create_outline_geometry(slot, text, style, max_width, max_height)?;
        unsafe {
            target.SetTransform(&Matrix3x2::translation(x, y));
            target.DrawGeometry(
                &path_geometry,
                brush,
                thickness as f32 * 2.0,
                self.stroke_style.as_ref(),
            );
            target.FillGeometry(&path_geometry, brush, None);
            target.SetTransform(&Matrix3x2::identity());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/d2d/text_bitmap.rs"]
mod tests;
