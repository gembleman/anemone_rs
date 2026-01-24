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
            outline1_size: 2,
            outline2_size: 4,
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

    pub fn get_size(&self, color_type: ColorType) -> i32 {
        match color_type {
            ColorType::Primary => self.size,
            ColorType::Outline1 => self.outline1_size,
            ColorType::Outline2 => self.outline2_size,
            ColorType::Shadow => 0,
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScreenshotConfig {
    pub path: String,
    pub format: u8,
    pub compression: u8,
    pub jpeg_quality: u8,
}

impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            format: 0,
            compression: 1,
            jpeg_quality: 85,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HookConfig {
    pub active_hooks: Vec<String>,
    pub inactive_hooks: Vec<String>,
}

impl Default for HookConfig {
    fn default() -> Self {
        Self {
            active_hooks: vec![
                "클립보드".to_string(),
                "자동저장".to_string(),
                "알림".to_string(),
            ],
            inactive_hooks: vec!["로그".to_string(), "번역기록".to_string()],
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TranslationConfig {
    pub engine: u8,
    pub source_lang: u8,
    pub target_lang: u8,
    pub eztrans_dll_path: String,
    pub eztrans_dat_path: String,
    pub deepl_api_key: String,
    #[serde(default = "default_auto_detect")]
    pub auto_detect: bool,
}

fn default_auto_detect() -> bool {
    true
}

impl Default for TranslationConfig {
    fn default() -> Self {
        Self {
            engine: 0,
            source_lang: 0,
            target_lang: 1,
            eztrans_dll_path: String::new(),
            eztrans_dat_path: String::new(),
            deepl_api_key: String::new(),
            auto_detect: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct Config {
    pub window_visible: bool,
    pub window_topmost: bool,
    pub temp_window_hide: bool,
    pub click_through: bool,

    pub clipboard_watch: bool,
    pub clipboard_max_length: u32,

    pub background_visible: bool,
    pub background_color: u32,

    pub border_visible: bool,
    pub border_width: i32,
    pub border_color: u32,

    pub magnetic_mode: bool,
    pub magnetic_minimize: bool,

    pub show_name: bool,
    pub show_original: bool,
    pub show_translation: bool,
    pub text_align: TextAlign,

    pub name_style: TextStyle,
    pub original_style: TextStyle,
    pub translation_style: TextStyle,

    pub text_margin_x: i32,
    pub text_margin_y: i32,
    pub name_margin: i32,

    pub shadow_offset_x: i32,
    pub shadow_offset_y: i32,

    pub repeat_text_mode: u8,

    pub separate_name: bool,
    pub revise_name: bool,
    pub middle_bracket_recognize: bool,

    pub screenshot: ScreenshotConfig,

    #[serde(default)]
    pub hook: HookConfig,

    #[serde(default)]
    pub translation: TranslationConfig,

    pub extern_hotkey: bool,

    pub hide_unwatch_clipboard: bool,
    pub hide_unlock_hotkey: bool,

    pub update_notify: bool,

    pub prev_search_num: bool,

    pub force_anedic: bool,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[allow(dead_code)]
pub enum TextAlign {
    Left = 0,
    Center = 1,
    Right = 2,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            window_visible: true,
            window_topmost: true,
            temp_window_hide: false,
            click_through: false,

            clipboard_watch: true,
            clipboard_max_length: 300,

            background_visible: true,
            background_color: 0xC8282828,

            border_visible: true,
            border_width: 2,
            border_color: 0x80AAAAAA,

            magnetic_mode: false,
            magnetic_minimize: true,

            show_name: true,
            show_original: false,
            show_translation: true,
            text_align: TextAlign::Left,

            name_style: TextStyle::default(),
            original_style: TextStyle::default(),
            translation_style: TextStyle::default(),

            text_margin_x: 10,
            text_margin_y: 10,
            name_margin: 5,

            shadow_offset_x: 2,
            shadow_offset_y: 2,

            repeat_text_mode: 0,

            separate_name: true,
            revise_name: false,
            middle_bracket_recognize: false,

            screenshot: ScreenshotConfig::default(),

            hook: HookConfig::default(),

            translation: TranslationConfig::default(),

            extern_hotkey: false,
            hide_unwatch_clipboard: false,
            hide_unlock_hotkey: false,
            update_notify: true,
            prev_search_num: false,
            force_anedic: false,
        }
    }
}

impl Config {
    pub fn toggle_window_visible(&mut self) {
        self.window_visible = !self.window_visible;
    }

    pub fn toggle_click_through(&mut self) {
        self.click_through = !self.click_through;
    }

    pub fn toggle_clipboard_watch(&mut self) {
        self.clipboard_watch = !self.clipboard_watch;
    }

    pub fn toggle_background_visible(&mut self) {
        self.background_visible = !self.background_visible;
    }

    pub fn toggle_border_visible(&mut self) {
        self.border_visible = !self.border_visible;
    }

    pub fn toggle_magnetic_mode(&mut self) {
        self.magnetic_mode = !self.magnetic_mode;
    }

    pub fn get_text_style_mut(&mut self, text_type: TextType) -> &mut TextStyle {
        match text_type {
            TextType::Name => &mut self.name_style,
            TextType::Original => &mut self.original_style,
            TextType::Translation => &mut self.translation_style,
        }
    }

    pub fn get_text_style(&self, text_type: TextType) -> &TextStyle {
        match text_type {
            TextType::Name => &self.name_style,
            TextType::Original => &self.original_style,
            TextType::Translation => &self.translation_style,
        }
    }

    pub fn get_text_color(&self, text_type: TextType, color_type: ColorType) -> u32 {
        self.get_text_style(text_type).get_color(color_type)
    }

    pub fn set_text_color(&mut self, text_type: TextType, color_type: ColorType, color: u32) {
        self.get_text_style_mut(text_type)
            .set_color(color_type, color);
    }

    pub fn get_text_size(&self, text_type: TextType, size_type: ColorType) -> i32 {
        self.get_text_style(text_type).get_size(size_type)
    }

    pub fn set_text_size(&mut self, text_type: TextType, size_type: ColorType, size: i32) {
        self.get_text_style_mut(text_type).set_size(size_type, size);
    }

    pub fn set_all_text_size(&mut self, size_type: ColorType, size: i32) {
        self.name_style.set_size(size_type, size);
        self.original_style.set_size(size_type, size);
        self.translation_style.set_size(size_type, size);
    }

    pub fn toggle_shadow(&mut self, text_type: TextType) {
        let style = self.get_text_style_mut(text_type);
        style.shadow_enabled = !style.shadow_enabled;
    }

    pub fn load_from_file(path: &std::path::Path) -> Result<Self, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        let config: Config = serde_json::from_str(&content)?;
        Ok(config)
    }

    pub fn save_to_file(&self, path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
        let content = serde_json::to_string_pretty(self)?;
        std::fs::write(path, content)?;
        Ok(())
    }
}
