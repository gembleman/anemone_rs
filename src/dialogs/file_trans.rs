use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use windows::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::Controls::{BST_CHECKED, CheckDlgButton},
        UI::Input::KeyboardAndMouse::EnableWindow,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

use super::file_dialog::{FileFilter, open_files_multi, save_file};
use super::file_trans_progress::{FileTransProgressDialog, ProgressEventQueue, ProgressReporter};
use super::helpers::{
    center_dialog_on_monitor, register_resource_dialog, rescale_dialog_children_for_dpi,
    set_window_text, show_dialog_window, unregister_resource_dialog,
};
use crate::config::Config;
use crate::define_dialog_instance;
use crate::translation::{EngineCredentials, Language, TranslationEngine};
use crate::util::to_wide;

mod ctrl_id {
    pub const DIALOG: u16 = 104;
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
    pub progress: ProgressReporter,
    pub cancel_token: Arc<AtomicBool>,
    pub engine: TranslationEngine,
    pub source_lang: Language,
    pub target_lang: Language,
    pub credentials: EngineCredentials,
    pub eztrans_dll_path: String,
    pub eztrans_dat_path: String,
}

fn normalized_path_key(path: &Path) -> std::result::Result<String, String> {
    let absolute = std::path::absolute(path).map_err(|e| {
        format!(
            "경로를 절대 경로로 변환할 수 없습니다: {}\n{e}",
            path.display()
        )
    })?;
    let normalized = fs::canonicalize(&absolute).unwrap_or(absolute);
    let text = normalized.to_string_lossy();
    let text = text
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| text.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| text.into_owned());
    Ok(text.to_lowercase())
}

pub(crate) fn validate_job_paths(
    inputs: &[PathBuf],
    outputs: &[PathBuf],
) -> std::result::Result<(), String> {
    if inputs.len() != outputs.len() {
        return Err("입력 파일과 출력 파일 수가 일치하지 않습니다.".to_string());
    }

    let input_keys = inputs
        .iter()
        .map(|path| normalized_path_key(path).map(|key| (key, path)))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut output_keys = HashSet::with_capacity(outputs.len());

    for output in outputs {
        let output_key = normalized_path_key(output)?;
        if let Some((_, input)) = input_keys.iter().find(|(key, _)| key == &output_key) {
            return Err(format!(
                "출력 파일이 입력 파일과 같습니다.\n입력: {}\n출력: {}",
                input.display(),
                output.display()
            ));
        }
        if !output_keys.insert(output_key) {
            return Err(format!(
                "출력 파일 경로가 중복됩니다.\n{}",
                output.display()
            ));
        }
    }

    Ok(())
}

fn default_output_paths(inputs: &[PathBuf]) -> std::result::Result<Vec<PathBuf>, String> {
    let input_keys = inputs
        .iter()
        .map(|path| normalized_path_key(path))
        .collect::<std::result::Result<HashSet<_>, _>>()?;
    let mut output_keys = HashSet::with_capacity(inputs.len());
    let mut outputs = Vec::with_capacity(inputs.len());

    for input in inputs {
        let stem = input.file_stem().unwrap_or_default().to_string_lossy();
        let parent = input.parent().unwrap_or(Path::new(""));
        let mut suffix = 1usize;
        loop {
            let filename = if suffix == 1 {
                format!("{stem}_번역.txt")
            } else {
                format!("{stem}_번역_{suffix}.txt")
            };
            let candidate = parent.join(filename);
            let key = normalized_path_key(&candidate)?;
            if !input_keys.contains(&key) && output_keys.insert(key) {
                outputs.push(candidate);
                break;
            }
            suffix += 1;
        }
    }

    Ok(outputs)
}

pub struct FileTransDialog {
    hwnd: HWND,
    config: Rc<RefCell<Config>>,
    applied_dpi: u32,
    load_edit: HWND,
    save_edit: HWND,
    save_browser_btn: HWND,
    preview_edit: HWND,
    engine_label: HWND,
    input_files: Vec<PathBuf>,
    output_files: Vec<PathBuf>,
    write_type: WriteType,
    no_trans_linefeed: bool,
}

define_dialog_instance!(FILE_TRANS_INSTANCE: FileTransDialog);

struct PendingFileTrans {
    config: Rc<RefCell<Config>>,
}

thread_local! {
    static FILE_TRANS_PENDING: RefCell<Option<PendingFileTrans>> = const { RefCell::new(None) };
    static FILE_TRANS_INIT_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

unsafe extern "system" fn file_trans_dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            let pending = FILE_TRANS_PENDING.with(|slot| slot.borrow_mut().take());
            let Some(PendingFileTrans { config }) = pending else {
                FILE_TRANS_INIT_ERROR.with(|slot| {
                    *slot.borrow_mut() = Some("파일 번역 창 초기화 인자가 없습니다".into());
                });
                return 0;
            };

            let dialog = Rc::new(RefCell::new(FileTransDialog::new(hwnd, config)));
            FILE_TRANS_INSTANCE.with(|slot| {
                *slot.borrow_mut() = Some(dialog.clone());
            });

            if let Err(error) = dialog.borrow_mut().initialize_controls() {
                FILE_TRANS_INSTANCE.with(|slot| {
                    slot.borrow_mut().take();
                });
                FILE_TRANS_INIT_ERROR.with(|slot| {
                    *slot.borrow_mut() = Some(error.to_string());
                });
                return 0;
            }
            register_resource_dialog(hwnd);
            return 1;
        }

        let instance = FILE_TRANS_INSTANCE.with(|slot| {
            let Ok(guard) = slot.try_borrow() else {
                return None;
            };
            guard.clone()
        });
        let Some(dialog) = instance else {
            return 0;
        };

        match msg {
            WM_DPICHANGED => {
                if let Ok(mut dialog) = dialog.try_borrow_mut() {
                    dialog.handle_dpi_changed(wparam, lparam);
                }
                1
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as u16;
                let notify_code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if id == IDCANCEL.0 as u16 {
                    let _ = DestroyWindow(hwnd);
                } else if let Ok(mut dialog) = dialog.try_borrow_mut() {
                    dialog.handle_command(id, notify_code);
                }
                1
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                1
            }
            WM_DESTROY => {
                unregister_resource_dialog(hwnd);
                FILE_TRANS_INSTANCE.with(|slot| {
                    if let Ok(mut guard) = slot.try_borrow_mut() {
                        *guard = None;
                    }
                });
                1
            }
            _ => 0,
        }
    }
}

impl FileTransDialog {
    fn new(hwnd: HWND, config: Rc<RefCell<Config>>) -> Self {
        Self {
            hwnd,
            config,
            applied_dpi: crate::dpi::dpi_for_window(hwnd),
            load_edit: HWND::default(),
            save_edit: HWND::default(),
            save_browser_btn: HWND::default(),
            preview_edit: HWND::default(),
            engine_label: HWND::default(),
            input_files: Vec::new(),
            output_files: Vec::new(),
            write_type: WriteType::TranslationOnly,
            no_trans_linefeed: false,
        }
    }

    pub fn show(parent: HWND, config: Rc<RefCell<Config>>) -> Result<HWND> {
        let existing = FILE_TRANS_INSTANCE
            .with(|slot| slot.borrow().as_ref().map(|dialog| dialog.borrow().hwnd));
        if let Some(hwnd) = existing
            && unsafe { IsWindow(Some(hwnd)).as_bool() }
        {
            unsafe {
                let _ = SetForegroundWindow(hwnd);
            }
            return Ok(hwnd);
        }

        let instance = unsafe { GetModuleHandleW(None)? };
        FILE_TRANS_INIT_ERROR.with(|slot| {
            slot.borrow_mut().take();
        });
        FILE_TRANS_PENDING.with(|slot| {
            *slot.borrow_mut() = Some(PendingFileTrans { config });
        });

        let result = unsafe {
            CreateDialogParamW(
                Some(instance.into()),
                PCWSTR(ctrl_id::DIALOG as usize as *const u16),
                Some(parent),
                Some(file_trans_dialog_proc),
                LPARAM(0),
            )
        };

        let hwnd = match result {
            Ok(hwnd) => hwnd,
            Err(error) => {
                FILE_TRANS_PENDING.with(|slot| {
                    slot.borrow_mut().take();
                });
                FILE_TRANS_INIT_ERROR.with(|slot| {
                    slot.borrow_mut().take();
                });
                return Err(error);
            }
        };

        if let Some(message) = FILE_TRANS_INIT_ERROR.with(|slot| slot.borrow_mut().take()) {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return Err(Error::new(E_FAIL, message));
        }

        unsafe {
            center_dialog_on_monitor(hwnd, parent);
            show_dialog_window(hwnd);
        }
        Ok(hwnd)
    }

    fn initialize_controls(&mut self) -> Result<()> {
        let get_control = |id| {
            unsafe { GetDlgItem(Some(self.hwnd), id) }.map_err(|_| {
                Error::new(
                    E_FAIL,
                    format!("파일 번역 컨트롤 ID {id}를 찾을 수 없습니다"),
                )
            })
        };

        self.load_edit = get_control(ctrl_id::LOAD_EDIT as i32)?;
        self.save_edit = get_control(ctrl_id::SAVE_EDIT as i32)?;
        self.save_browser_btn = get_control(ctrl_id::SAVE_BROWSER as i32)?;
        self.preview_edit = get_control(ctrl_id::PREVIEW_EDIT as i32)?;
        self.engine_label = get_control(ctrl_id::ENGINE_LABEL as i32)?;
        for id in [
            ctrl_id::LOAD_BROWSER,
            ctrl_id::OUTPUT_1,
            ctrl_id::OUTPUT_2,
            ctrl_id::OUTPUT_3,
            ctrl_id::NO_TRANS_LINEFEED,
            ctrl_id::BTN_TRANSLATE,
            ctrl_id::BTN_CLOSE,
        ] {
            get_control(id as i32)?;
        }

        unsafe {
            let _ = EnableWindow(self.save_browser_btn, false);
            let _ = CheckDlgButton(self.hwnd, ctrl_id::OUTPUT_1 as i32, BST_CHECKED);
        }
        self.update_engine_label();
        Ok(())
    }

    fn handle_dpi_changed(&mut self, wparam: WPARAM, lparam: LPARAM) {
        let new_dpi = (wparam.0 & 0xFFFF) as u32;
        rescale_dialog_children_for_dpi(self.hwnd, self.applied_dpi, new_dpi);
        self.applied_dpi = new_dpi;

        if lparam.0 != 0 {
            unsafe {
                let rect = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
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
        let _ = set_window_text(self.engine_label, &text);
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
        let picked = match open_files_multi(self.hwnd, "입력 파일 선택", &filters) {
            Ok(Some(paths)) => paths,
            Ok(None) => return,
            Err(error) => {
                self.show_file_dialog_error(&error);
                return;
            }
        };

        self.input_files = picked;
        self.output_files = match default_output_paths(&self.input_files) {
            Ok(outputs) => outputs,
            Err(error) => {
                self.input_files.clear();
                unsafe {
                    let message = to_wide(&error);
                    let _ = MessageBoxW(
                        Some(self.hwnd),
                        PCWSTR(message.as_ptr()),
                        w!("경로 오류"),
                        MB_ICONERROR,
                    );
                }
                return;
            }
        };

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
            let _ = set_window_text(self.load_edit, &input_display.join(", "));
            let _ = set_window_text(self.save_edit, &output_display.join(", "));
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
        let path = match save_file(self.hwnd, "출력 파일 위치", &filters, Some("txt"), initial)
        {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(error) => {
                self.show_file_dialog_error(&error);
                return;
            }
        };

        let path_str = path.to_string_lossy().to_string();
        self.output_files[0] = path;
        let _ = set_window_text(self.save_edit, &path_str);
    }

    fn show_preview(&self, path: &Path) {
        use std::io::{BufRead, BufReader, Cursor};

        let content = match crate::util::read_utf8_translation_input(path) {
            Ok(body) => {
                let reader = BufReader::new(Cursor::new(body));
                match reader.lines().take(7).collect::<std::io::Result<Vec<_>>>() {
                    Ok(lines) => lines.join("\r\n"),
                    Err(error) => format!("! 미리보기를 읽을 수 없습니다: {error}"),
                }
            }
            Err(msg) => format!("! {msg}"),
        };

        let _ = set_window_text(self.preview_edit, &content);
    }

    fn show_file_dialog_error(&self, error: &windows::core::Error) {
        tracing::error!("파일 대화상자 오류: {error}");
        let message = to_wide(&format!("파일 대화상자를 열 수 없습니다.\n{error}"));
        unsafe {
            let _ = MessageBoxW(
                Some(self.hwnd),
                PCWSTR(message.as_ptr()),
                w!("오류"),
                MB_ICONERROR,
            );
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

        if let Err(error) = validate_job_paths(&self.input_files, &self.output_files) {
            unsafe {
                let message = to_wide(&error);
                let _ = MessageBoxW(
                    Some(self.hwnd),
                    PCWSTR(message.as_ptr()),
                    w!("경로 오류"),
                    MB_ICONERROR,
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

        let cancel_token = Arc::new(AtomicBool::new(false));
        let progress_events = Arc::new(ProgressEventQueue::default());
        let progress_hwnd = match FileTransProgressDialog::show(
            self.hwnd,
            cancel_token.clone(),
            progress_events.clone(),
        ) {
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
            progress: ProgressReporter::new(progress_hwnd, progress_events),
            cancel_token,
            engine,
            source_lang,
            target_lang,
            credentials,
            eztrans_dll_path: dll,
            eztrans_dat_path: dat,
        });

        let worker = std::thread::spawn(move || {
            super::file_trans_thread::file_trans_thread(job_data);
        });
        FileTransProgressDialog::attach_worker(worker);
    }
}

#[cfg(test)]
mod tests {
    use super::{default_output_paths, validate_job_paths};
    use std::path::PathBuf;

    #[test]
    fn rejects_output_matching_input_after_normalization() {
        let input = PathBuf::from(r"C:\work\text\input.txt");
        let output = PathBuf::from(r"c:\WORK\text\.\input.txt");

        assert!(validate_job_paths(&[input], &[output]).is_err());
    }

    #[test]
    fn rejects_duplicate_outputs_after_normalization() {
        let inputs = [
            PathBuf::from(r"C:\work\a.txt"),
            PathBuf::from(r"C:\work\b.txt"),
        ];
        let outputs = [
            PathBuf::from(r"C:\work\result.txt"),
            PathBuf::from(r"c:\WORK\.\result.txt"),
        ];

        assert!(validate_job_paths(&inputs, &outputs).is_err());
    }

    #[test]
    fn makes_distinct_defaults_for_equal_stems() {
        let inputs = [
            PathBuf::from(r"C:\work\a.txt"),
            PathBuf::from(r"C:\work\a.log"),
        ];

        let outputs = default_output_paths(&inputs).unwrap();

        assert_eq!(outputs[0], PathBuf::from(r"C:\work\a_번역.txt"));
        assert_eq!(outputs[1], PathBuf::from(r"C:\work\a_번역_2.txt"));
        validate_job_paths(&inputs, &outputs).unwrap();
    }
}
