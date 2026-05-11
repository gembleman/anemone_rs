use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LlmGlossaryEntry {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub target: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LlmConfig {
    #[serde(default = "default_llm_provider")]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default = "default_llm_system_prompt")]
    pub system_prompt: String,
    #[serde(default = "default_llm_temperature")]
    pub temperature: f32,
    #[serde(default = "default_llm_max_tokens")]
    pub max_tokens: u32,
    #[serde(default)]
    pub glossary: Vec<LlmGlossaryEntry>,
    #[serde(default = "default_llm_debounce_ms")]
    pub debounce_ms: u32,
}

fn default_llm_provider() -> String {
    "openai".to_string()
}

fn default_llm_system_prompt() -> String {
    crate::translation::llm::DEFAULT_SYSTEM_PROMPT.to_string()
}

fn default_llm_temperature() -> f32 {
    0.3
}

fn default_llm_max_tokens() -> u32 {
    1024
}

fn default_llm_debounce_ms() -> u32 {
    300
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: default_llm_provider(),
            model: String::new(),
            api_key: String::new(),
            base_url: String::new(),
            system_prompt: default_llm_system_prompt(),
            temperature: default_llm_temperature(),
            max_tokens: default_llm_max_tokens(),
            glossary: Vec::new(),
            debounce_ms: default_llm_debounce_ms(),
        }
    }
}

impl LlmConfig {
    pub fn get_provider(&self) -> crate::translation::LlmProvider {
        crate::translation::LlmProvider::from_str(&self.provider)
    }

    pub fn set_provider(&mut self, provider: crate::translation::LlmProvider) {
        self.provider = provider.to_str().to_string();
    }

    pub fn to_call_params(&self) -> crate::translation::llm::LlmCallParams {
        crate::translation::llm::LlmCallParams {
            provider: self.get_provider(),
            model: self.model.clone(),
            api_key: self.api_key.clone(),
            base_url: self.base_url.clone(),
            system_prompt: self.system_prompt.clone(),
            temperature: self.temperature,
            max_tokens: self.max_tokens,
            glossary: self
                .glossary
                .iter()
                .map(|e| crate::translation::llm::GlossaryEntry {
                    source: e.source.clone(),
                    target: e.target.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TranslationConfig {
    #[serde(default = "default_engine")]
    pub engine: String,
    #[serde(default = "default_source_lang")]
    pub source_lang: String,
    #[serde(default = "default_target_lang")]
    pub target_lang: String,
    #[serde(default)]
    pub eztrans_dll_path: String,
    #[serde(default)]
    pub eztrans_dat_path: String,
    #[serde(default)]
    pub deepl_api_key: String,
    #[serde(default)]
    pub deepl_keys: Vec<String>,
    #[serde(default = "default_deepl_strategy")]
    pub deepl_strategy: String,
    #[serde(default)]
    pub papago_client_id: String,
    #[serde(default)]
    pub papago_client_secret: String,
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default = "default_auto_detect")]
    pub auto_detect: bool,
}

fn default_engine() -> String {
    "eztrans".to_string()
}

fn default_source_lang() -> String {
    "ja".to_string()
}

fn default_target_lang() -> String {
    "ko".to_string()
}

fn default_auto_detect() -> bool {
    true
}

fn default_deepl_strategy() -> String {
    "failover".to_string()
}

impl TranslationConfig {
    pub fn get_engine(&self) -> crate::translation::TranslationEngine {
        crate::translation::TranslationEngine::from_str(&self.engine)
    }

    pub fn get_source_language(&self) -> isolang::Language {
        crate::translation::lang_utils::from_code(&self.source_lang)
            .unwrap_or(isolang::Language::Jpn)
    }

    pub fn get_target_language(&self) -> isolang::Language {
        crate::translation::lang_utils::from_code(&self.target_lang)
            .unwrap_or(isolang::Language::Kor)
    }

    pub fn set_engine(&mut self, engine: crate::translation::TranslationEngine) {
        self.engine = engine.to_str().to_string();
    }

    pub fn set_source_language(&mut self, lang: isolang::Language) {
        self.source_lang = crate::translation::lang_utils::to_code(lang).to_string();
    }

    pub fn set_target_language(&mut self, lang: isolang::Language) {
        self.target_lang = crate::translation::lang_utils::to_code(lang).to_string();
    }

    pub fn engine_as_u8(&self) -> u8 {
        match self.engine.to_lowercase().as_str() {
            "eztrans" => 0,
            "google" => 1,
            "deepl" => 2,
            "papago" => 3,
            "llm" => 4,
            _ => 0,
        }
    }

    pub fn engine_from_u8(value: u8) -> String {
        match value {
            0 => "eztrans".to_string(),
            1 => "google".to_string(),
            2 => "deepl".to_string(),
            3 => "papago".to_string(),
            4 => "llm".to_string(),
            _ => "eztrans".to_string(),
        }
    }

    pub fn source_lang_index(&self, engine: crate::translation::TranslationEngine) -> usize {
        let lang = self.get_source_language();
        let supported = engine.supported_source_languages();
        supported.iter().position(|&l| l == lang).unwrap_or(0)
    }

    pub fn target_lang_index(&self, engine: crate::translation::TranslationEngine) -> usize {
        let lang = self.get_target_language();
        let supported = engine.supported_target_languages();
        supported.iter().position(|&l| l == lang).unwrap_or(0)
    }

    pub fn set_source_lang_by_index(&mut self, index: usize, engine: crate::translation::TranslationEngine) {
        let supported = engine.supported_source_languages();
        if let Some(&lang) = supported.get(index) {
            self.set_source_language(lang);
        }
    }

    pub fn set_target_lang_by_index(&mut self, index: usize, engine: crate::translation::TranslationEngine) {
        let supported = engine.supported_target_languages();
        if let Some(&lang) = supported.get(index) {
            self.set_target_language(lang);
        }
    }

    pub fn deepl_strategy(&self) -> crate::translation::worker::DeepLStrategy {
        use crate::translation::worker::DeepLStrategy;
        match self.deepl_strategy.to_lowercase().as_str() {
            "round-robin" | "roundrobin" | "rr" => DeepLStrategy::RoundRobin,
            _ => DeepLStrategy::Failover,
        }
    }

    pub fn deepl_effective_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = if !self.deepl_keys.is_empty() {
            self.deepl_keys
                .iter()
                .filter(|k| !k.is_empty())
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if keys.is_empty() && !self.deepl_api_key.is_empty() {
            keys.push(self.deepl_api_key.clone());
        }
        keys
    }
}

impl Default for TranslationConfig {
    fn default() -> Self {
        Self {
            engine: "eztrans".to_string(),
            source_lang: "ja".to_string(),
            target_lang: "ko".to_string(),
            eztrans_dll_path: String::new(),
            eztrans_dat_path: String::new(),
            deepl_api_key: String::new(),
            deepl_keys: Vec::new(),
            deepl_strategy: default_deepl_strategy(),
            papago_client_id: String::new(),
            papago_client_secret: String::new(),
            llm: LlmConfig::default(),
            auto_detect: true,
        }
    }
}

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

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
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
        let config: Config = toml::from_str(&content)?;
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
            if let Ok(exe_path) = std::env::current_exe() {
                if let Some(exe_dir) = exe_path.parent() {
                    return exe_dir.join("config.toml");
                }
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

        match Self::load_from_file(&path) {
            Ok(config) => {
                tracing::info!("설정 로드됨: {}", path.display());
                config
            }
            Err(e) => {
                tracing::error!("설정 파일 파싱 에러: {}", e);
                tracing::warn!("기본 설정으로 시작합니다.");

                let backup_path = path.with_extension("toml.bak");
                if let Err(backup_err) = std::fs::copy(&path, &backup_path) {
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
        self.save_to_file(&path)?;
        tracing::debug!("설정 저장됨: {}", path.display());
        Ok(())
    }
}
