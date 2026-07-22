use std::sync::Arc;

use crate::config::TextAlign;

#[derive(Clone, Debug)]
pub(crate) struct TextRenderStyle {
    pub font_size: i32,
    pub font_face: Arc<str>,
    pub font_style: u8,
    pub text_align: TextAlign,
    pub color: u32,
    pub outline1_size: i32,
    pub outline1_color: u32,
    pub outline2_size: i32,
    pub outline2_color: u32,
    pub shadow_enabled: bool,
    pub shadow_color: u32,
    pub shadow_offset_x: i32,
    pub shadow_offset_y: i32,
}
