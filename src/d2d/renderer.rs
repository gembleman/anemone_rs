use std::collections::HashMap;

use windows::{
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
    core::*,
};
use windows_numerics::Matrix3x2;

use super::{
    MeasureSlot, cache::*,
    color::{argb_to_color_f, font_style_to_dwrite, text_align_to_dwrite},
    outline_text_renderer::OutlineTextRenderer,
    style::TextRenderStyle,
};

pub struct D2DRenderer {
    pub(super) d2d_factory: ID2D1Factory1,
    pub(super) dwrite_factory: IDWriteFactory,
    pub(super) brush_cache: HashMap<u32, ID2D1SolidColorBrush>,
    pub(super) stroke_style: Option<ID2D1StrokeStyle>,
    pub(super) text_cache: [Option<TextLayoutCache>; MeasureSlot::COUNT],
    pub(super) outline_bitmap: [Option<OutlineBitmap>; MeasureSlot::COUNT],
    pub(super) hit_test_cache: [Option<HitTestCache>; MeasureSlot::COUNT],
    unused_frames: [u8; MeasureSlot::COUNT],
    pub(super) miss_tracker: MissTracker,
    pub(super) measure_cache: MeasureCache,
}

impl D2DRenderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let parent_factory: &ID2D1Factory = &d2d_factory;
            let stroke_style = parent_factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 1.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;

            Ok(Self {
                d2d_factory,
                dwrite_factory,
                brush_cache: HashMap::new(),
                stroke_style: Some(stroke_style),
                text_cache: [const { None }; MeasureSlot::COUNT],
                measure_cache: MeasureCache::new(),
                outline_bitmap: [const { None }; MeasureSlot::COUNT],
                hit_test_cache: [const { None }; MeasureSlot::COUNT],
                unused_frames: [0; MeasureSlot::COUNT],
                miss_tracker: MissTracker::new(),
            })
        }
    }

    pub fn factory(&self) -> &ID2D1Factory1 {
        &self.d2d_factory
    }

    pub(super) fn get_or_create_brush(
        &mut self,
        target: &ID2D1RenderTarget,
        color: u32,
    ) -> Result<ID2D1SolidColorBrush> {
        if let Some(brush) = self.brush_cache.get(&color) {
            return Ok(brush.clone());
        }
        let brush = unsafe {
            target.CreateSolidColorBrush(
                &argb_to_color_f(color),
                Some(&D2D1_BRUSH_PROPERTIES {
                    opacity: 1.0,
                    transform: Matrix3x2::identity(),
                }),
            )?
        };
        self.brush_cache.insert(color, brush.clone());
        Ok(brush)
    }

    pub(super) fn get_or_create_layout(
        &mut self,
        slot: MeasureSlot,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Result<IDWriteTextLayout> {
        let key_ref = LayoutKeyRef::from_style(text, style, max_width, max_height);
        if let Some(c) = &self.text_cache[slot as usize]
            && key_ref.matches(&c.key)
        {
            return Ok(c.layout.clone());
        }
        let layout = self.create_text_layout_uncached(text, style, max_width, max_height)?;
        self.text_cache[slot as usize] = Some(TextLayoutCache {
            key: key_ref.to_owned(),
            layout: layout.clone(),
            outline: None,
        });
        Ok(layout)
    }

    pub(super) fn get_or_create_outline_geometry(
        &mut self,
        slot: MeasureSlot,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Result<ID2D1PathGeometry> {
        let _ = self.get_or_create_layout(slot, text, style, max_width, max_height)?;

        if let Some(c) = &self.text_cache[slot as usize]
            && let Some(g) = &c.outline
        {
            return Ok(g.clone());
        }

        let path_geometry: ID2D1PathGeometry = unsafe {
            let geom: ID2D1PathGeometry = self.d2d_factory.CreatePathGeometry()?.into();
            let sink = geom.Open()?;
            let renderer: IDWriteTextRenderer =
                OutlineTextRenderer::new(self.d2d_factory.clone(), sink.clone()).into();
            let layout = self
                .text_cache[slot as usize]
                .as_ref()
                .expect("text_cache populated by get_or_create_layout")
                .layout
                .clone();
            layout.Draw(None, &renderer, 0.0, 0.0)?;
            sink.Close()?;
            geom
        };

        if let Some(c) = self.text_cache[slot as usize].as_mut() {
            c.outline = Some(path_geometry.clone());
        }
        Ok(path_geometry)
    }

    pub(super) fn create_text_layout_uncached(
        &self,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Result<IDWriteTextLayout> {
        debug_assert!(style.font_size > 0, "font_size must be positive");
        debug_assert!(
            style.outline1_size >= 0,
            "outline1_size must be non-negative"
        );
        debug_assert!(
            style.outline2_size >= 0,
            "outline2_size must be non-negative"
        );
        debug_assert!(max_width.is_finite() && max_width > 0.0);
        debug_assert!(max_height.is_finite() && max_height > 0.0);
        unsafe {
            let (font_weight, font_style_dw) = font_style_to_dwrite(style.font_style);
            let font_face: &str = style.font_face.as_ref();

            let text_format = self.dwrite_factory.CreateTextFormat(
                &HSTRING::from(font_face),
                None,
                font_weight,
                font_style_dw,
                DWRITE_FONT_STRETCH_NORMAL,
                style.font_size as f32,
                w!(""),
            )?;
            text_format.SetTextAlignment(text_align_to_dwrite(style.text_align))?;

            let text_wide: Vec<u16> = text.encode_utf16().collect();
            self.dwrite_factory
                .CreateTextLayout(&text_wide, &text_format, max_width, max_height)
        }
    }

    pub fn invalidate_device_caches(&mut self) {
        self.brush_cache.clear();
        self.text_cache = [const { None }; MeasureSlot::COUNT];
        self.measure_cache = MeasureCache::new();
        self.outline_bitmap = [const { None }; MeasureSlot::COUNT];
        self.hit_test_cache = [const { None }; MeasureSlot::COUNT];
        self.unused_frames = [0; MeasureSlot::COUNT];
        self.miss_tracker = MissTracker::new();
    }

    pub fn prune_unused_slots(&mut self, used: [bool; MeasureSlot::COUNT]) {
        const GRACE: u8 = 16;
        for (slot, is_used) in MeasureSlot::ALL.into_iter().zip(used) {
            if is_used {
                self.unused_frames[slot as usize] = 0;
                continue;
            }
            self.unused_frames[slot as usize] =
                self.unused_frames[slot as usize].saturating_add(1);
            if self.unused_frames[slot as usize] >= GRACE {
                self.outline_bitmap[slot as usize] = None;
                self.text_cache[slot as usize] = None;
                self.hit_test_cache[slot as usize] = None;
                self.miss_tracker.reset(slot);
            }
        }
    }

    pub fn configure_frame(&mut self, target: &ID2D1RenderTarget) {
        unsafe {
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
    }

    pub fn clear(&self, target: &ID2D1RenderTarget, color: u32) {
        unsafe {
            target.Clear(Some(&argb_to_color_f(color)));
        }
    }

    pub fn draw_border(
        &mut self,
        target: &ID2D1RenderTarget,
        width: f32,
        height: f32,
        thickness: i32,
        color: u32,
    ) -> Result<()> {
        let w = width;
        let h = height;
        let t = thickness as f32;

        unsafe {
            let brush = self.get_or_create_brush(target, color)?;

            target.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: t,
                },
                &brush,
            );
            target.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: h - t,
                    right: w,
                    bottom: h,
                },
                &brush,
            );
            target.FillRectangle(
                &D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: t,
                    bottom: h,
                },
                &brush,
            );
            target.FillRectangle(
                &D2D_RECT_F {
                    left: w - t,
                    top: 0.0,
                    right: w,
                    bottom: h,
                },
                &brush,
            );
        }

        Ok(())
    }
}
