use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::{
    Win32::{
        Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
        UI::Input::KeyboardAndMouse::EnableWindow, UI::WindowsAndMessaging::*,
    },
    core::*,
};

use super::file_dialog::{FileFilter, open_files_multi, save_file};
use super::file_trans_progress::FileTransProgressDialog;
use super::helpers::{Dialog, DialogControls};
use crate::config::Config;
use crate::define_dialog_instance;
use crate::translation::{EngineCredentials, Language, TranslationEngine};
use crate::util::to_wide;

mod ctrl_id {
    pub const LOAD_EDIT: u16 = 4001;
    pub const SAVE_EDIT: u16 = 4002;
    pub const LOAD_BROWSER: u16 = 4003;
    pub const SAVE_BROWSER: u16 = 4004;
    pub const PREVIEW_EDIT: u16 = 4005;
    pub const OUTPUT_1: u16 = 4010;
    pub const OUTPUT_2: u16 = 4011;
    pub const OUTPUT_3: u16 = 4012;
    pub const NO_TRANS_LINEFEED: u16 = 4020;
    pub const BTN_TRANSLATE: u16 = 4030;
    pub const BTN_CLOSE: u16 = 4031;
    pub const ENGINE_LABEL: u16 = 4040;
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum WriteType {
    #[default]
    TranslationOnly = 0,
    OriginalAndTrans = 1,
    OriginalTransNewline = 2,
}

pub struct FileTransJobData {
    pub input_files: Vec<PathBuf>,
    pub output_files: Vec<PathBuf>,
    pub write_type: WriteType,
    pub no_trans_linefeed: bool,
    pub progress_hwnd: isize,
    pub cancel_token: Arc<AtomicBool>,
    pub engine: TranslationEngine,
    pub source_lang: Language,
    pub target_lang: Language,
    pub credentials: EngineCredentials,
    pub eztrans_dll_path: String,
    pub eztrans_dat_path: String,
}

unsafe impl Send for FileTransJobData {}
unsafe impl Sync for FileTransJobData {}

pub struct FileTransDialog {
    hwnd: HWND,
    config: Rc<RefCell<Config>>,
    load_edit: HWND,
    save_edit: HWND,
    save_browser_btn: HWND,
    preview_edit: HWND,
    engine_label: HWND,
    input_files: Vec<PathBuf>,
    output_files: Vec<PathBuf>,
    write_type: WriteType,
    no_trans_linefeed: bool,
    cancel_token: Arc<AtomicBool>,
}

impl DialogControls for FileTransDialog {
    fn dialog_hwnd(&self) -> HWND {
        self.hwnd
    }
}

define_dialog_instance!(FILE_TRANS_INSTANCE: FileTransDialog);

impl Dialog for FileTransDialog {
    type Params = Rc<RefCell<Config>>;

    const CLASS_NAME: PCWSTR = w!("AnemoneFileTransClass");
    const TITLE: PCWSTR = w!("파일 번역");
    const WIDTH: i32 = 560;
    const HEIGHT: i32 = 450;
    const EXTRA_STYLE: WINDOW_STYLE = WINDOW_STYLE(0);

    fn instance_slot() -> &'static std::thread::LocalKey<
        std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<Self>>>>,
    > {
        &FILE_TRANS_INSTANCE
    }

    fn init(hwnd: HWND, _parent: HWND, config: Self::Params) -> Self {
        FileTransDialog {
            hwnd,
            config,
            load_edit: HWND::default(),
            save_edit: HWND::default(),
            save_browser_btn: HWND::default(),
            preview_edit: HWND::default(),
            engine_label: HWND::default(),
            input_files: Vec::new(),
            output_files: Vec::new(),
            write_type: WriteType::TranslationOnly,
            no_trans_linefeed: false,
            cancel_token: Arc::new(AtomicBool::new(false)),
        }
    }

    fn create_controls(&mut self) -> Result<()> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let hfont = GetStockObject(DEFAULT_GUI_FONT);
            let dpi = crate::dpi::dpi_for_window(self.hwnd);
            let s = |v: i32| crate::dpi::scale(v, dpi);

            self.create_group_box(10, 5, 525, 70, "입력 파일")?;

            self.create_label(20, 30, 50, 18, "파일:")?;

            self.load_edit = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                w!(""),
                WINDOW_STYLE(
                    WS_CHILD.0 | WS_VISIBLE.0 | ES_AUTOHSCROLL as u32 | ES_READONLY as u32,
                ),
                s(75),
                s(26),
                s(370),
                s(26),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::LOAD_EDIT as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            let _ = SendMessageW(
                self.load_edit,
                WM_SETFONT,
                Some(WPARAM(hfont.0 as usize)),
                Some(LPARAM(0)),
            );

            self.create_button(455, 26, 70, 26, ctrl_id::LOAD_BROWSER, "찾아보기")?;

            self.create_group_box(10, 80, 525, 70, "출력 파일")?;

            self.create_label(20, 105, 50, 18, "파일:")?;

            self.save_edit = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                w!(""),
                WINDOW_STYLE(
                    WS_CHILD.0 | WS_VISIBLE.0 | ES_AUTOHSCROLL as u32 | ES_READONLY as u32,
                ),
                s(75),
                s(101),
                s(370),
                s(26),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::SAVE_EDIT as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            let _ = SendMessageW(
                self.save_edit,
                WM_SETFONT,
                Some(WPARAM(hfont.0 as usize)),
                Some(LPARAM(0)),
            );

            self.save_browser_btn =
                self.create_button(455, 101, 70, 26, ctrl_id::SAVE_BROWSER, "찾아보기")?;
            let _ = EnableWindow(self.save_browser_btn, false);

            self.create_group_box(10, 155, 525, 130, "미리보기 (처음 7줄)")?;

            self.preview_edit = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                w!(""),
                WINDOW_STYLE(
                    WS_CHILD.0
                        | WS_VISIBLE.0
                        | WS_VSCROLL.0
                        | ES_MULTILINE as u32
                        | ES_AUTOVSCROLL as u32
                        | ES_READONLY as u32,
                ),
                s(20),
                s(175),
                s(505),
                s(100),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::PREVIEW_EDIT as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;
            let _ = SendMessageW(
                self.preview_edit,
                WM_SETFONT,
                Some(WPARAM(hfont.0 as usize)),
                Some(LPARAM(0)),
            );

            self.create_group_box(10, 290, 350, 55, "출력 형식")?;

            self.create_radio(
                20,
                310,
                80,
                20,
                ctrl_id::OUTPUT_1,
                "번역만",
                self.write_type == WriteType::TranslationOnly,
            )?;
            self.create_radio(
                105,
                310,
                90,
                20,
                ctrl_id::OUTPUT_2,
                "원문+번역",
                self.write_type == WriteType::OriginalAndTrans,
            )?;
            self.create_radio(
                200,
                310,
                120,
                20,
                ctrl_id::OUTPUT_3,
                "원문+번역+개행",
                self.write_type == WriteType::OriginalTransNewline,
            )?;

            self.create_checkbox(
                20,
                332,
                180,
                20,
                ctrl_id::NO_TRANS_LINEFEED,
                "줄바꿈만 있는 라인 번역 안함",
                self.no_trans_linefeed,
            )?;

            self.create_group_box(370, 290, 165, 55, "동작")?;
            self.create_button(385, 310, 65, 28, ctrl_id::BTN_TRANSLATE, "번역 시작")?;
            self.create_button(460, 310, 60, 28, ctrl_id::BTN_CLOSE, "닫기")?;

            self.engine_label =
                self.create_label_with_id(20, 355, 510, 36, ctrl_id::ENGINE_LABEL, "")?;
            self.update_engine_label();

            Ok(())
        }
    }

    fn handle_message(&mut self, _msg: u32, _wparam: WPARAM, _lparam: LPARAM) -> Option<LRESULT> {
        None
    }

    fn handle_command(&mut self, cmd: u16, _notify_code: u32) {
        use ctrl_id::*;

        match cmd {
            LOAD_BROWSER => self.browse_input_files(),
            SAVE_BROWSER => self.browse_output_file(),
            OUTPUT_1 => self.write_type = WriteType::TranslationOnly,
            OUTPUT_2 => self.write_type = WriteType::OriginalAndTrans,
            OUTPUT_3 => self.write_type = WriteType::OriginalTransNewline,
            NO_TRANS_LINEFEED => self.no_trans_linefeed = !self.no_trans_linefeed,
            BTN_TRANSLATE => self.start_translation(),
            BTN_CLOSE => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }
}

impl FileTransDialog {
    fn update_engine_label(&self) {
        use crate::translation::lang_utils::to_korean_name;
        let (engine_name, source, target) = {
            let config = self.config.borrow();
            let engine = config.translation.get_engine();
            let engine_name: String = match engine {
                TranslationEngine::EzTrans => "EzTrans".into(),
                TranslationEngine::Google => "Google".into(),
                TranslationEngine::DeepL => "DeepL".into(),
                TranslationEngine::Papago => "Papago".into(),
                TranslationEngine::Llm => {
                    format!(
                        "LLM: {}",
                        config.translation.llm.get_provider().display_name()
                    )
                }
            };
            let source = to_korean_name(config.translation.get_source_language());
            let target = to_korean_name(config.translation.get_target_language());
            (engine_name, source, target)
        };
        let text = format!(
            "현재 번역 엔진: {} ({} → {})\r\n엔진/언어는 \"번역\" 또는 \"설정\" 다이얼로그에서 변경할 수 있습니다.",
            engine_name, source, target,
        );
        unsafe {
            Self::set_edit_text(self.engine_label, &text);
        }
    }

    unsafe fn set_edit_text(hwnd: HWND, text: &str) {
        unsafe {
            let wide = to_wide(text);
            let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
        }
    }

    fn browse_input_files(&mut self) {
        let filters = [
            FileFilter {
                name: "텍스트 파일 (*.txt)",
                spec: "*.txt",
            },
            FileFilter {
                name: "모든 파일 (*.*)",
                spec: "*.*",
            },
        ];
        let picked = open_files_multi(self.hwnd, "입력 파일 선택", &filters);
        if picked.is_empty() {
            return;
        }

        self.input_files = picked;
        self.output_files.clear();

        for input in &self.input_files {
            let stem = input.file_stem().unwrap_or_default().to_string_lossy();
            let parent = input.parent().unwrap_or(std::path::Path::new(""));
            let output = parent.join(format!("{}_번역.txt", stem));
            self.output_files.push(output);
        }

        let input_display: Vec<String> = self
            .input_files
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let output_display: Vec<String> = self
            .output_files
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();

        unsafe {
            Self::set_edit_text(self.load_edit, &input_display.join(", "));
            Self::set_edit_text(self.save_edit, &output_display.join(", "));
            let _ = EnableWindow(self.save_browser_btn, self.input_files.len() == 1);
        }

        if let Some(first_file) = self.input_files.first() {
            self.show_preview(first_file);
        }
    }

    fn browse_output_file(&mut self) {
        if self.input_files.len() != 1 {
            return;
        }

        let filters = [
            FileFilter {
                name: "텍스트 파일 (*.txt)",
                spec: "*.txt",
            },
            FileFilter {
                name: "모든 파일 (*.*)",
                spec: "*.*",
            },
        ];
        let initial = self.output_files.first().map(|p| p.as_path());
        let Some(path) = save_file(self.hwnd, "출력 파일 위치", &filters, Some("txt"), initial)
        else {
            return;
        };

        let path_str = path.to_string_lossy().to_string();
        self.output_files[0] = path;
        unsafe {
            Self::set_edit_text(self.save_edit, &path_str);
        }
    }

    fn show_preview(&self, path: &Path) {
        use std::io::{BufRead, BufReader, Cursor};

        let content = match crate::util::read_utf8_translation_input(path) {
            Ok(body) => {
                let reader = BufReader::new(Cursor::new(body));
                let lines: Vec<String> = reader.lines().take(7).filter_map(|l| l.ok()).collect();
                lines.join("\r\n")
            }
            Err(msg) => format!("! {msg}"),
        };

        unsafe {
            Self::set_edit_text(self.preview_edit, &content);
        }
    }

    fn start_translation(&mut self) {
        self.update_engine_label();

        if self.input_files.is_empty() {
            unsafe {
                let _ = MessageBoxW(
                    Some(self.hwnd),
                    w!("파일을 먼저 선택해주세요."),
                    w!("알림"),
                    MB_ICONINFORMATION,
                );
            }
            return;
        }

        let (engine, source_lang, target_lang, credentials, dll, dat) = {
            let config = self.config.borrow();
            let engine = config.translation.get_engine();
            let source_lang = config.translation.get_source_language();
            let target_lang = config.translation.get_target_language();
            let credentials = match engine {
                TranslationEngine::DeepL => EngineCredentials::DeepL {
                    keys: config.translation.deepl_effective_keys(),
                    strategy: config.translation.deepl_strategy(),
                },
                TranslationEngine::Papago => EngineCredentials::Papago {
                    client_id: config.translation.papago_client_id.clone(),
                    client_secret: config.translation.papago_client_secret.clone(),
                },
                TranslationEngine::Llm => {
                    EngineCredentials::Llm(config.translation.llm.to_call_params())
                }
                _ => EngineCredentials::None,
            };
            (
                engine,
                source_lang,
                target_lang,
                credentials,
                config.translation.eztrans_dll_path.clone(),
                config.translation.eztrans_dat_path.clone(),
            )
        };

        if engine == TranslationEngine::EzTrans && (dll.is_empty() || dat.is_empty()) {
            unsafe {
                let _ = MessageBoxW(
                    Some(self.hwnd),
                    w!(
                        "EzTrans 경로가 설정되지 않았습니다. 번역 설정에서 DLL/DAT 경로를 지정하세요."
                    ),
                    w!("알림"),
                    MB_ICONINFORMATION,
                );
            }
            return;
        }

        self.cancel_token.store(false, Ordering::SeqCst);

        let progress_hwnd =
            match FileTransProgressDialog::show(self.hwnd, self.cancel_token.clone()) {
                Ok(hwnd) => hwnd,
                Err(e) => {
                    tracing::error!("Failed to create progress dialog: {:?}", e);
                    return;
                }
            };

        let job_data = Arc::new(FileTransJobData {
            input_files: self.input_files.clone(),
            output_files: self.output_files.clone(),
            write_type: self.write_type,
            no_trans_linefeed: self.no_trans_linefeed,
            progress_hwnd: progress_hwnd.0 as isize,
            cancel_token: self.cancel_token.clone(),
            engine,
            source_lang,
            target_lang,
            credentials,
            eztrans_dll_path: dll,
            eztrans_dat_path: dat,
        });

        std::thread::spawn(move || {
            super::file_trans_thread::file_trans_thread(job_data);
        });
    }
}
