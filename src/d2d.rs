use std::collections::HashMap;
use std::sync::Arc;

use crate::util::to_wide;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
    },
    core::*,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::window::TextRenderStyle;

#[derive(Clone, Copy)]
pub struct TextBox {
    pub x: f32,
    pub y: f32,
    pub max_width: f32,
    pub max_height: f32,
}

#[inline]
fn argb_to_color_f(color: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        a: ((color >> 24) & 0xFF) as f32 / 255.0,
        r: ((color >> 16) & 0xFF) as f32 / 255.0,
        g: ((color >> 8) & 0xFF) as f32 / 255.0,
        b: (color & 0xFF) as f32 / 255.0,
    }
}

#[inline]
fn font_style_to_dwrite(bits: u8) -> (DWRITE_FONT_WEIGHT, DWRITE_FONT_STYLE) {
    let weight = if bits & 1 != 0 {
        DWRITE_FONT_WEIGHT_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    let style = if bits & 2 != 0 {
        DWRITE_FONT_STYLE_ITALIC
    } else {
        DWRITE_FONT_STYLE_NORMAL
    };
    (weight, style)
}

#[windows::core::implement(IDWriteTextRenderer, IDWritePixelSnapping)]
struct OutlineTextRenderer {
    d2d_factory: ID2D1Factory1,
    sink: ID2D1GeometrySink,
}

impl OutlineTextRenderer {
    fn new(d2d_factory: ID2D1Factory1, sink: ID2D1GeometrySink) -> Self {
        Self { d2d_factory, sink }
    }
}

impl IDWritePixelSnapping_Impl for OutlineTextRenderer_Impl {
    fn IsPixelSnappingDisabled(
        &self,
        _clientdrawingcontext: *const std::ffi::c_void,
    ) -> windows::core::Result<BOOL> {
        Ok(FALSE)
    }

    fn GetCurrentTransform(
        &self,
        _clientdrawingcontext: *const std::ffi::c_void,
        transform: *mut DWRITE_MATRIX,
    ) -> windows::core::Result<()> {
        unsafe {
            *transform = DWRITE_MATRIX {
                m11: 1.0,
                m12: 0.0,
                m21: 0.0,
                m22: 1.0,
                dx: 0.0,
                dy: 0.0,
            };
        }
        Ok(())
    }

    fn GetPixelsPerDip(
        &self,
        _clientdrawingcontext: *const std::ffi::c_void,
    ) -> windows::core::Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for OutlineTextRenderer_Impl {
    fn DrawGlyphRun(
        &self,
        _clientdrawingcontext: *const std::ffi::c_void,
        baselineoriginx: f32,
        baselineoriginy: f32,
        _measuringmode: DWRITE_MEASURING_MODE,
        glyphrun: *const DWRITE_GLYPH_RUN,
        _glyphrundescription: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _clientdrawingeffect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> windows::core::Result<()> {
        unsafe {
            let glyph_run = &*glyphrun;

            if let Some(font_face) = &*glyph_run.fontFace {
                let temp_geometry: ID2D1PathGeometry =
                    self.d2d_factory.CreatePathGeometry()?.into();
                let temp_sink = temp_geometry.Open()?;

                font_face.GetGlyphRunOutline(
                    glyph_run.fontEmSize,
                    glyph_run.glyphIndices,
                    Some(glyph_run.glyphAdvances),
                    Some(glyph_run.glyphOffsets),
                    glyph_run.glyphCount,
                    glyph_run.isSideways.into(),
                    glyph_run.bidiLevel & 1 != 0,
                    &temp_sink,
                )?;

                temp_sink.Close()?;

                let transform = Matrix3x2::translation(baselineoriginx, baselineoriginy);
                let transformed: ID2D1TransformedGeometry = self
                    .d2d_factory
                    .CreateTransformedGeometry(&temp_geometry, &transform)?;

                let geometry: ID2D1Geometry = transformed.cast()?;
                geometry.Simplify(
                    D2D1_GEOMETRY_SIMPLIFICATION_OPTION_CUBICS_AND_LINES,
                    None,
                    D2D1_DEFAULT_FLATTENING_TOLERANCE,
                    &self.sink,
                )?;
            }
        }
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _clientdrawingcontext: *const std::ffi::c_void,
        _baselineoriginx: f32,
        _baselineoriginy: f32,
        _underline: *const DWRITE_UNDERLINE,
        _clientdrawingeffect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _clientdrawingcontext: *const std::ffi::c_void,
        _baselineoriginx: f32,
        _baselineoriginy: f32,
        _strikethrough: *const DWRITE_STRIKETHROUGH,
        _clientdrawingeffect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        _clientdrawingcontext: *const std::ffi::c_void,
        _originx: f32,
        _originy: f32,
        _inlineobject: windows::core::Ref<'_, IDWriteInlineObject>,
        _issideways: BOOL,
        _isrighttoleft: BOOL,
        _clientdrawingeffect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Eq, PartialEq, Hash)]
struct TextLayoutKey {
    text: Arc<str>,
    font_face: Arc<str>,
    font_size: i32,
    font_style: u8,
    max_width_bits: u32,
    max_height_bits: u32,
}

struct LayoutKeyRef<'a> {
    text: &'a str,
    font_face: &'a str,
    font_size: i32,
    font_style: u8,
    max_width_bits: u32,
    max_height_bits: u32,
}

impl<'a> LayoutKeyRef<'a> {
    fn from_style(
        text: &'a str,
        style: &'a TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Self {
        Self {
            text,
            font_face: &style.font_face,
            font_size: style.font_size,
            font_style: style.font_style,
            max_width_bits: max_width.to_bits(),
            max_height_bits: max_height.to_bits(),
        }
    }

    fn matches(&self, key: &TextLayoutKey) -> bool {
        self.font_size == key.font_size
            && self.font_style == key.font_style
            && self.max_width_bits == key.max_width_bits
            && self.max_height_bits == key.max_height_bits
            && self.text == &*key.text
            && self.font_face == &*key.font_face
    }

    fn to_owned(&self) -> TextLayoutKey {
        TextLayoutKey {
            text: Arc::from(self.text),
            font_face: Arc::from(self.font_face),
            font_size: self.font_size,
            font_style: self.font_style,
            max_width_bits: self.max_width_bits,
            max_height_bits: self.max_height_bits,
        }
    }
}

struct TextLayoutCache {
    key: TextLayoutKey,
    layout: IDWriteTextLayout,
    outline: Option<ID2D1PathGeometry>,
}

#[derive(Clone, Eq, PartialEq, Hash)]
struct OutlineBitmapKey {
    text: Arc<str>,
    font_face: Arc<str>,
    font_size: i32,
    font_style: u8,
    max_width_bits: u32,
    max_height_bits: u32,
    outline1_size: i32,
    outline1_color: u32,
    outline2_size: i32,
    outline2_color: u32,
    shadow_enabled: bool,
    shadow_color: u32,
    shadow_offset_x: i32,
    shadow_offset_y: i32,
}

struct OutlineBitmapKeyRef<'a> {
    text: &'a str,
    font_face: &'a str,
    font_size: i32,
    font_style: u8,
    max_width_bits: u32,
    max_height_bits: u32,
    outline1_size: i32,
    outline1_color: u32,
    outline2_size: i32,
    outline2_color: u32,
    shadow_enabled: bool,
    shadow_color: u32,
    shadow_offset_x: i32,
    shadow_offset_y: i32,
}

impl<'a> OutlineBitmapKeyRef<'a> {
    fn from_style(
        text: &'a str,
        style: &'a TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Self {
        Self {
            text,
            font_face: &style.font_face,
            font_size: style.font_size,
            font_style: style.font_style,
            max_width_bits: max_width.to_bits(),
            max_height_bits: max_height.to_bits(),
            outline1_size: style.outline1_size,
            outline1_color: style.outline1_color,
            outline2_size: style.outline2_size,
            outline2_color: style.outline2_color,
            shadow_enabled: style.shadow_enabled,
            shadow_color: style.shadow_color,
            shadow_offset_x: style.shadow_offset_x,
            shadow_offset_y: style.shadow_offset_y,
        }
    }

    fn matches(&self, key: &OutlineBitmapKey) -> bool {
        self.font_size == key.font_size
            && self.font_style == key.font_style
            && self.max_width_bits == key.max_width_bits
            && self.max_height_bits == key.max_height_bits
            && self.outline1_size == key.outline1_size
            && self.outline1_color == key.outline1_color
            && self.outline2_size == key.outline2_size
            && self.outline2_color == key.outline2_color
            && self.shadow_enabled == key.shadow_enabled
            && self.shadow_color == key.shadow_color
            && self.shadow_offset_x == key.shadow_offset_x
            && self.shadow_offset_y == key.shadow_offset_y
            && self.text == &*key.text
            && self.font_face == &*key.font_face
    }

    fn to_owned(&self) -> OutlineBitmapKey {
        OutlineBitmapKey {
            text: Arc::from(self.text),
            font_face: Arc::from(self.font_face),
            font_size: self.font_size,
            font_style: self.font_style,
            max_width_bits: self.max_width_bits,
            max_height_bits: self.max_height_bits,
            outline1_size: self.outline1_size,
            outline1_color: self.outline1_color,
            outline2_size: self.outline2_size,
            outline2_color: self.outline2_color,
            shadow_enabled: self.shadow_enabled,
            shadow_color: self.shadow_color,
            shadow_offset_x: self.shadow_offset_x,
            shadow_offset_y: self.shadow_offset_y,
        }
    }
}

struct OutlineBitmap {
    key: OutlineBitmapKey,
    bitmap: ID2D1Bitmap,
    width: f32,
    height: f32,
    pad_left: f32,
    pad_top: f32,
}

struct MissTracker {
    ring: u16,
    filled: u8,
    threshold: u8,
    last_key: Option<OutlineBitmapKey>,
}

impl MissTracker {
    const WINDOW: u8 = 8;
    const DEFAULT_THRESHOLD: u8 = 5;
    const RING_MASK: u16 = (1u16 << Self::WINDOW) - 1;

    fn new() -> Self {
        Self {
            ring: 0,
            filled: 0,
            threshold: Self::resolve_threshold(),
            last_key: None,
        }
    }

    fn resolve_threshold() -> u8 {
        std::env::var("ANEMONE_MISS_THRESHOLD")
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .filter(|&v| (1..=Self::WINDOW).contains(&v))
            .unwrap_or(Self::DEFAULT_THRESHOLD)
    }

    fn record(&mut self, miss: bool) {
        self.ring = ((self.ring << 1) & Self::RING_MASK) | (miss as u16);
        if self.filled < Self::WINDOW {
            self.filled += 1;
        }
    }

    fn is_overloaded(&self) -> bool {
        self.filled >= Self::WINDOW && self.ring.count_ones() as u8 >= self.threshold
    }
}

pub struct D2DRenderer {
    d2d_factory: ID2D1Factory1,
    dwrite_factory: IDWriteFactory,
    brush_cache: HashMap<u32, ID2D1SolidColorBrush>,
    stroke_style: Option<ID2D1StrokeStyle>,
    text_cache: Option<TextLayoutCache>,
    outline_bitmap: Option<OutlineBitmap>,
    miss_tracker: MissTracker,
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
                text_cache: None,
                outline_bitmap: None,
                miss_tracker: MissTracker::new(),
            })
        }
    }

    pub fn factory(&self) -> &ID2D1Factory1 {
        &self.d2d_factory
    }

    fn get_or_create_brush(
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

    fn get_or_create_layout(
        &mut self,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Result<IDWriteTextLayout> {
        let key_ref = LayoutKeyRef::from_style(text, style, max_width, max_height);
        if let Some(c) = &self.text_cache
            && key_ref.matches(&c.key)
        {
            return Ok(c.layout.clone());
        }
        let layout = self.create_text_layout_uncached(text, style, max_width, max_height)?;
        self.text_cache = Some(TextLayoutCache {
            key: key_ref.to_owned(),
            layout: layout.clone(),
            outline: None,
        });
        Ok(layout)
    }

    fn get_or_create_outline_geometry(
        &mut self,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Result<ID2D1PathGeometry> {
        let _ = self.get_or_create_layout(text, style, max_width, max_height)?;

        if let Some(c) = &self.text_cache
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
                .text_cache
                .as_ref()
                .expect("text_cache populated by get_or_create_layout")
                .layout
                .clone();
            layout.Draw(None, &renderer, 0.0, 0.0)?;
            sink.Close()?;
            geom
        };

        if let Some(c) = self.text_cache.as_mut() {
            c.outline = Some(path_geometry.clone());
        }
        Ok(path_geometry)
    }

    fn create_text_layout_uncached(
        &self,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Result<IDWriteTextLayout> {
        unsafe {
            let font_face_wide = to_wide(&style.font_face);
            let (font_weight, font_style_dw) = font_style_to_dwrite(style.font_style);

            let text_format = self.dwrite_factory.CreateTextFormat(
                PCWSTR(font_face_wide.as_ptr()),
                None,
                font_weight,
                font_style_dw,
                DWRITE_FONT_STRETCH_NORMAL,
                style.font_size as f32,
                w!(""),
            )?;

            let text_wide: Vec<u16> = text.encode_utf16().collect();
            self.dwrite_factory
                .CreateTextLayout(&text_wide, &text_format, max_width, max_height)
        }
    }

    pub fn invalidate_device_caches(&mut self) {
        self.brush_cache.clear();
        self.text_cache = None;
        self.outline_bitmap = None;
        self.miss_tracker = MissTracker::new();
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
        width: i32,
        height: i32,
        thickness: i32,
        color: u32,
    ) -> Result<()> {
        let w = width as f32;
        let h = height as f32;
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

    pub fn draw_text(
        &mut self,
        target: &ID2D1RenderTarget,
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
        let outline_total = style.outline1_size + style.outline2_size;
        let has_shadow =
            style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0);
        let has_outline = outline_total > 0;

        if !has_outline && !has_shadow {
            let text_layout = self.get_or_create_layout(text, style, max_width, max_height)?;
            unsafe {
                let text_brush = self.get_or_create_brush(target, style.color)?;
                target.DrawTextLayout(
                    Vector2::new(x, y),
                    &text_layout,
                    &text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            return Ok(());
        }

        let key_ref = OutlineBitmapKeyRef::from_style(text, style, max_width, max_height);

        if self.miss_tracker.is_overloaded() {
            self.outline_bitmap = None;
            let hit = self
                .miss_tracker
                .last_key
                .as_ref()
                .is_some_and(|k| key_ref.matches(k));
            if !hit {
                self.miss_tracker.last_key = Some(key_ref.to_owned());
            }
            self.miss_tracker.record(!hit);
            return self.draw_text_direct(target, text, bbox, style);
        }

        let (hit, text_layout) =
            self.ensure_outline_bitmap(target, &key_ref, text, style, max_width, max_height)?;
        self.miss_tracker.record(!hit);
        let need_update_last = self
            .miss_tracker
            .last_key
            .as_ref()
            .is_none_or(|k| !key_ref.matches(k));
        if need_update_last {
            self.miss_tracker.last_key = Some(key_ref.to_owned());
        }

        unsafe {
            if let Some(bm) = &self.outline_bitmap {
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
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }

        Ok(())
    }

    fn draw_text_direct(
        &mut self,
        target: &ID2D1RenderTarget,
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
        let outline_total = (style.outline1_size + style.outline2_size).max(0);
        let has_shadow =
            style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0);

        let _ = self.get_or_create_outline_geometry(text, style, max_width, max_height)?;
        let text_layout = self.get_or_create_layout(text, style, max_width, max_height)?;

        unsafe {
            if has_shadow {
                let sx = x + style.shadow_offset_x as f32;
                let sy = y + style.shadow_offset_y as f32;
                let shadow_brush = self.get_or_create_brush(target, style.shadow_color)?;
                if outline_total > 0 {
                    self.stroke_fill_outline_at(target, sx, sy, outline_total, &shadow_brush);
                }
                target.DrawTextLayout(
                    Vector2::new(sx, sy),
                    &text_layout,
                    &shadow_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            if style.outline2_size > 0 && outline_total > 0 {
                let brush = self.get_or_create_brush(target, style.outline2_color)?;
                self.stroke_fill_outline_at(target, x, y, outline_total, &brush);
            }

            if style.outline1_size > 0 {
                let brush = self.get_or_create_brush(target, style.outline1_color)?;
                self.stroke_fill_outline_at(target, x, y, style.outline1_size, &brush);
            }

            let text_brush = self.get_or_create_brush(target, style.color)?;
            target.DrawTextLayout(
                Vector2::new(x, y),
                &text_layout,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }

        Ok(())
    }

    fn stroke_fill_outline_at(
        &mut self,
        target: &ID2D1RenderTarget,
        x: f32,
        y: f32,
        thickness: i32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let Some(geometry) = self
            .text_cache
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

    fn ensure_outline_bitmap(
        &mut self,
        target: &ID2D1RenderTarget,
        key_ref: &OutlineBitmapKeyRef<'_>,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Result<(bool, IDWriteTextLayout)> {
        if let Some(c) = &self.outline_bitmap
            && key_ref.matches(&c.key)
        {
            let layout = self.get_or_create_layout(text, style, max_width, max_height)?;
            return Ok((true, layout));
        }
        let owned_key = key_ref.to_owned();
        let (bm, layout) =
            self.build_outline_bitmap(target, text, style, max_width, max_height, owned_key)?;
        self.outline_bitmap = Some(bm);
        Ok((false, layout))
    }

    fn build_outline_bitmap(
        &mut self,
        target: &ID2D1RenderTarget,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
        key: OutlineBitmapKey,
    ) -> Result<(OutlineBitmap, IDWriteTextLayout)> {
        let outline_total = (style.outline1_size + style.outline2_size).max(0) as f32;
        let (shadow_dx, shadow_dy) =
            if style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0) {
                (style.shadow_offset_x as f32, style.shadow_offset_y as f32)
            } else {
                (0.0, 0.0)
            };
        let pad_left = outline_total + (-shadow_dx).max(0.0);
        let pad_top = outline_total + (-shadow_dy).max(0.0);
        let pad_right = outline_total + shadow_dx.max(0.0);
        let pad_bot = outline_total + shadow_dy.max(0.0);

        let layout = self.get_or_create_layout(text, style, max_width, max_height)?;
        let mut tm = DWRITE_TEXT_METRICS::default();
        unsafe {
            layout.GetMetrics(&mut tm)?;
        }
        let text_w = tm.widthIncludingTrailingWhitespace.max(0.0);
        let text_h = tm.height.max(0.0);

        let bm_w = (pad_left + text_w + pad_right).ceil().max(1.0);
        let bm_h = (pad_top + text_h + pad_bot).ceil().max(1.0);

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

            let origin_x = pad_left;
            let origin_y = pad_top;

            if style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0) {
                let sx = origin_x + shadow_dx;
                let sy = origin_y + shadow_dy;
                let shadow_brush =
                    inner_rt.CreateSolidColorBrush(&argb_to_color_f(style.shadow_color), None)?;

                if outline_total > 0.0 {
                    self.draw_outline_only(
                        inner_rt,
                        text,
                        style,
                        max_width,
                        max_height,
                        sx,
                        sy,
                        outline_total as i32,
                        &shadow_brush,
                    )?;
                }
                inner_rt.DrawTextLayout(
                    Vector2::new(sx, sy),
                    &layout,
                    &shadow_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            if style.outline2_size > 0 && outline_total > 0.0 {
                let brush =
                    inner_rt.CreateSolidColorBrush(&argb_to_color_f(style.outline2_color), None)?;
                self.draw_outline_only(
                    inner_rt,
                    text,
                    style,
                    max_width,
                    max_height,
                    origin_x,
                    origin_y,
                    outline_total as i32,
                    &brush,
                )?;
            }

            if style.outline1_size > 0 {
                let brush =
                    inner_rt.CreateSolidColorBrush(&argb_to_color_f(style.outline1_color), None)?;
                self.draw_outline_only(
                    inner_rt,
                    text,
                    style,
                    max_width,
                    max_height,
                    origin_x,
                    origin_y,
                    style.outline1_size,
                    &brush,
                )?;
            }

            inner_rt.EndDraw(None, None)?;

            let bitmap: ID2D1Bitmap = bm_rt.GetBitmap()?;

            Ok((
                OutlineBitmap {
                    key,
                    bitmap,
                    width: bm_w,
                    height: bm_h,
                    pad_left,
                    pad_top,
                },
                layout,
            ))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_outline_only(
        &mut self,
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
            self.get_or_create_outline_geometry(text, style, max_width, max_height)?;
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

    pub fn compute_text_line_rects(
        &mut self,
        text: &str,
        style: &TextRenderStyle,
        bbox: TextBox,
        inflate: f32,
    ) -> Result<Vec<RECT>> {
        if text.is_empty() {
            return Ok(Vec::new());
        }

        let TextBox {
            x: origin_x,
            y: origin_y,
            max_width,
            max_height,
        } = bbox;
        let layout = self.get_or_create_layout(text, style, max_width, max_height)?;
        let text_len: u32 = text.encode_utf16().count() as u32;
        if text_len == 0 {
            return Ok(Vec::new());
        }

        let metrics: Vec<DWRITE_HIT_TEST_METRICS> = unsafe {
            let mut needed: u32 = 0;
            let probe = layout.HitTestTextRange(0, text_len, 0.0, 0.0, None, &mut needed);
            if needed == 0 {
                return match probe {
                    Ok(()) => Ok(Vec::new()),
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
        let rects = metrics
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
        Ok(rects)
    }
}
