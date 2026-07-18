use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{ColorType, HookConfig, TextAlign, TextStyle, TextType, TranslationConfig};

#[derive(Clone, Debug, Serialize, Deserialize)]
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
    pub fn normalize(&mut self) {
        self.border_width = self.border_width.clamp(0, 10);
        self.text_margin_x = self.text_margin_x.clamp(0, 300);
        self.text_margin_y = self.text_margin_y.clamp(0, 300);
        self.name_margin = self.name_margin.clamp(0, 300);
        self.shadow_offset_x = self.shadow_offset_x.clamp(0, 20);
        self.shadow_offset_y = self.shadow_offset_y.clamp(0, 20);

        for style in [
            &mut self.name_style,
            &mut self.original_style,
            &mut self.translation_style,
        ] {
            style.size = style.size.clamp(6, 100);
            style.outline1_size = style.outline1_size.clamp(0, 20);
            style.outline2_size = style.outline2_size.clamp(0, 20);
            style.font_style &= 0b11;
        }
    }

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

    pub fn set_all_text_size(&mut self, size_type: ColorType, size: i32) {
        self.name_style.set_size(size_type, size);
        self.original_style.set_size(size_type, size);
        self.translation_style.set_size(size_type, size);
    }

    pub fn load_from_file(path: &std::path::Path) -> Result<Self, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        Ok(Self::from_toml_str(&content)?)
    }

    fn from_toml_str(content: &str) -> Result<Self, toml::de::Error> {
        let mut config: Config = toml::from_str(content)?;
        config.normalize();
        Ok(config)
    }

    pub fn save_to_file(&self, path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
        let content = toml::to_string_pretty(self)?;
        std::fs::write(path, content)?;
        Ok(())
    }

    pub fn default_config_path() -> &'static PathBuf {
        use std::sync::OnceLock;
        static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();
        CONFIG_PATH.get_or_init(|| {
            if let Ok(exe_path) = std::env::current_exe()
                && let Some(exe_dir) = exe_path.parent()
            {
                return exe_dir.join("config.toml");
            }
            PathBuf::from("config.toml")
        })
    }

    pub fn load_or_default() -> Self {
        let path = Self::default_config_path();

        if !path.exists() {
            tracing::info!("설정 파일 없음, 기본 설정 생성: {}", path.display());
            let config = Self::default();
            if let Err(e) = config.save() {
                tracing::error!("기본 설정 파일 생성 실패: {}", e);
            }
            return config;
        }

        match Self::load_from_file(path) {
            Ok(config) => {
                tracing::info!("설정 로드됨: {}", path.display());
                config
            }
            Err(e) => {
                tracing::error!("설정 파일 파싱 에러: {}", e);
                tracing::warn!("기본 설정으로 시작합니다.");

                let backup_path = path.with_extension("toml.bak");
                if let Err(backup_err) = std::fs::copy(path, &backup_path) {
                    tracing::error!("설정 파일 백업 실패: {}", backup_err);
                } else {
                    tracing::info!("기존 설정 파일 백업됨: {}", backup_path.display());
                }

                let config = Self::default();
                if let Err(save_err) = config.save() {
                    tracing::error!("기본 설정 파일 생성 실패: {}", save_err);
                }
                config
            }
        }
    }

    pub fn save(&self) -> Result<(), Box<dyn std::error::Error>> {
        let path = Self::default_config_path();
        self.save_to_file(path)?;
        tracing::debug!("설정 저장됨: {}", path.display());
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/unit/config/app.rs"]
mod tests;
