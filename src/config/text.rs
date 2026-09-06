use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum TextType {
    Name = 0,
    Original = 1,
    Translation = 2,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum ColorType {
    Primary = 0,
    Outline1 = 1,
    Outline2 = 2,
    Shadow = 3,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TextStyle {
    pub font_face: String,
    pub font_style: u8,
    pub size: i32,
    pub outline1_size: i32,
    pub outline2_size: i32,
    pub shadow_enabled: bool,
    pub color_primary: u32,
    pub color_outline1: u32,
    pub color_outline2: u32,
    pub color_shadow: u32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_face: "맑은 고딕".to_string(),
            font_style: 0,
            size: 22,
            outline1_size: 1,
            outline2_size: 0,
            shadow_enabled: true,
            color_primary: 0xFFFFFFFF,
            color_outline1: 0xFF000000,
            color_outline2: 0xFF404040,
            color_shadow: 0x80000000,
        }
    }
}

impl TextStyle {
    pub fn get_color(&self, color_type: ColorType) -> u32 {
        match color_type {
            ColorType::Primary => self.color_primary,
            ColorType::Outline1 => self.color_outline1,
            ColorType::Outline2 => self.color_outline2,
            ColorType::Shadow => self.color_shadow,
        }
    }

    pub fn set_color(&mut self, color_type: ColorType, color: u32) {
        match color_type {
            ColorType::Primary => self.color_primary = color,
            ColorType::Outline1 => self.color_outline1 = color,
            ColorType::Outline2 => self.color_outline2 = color,
            ColorType::Shadow => self.color_shadow = color,
        }
    }

    pub fn set_size(&mut self, color_type: ColorType, size: i32) {
        match color_type {
            ColorType::Primary => self.size = size,
            ColorType::Outline1 => self.outline1_size = size,
            ColorType::Outline2 => self.outline2_size = size,
            ColorType::Shadow => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextAlign {
    Left = 0,
    Center = 1,
    Right = 2,
}

#[cfg(test)]
#[path = "../../tests/unit/config/text.rs"]
mod tests;
