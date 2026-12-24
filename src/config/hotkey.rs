use serde::{Deserialize, Deserializer, Serialize, Serializer};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, VIRTUAL_KEY, VK_0, VK_1, VK_2,
    VK_3, VK_4, VK_5, VK_6, VK_7, VK_8, VK_9, VK_A, VK_B, VK_C, VK_D, VK_DOWN, VK_E, VK_ESCAPE,
    VK_F, VK_F1, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12,
    VK_G, VK_H, VK_I, VK_J, VK_K, VK_L, VK_LEFT, VK_M, VK_N, VK_O, VK_OEM_1, VK_OEM_2, VK_OEM_3,
    VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS,
    VK_P, VK_Q, VK_R, VK_RETURN, VK_RIGHT, VK_S, VK_SPACE, VK_T, VK_TAB, VK_U, VK_UP, VK_V, VK_W,
    VK_X, VK_Y, VK_Z,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotkeySpec {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    pub vk: u32,
}

impl HotkeySpec {
    pub const fn new(ctrl: bool, shift: bool, alt: bool, win: bool, vk: u32) -> Self {
        Self {
            ctrl,
            shift,
            alt,
            win,
            vk,
        }
    }

    pub fn modifiers(&self) -> HOT_KEY_MODIFIERS {
        let mut modifiers: HOT_KEY_MODIFIERS = 0;
        if self.ctrl {
            modifiers |= MOD_CONTROL;
        }
        if self.shift {
            modifiers |= MOD_SHIFT;
        }
        if self.alt {
            modifiers |= MOD_ALT;
        }
        if self.win {
            modifiers |= MOD_WIN;
        }
        modifiers
    }

    pub fn is_valid(&self) -> bool {
        key_name_from_vk(self.vk).is_some()
    }
}

impl std::fmt::Display for HotkeySpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.win {
            parts.push("Win");
        }
        let key_name = key_name_from_vk(self.vk).unwrap_or("?");
        parts.push(key_name);
        write!(f, "{}", parts.join("+"))
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HotkeyParseError {
    #[error("빈 단축키 문자열입니다")]
    Empty,
    #[error("알 수 없는 키 이름: {0}")]
    UnknownKey(String),
    #[error("키 이름이 없습니다 (수정자만 있음)")]
    MissingKey,
}

impl std::str::FromStr for HotkeySpec {
    type Err = HotkeyParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(HotkeyParseError::Empty);
        }

        let mut ctrl = false;
        let mut shift = false;
        let mut alt = false;
        let mut win = false;
        let mut vk = None;

        for token in trimmed.split('+') {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "shift" => shift = true,
                "alt" => alt = true,
                "win" | "windows" => win = true,
                _ => {
                    vk = Some(
                        vk_from_key_name(token)
                            .ok_or_else(|| HotkeyParseError::UnknownKey(token.to_string()))?,
                    );
                }
            }
        }

        let vk = vk.ok_or(HotkeyParseError::MissingKey)?;
        Ok(HotkeySpec::new(ctrl, shift, alt, win, vk))
    }
}

impl Serialize for HotkeySpec {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for HotkeySpec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

const KEY_TABLE: &[(&str, u32)] = &[
    ("A", VK_A as u32),
    ("B", VK_B as u32),
    ("C", VK_C as u32),
    ("D", VK_D as u32),
    ("E", VK_E as u32),
    ("F", VK_F as u32),
    ("G", VK_G as u32),
    ("H", VK_H as u32),
    ("I", VK_I as u32),
    ("J", VK_J as u32),
    ("K", VK_K as u32),
    ("L", VK_L as u32),
    ("M", VK_M as u32),
    ("N", VK_N as u32),
    ("O", VK_O as u32),
    ("P", VK_P as u32),
    ("Q", VK_Q as u32),
    ("R", VK_R as u32),
    ("S", VK_S as u32),
    ("T", VK_T as u32),
    ("U", VK_U as u32),
    ("V", VK_V as u32),
    ("W", VK_W as u32),
    ("X", VK_X as u32),
    ("Y", VK_Y as u32),
    ("Z", VK_Z as u32),
    ("0", VK_0 as u32),
    ("1", VK_1 as u32),
    ("2", VK_2 as u32),
    ("3", VK_3 as u32),
    ("4", VK_4 as u32),
    ("5", VK_5 as u32),
    ("6", VK_6 as u32),
    ("7", VK_7 as u32),
    ("8", VK_8 as u32),
    ("9", VK_9 as u32),
    ("Up", VK_UP as u32),
    ("Down", VK_DOWN as u32),
    ("Left", VK_LEFT as u32),
    ("Right", VK_RIGHT as u32),
    ("Space", VK_SPACE as u32),
    ("Tab", VK_TAB as u32),
    ("Enter", VK_RETURN as u32),
    ("Escape", VK_ESCAPE as u32),
    ("F1", VK_F1 as u32),
    ("F2", VK_F2 as u32),
    ("F3", VK_F3 as u32),
    ("F4", VK_F4 as u32),
    ("F5", VK_F5 as u32),
    ("F6", VK_F6 as u32),
    ("F7", VK_F7 as u32),
    ("F8", VK_F8 as u32),
    ("F9", VK_F9 as u32),
    ("F10", VK_F10 as u32),
    ("F11", VK_F11 as u32),
    ("F12", VK_F12 as u32),
    (";", VK_OEM_1 as u32),
    ("/", VK_OEM_2 as u32),
    ("`", VK_OEM_3 as u32),
    ("[", VK_OEM_4 as u32),
    ("\\", VK_OEM_5 as u32),
    ("]", VK_OEM_6 as u32),
    ("'", VK_OEM_7 as u32),
    (",", VK_OEM_COMMA as u32),
    ("-", VK_OEM_MINUS as u32),
    (".", VK_OEM_PERIOD as u32),
    ("=", VK_OEM_PLUS as u32),
];

fn vk_from_key_name(name: &str) -> Option<u32> {
    KEY_TABLE
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
        .map(|(_, vk)| *vk)
}

fn key_name_from_vk(vk: u32) -> Option<&'static str> {
    KEY_TABLE
        .iter()
        .find(|(_, candidate)| *candidate == vk)
        .map(|(name, _)| *name)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct HotkeyConfig {
    pub toggle_window: HotkeySpec,
    pub text_size_up: HotkeySpec,
    pub text_size_down: HotkeySpec,
    pub clipboard_watch: HotkeySpec,
    pub history_prev: HotkeySpec,
    pub history_next: HotkeySpec,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            toggle_window: HotkeySpec::new(true, true, false, false, VK_A as u32),
            text_size_up: HotkeySpec::new(true, true, false, false, VK_UP as u32),
            text_size_down: HotkeySpec::new(true, true, false, false, VK_DOWN as u32),
            clipboard_watch: HotkeySpec::new(true, true, false, false, VK_C as u32),
            history_prev: HotkeySpec::new(false, false, true, false, VK_LEFT as u32),
            history_next: HotkeySpec::new(false, false, true, false, VK_RIGHT as u32),
        }
    }
}

impl HotkeyConfig {
    pub fn entries(&self) -> [(HotkeySlot, HotkeySpec); 6] {
        [
            (HotkeySlot::ToggleWindow, self.toggle_window),
            (HotkeySlot::TextSizeUp, self.text_size_up),
            (HotkeySlot::TextSizeDown, self.text_size_down),
            (HotkeySlot::ClipboardWatch, self.clipboard_watch),
            (HotkeySlot::HistoryPrev, self.history_prev),
            (HotkeySlot::HistoryNext, self.history_next),
        ]
    }

    pub fn get(&self, slot: HotkeySlot) -> HotkeySpec {
        match slot {
            HotkeySlot::ToggleWindow => self.toggle_window,
            HotkeySlot::TextSizeUp => self.text_size_up,
            HotkeySlot::TextSizeDown => self.text_size_down,
            HotkeySlot::ClipboardWatch => self.clipboard_watch,
            HotkeySlot::HistoryPrev => self.history_prev,
            HotkeySlot::HistoryNext => self.history_next,
        }
    }

    pub fn set(&mut self, slot: HotkeySlot, spec: HotkeySpec) {
        match slot {
            HotkeySlot::ToggleWindow => self.toggle_window = spec,
            HotkeySlot::TextSizeUp => self.text_size_up = spec,
            HotkeySlot::TextSizeDown => self.text_size_down = spec,
            HotkeySlot::ClipboardWatch => self.clipboard_watch = spec,
            HotkeySlot::HistoryPrev => self.history_prev = spec,
            HotkeySlot::HistoryNext => self.history_next = spec,
        }
    }

    pub fn find_conflict(&self) -> Option<(HotkeySlot, HotkeySlot)> {
        let entries = self.entries();
        for i in 0..entries.len() {
            for j in (i + 1)..entries.len() {
                if entries[i].1 == entries[j].1 {
                    return Some((entries[i].0, entries[j].0));
                }
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeySlot {
    ToggleWindow,
    TextSizeUp,
    TextSizeDown,
    ClipboardWatch,
    HistoryPrev,
    HistoryNext,
}

impl HotkeySlot {
    pub const fn label(self) -> &'static str {
        match self {
            Self::ToggleWindow => "윈도우 토글",
            Self::TextSizeUp => "텍스트 크기 증가",
            Self::TextSizeDown => "텍스트 크기 감소",
            Self::ClipboardWatch => "클립보드 캡처 일시중지/재개",
            Self::HistoryPrev => "이전 번역문 보기",
            Self::HistoryNext => "다음 번역문 보기",
        }
    }
}

const _: fn(VIRTUAL_KEY) -> u32 = |vk| vk as u32;

#[cfg(test)]
#[path = "../../tests/unit/config/hotkey.rs"]
mod tests;
