use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs::File;
use std::io::{BufRead, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::Console::{
    GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

use super::{ENGINE_LIBRARY, ReadyLine, Response, engine_identity};

const RELOAD_RETRY: Duration = Duration::from_secs(5);

type InitializeFn = unsafe extern "C" fn(*const c_char) -> c_int;
type ReloadFn = unsafe extern "C" fn() -> c_int;
type TranslateFn =
    unsafe extern "C" fn(*const c_char, usize, *mut *mut c_char, *mut usize) -> c_int;
type UserDictErrorFn = unsafe extern "C" fn(*mut *mut c_char, *mut usize) -> c_int;
type FreeFn = unsafe extern "C" fn(*mut c_void);
type VersionFn = unsafe extern "C" fn() -> *const c_char;

#[derive(serde::Deserialize)]
struct ReceivedRequest {
    id: u64,
    lines: Vec<String>,
}

struct Library {
    initialize: InitializeFn,
    reload: ReloadFn,
    translate: TranslateFn,
    user_dict_error: UserDictErrorFn,
    free: FreeFn,
    version: VersionFn,
}

unsafe fn exported<F: Copy>(module: HMODULE, name: &CStr) -> Result<F, String> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    let address = unsafe { GetProcAddress(module, name.as_ptr().cast()) }
        .ok_or_else(|| format!("{ENGINE_LIBRARY}에 {}가 없습니다", name.to_string_lossy()))?;
    Ok(unsafe { std::mem::transmute_copy(&address) })
}

impl Library {
    fn load(folder: &Path) -> Result<Self, String> {
        let path: Vec<u16> = folder
            .join(ENGINE_LIBRARY)
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let module = unsafe {
            LoadLibraryExW(
                path.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return Err(format!(
                "{ENGINE_LIBRARY}을 불러올 수 없습니다: {}",
                std::io::Error::last_os_error()
            ));
        }
        unsafe {
            Ok(Self {
                initialize: exported(module, c"hdTrans_Initialize")?,
                reload: exported(module, c"hdTrans_Reload")?,
                translate: exported(module, c"hdTrans_Translate")?,
                user_dict_error: exported(module, c"hdTrans_UserDictError")?,
                free: exported(module, c"hdTrans_FreeMem")?,
                version: exported(module, c"hdTrans_Version")?,
            })
        }
    }

    fn text(
        &self,
        fill: impl FnOnce(*mut *mut c_char, *mut usize) -> c_int,
    ) -> Result<String, String> {
        let mut buffer = std::ptr::null_mut();
        let mut length = 0;
        if fill(&mut buffer, &mut length) != 0 || buffer.is_null() {
            return Err("hdTrans가 번역 결과를 돌려주지 않았습니다".into());
        }
        let bytes = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), length) }.to_vec();
        unsafe { (self.free)(buffer.cast()) };
        String::from_utf8(bytes)
            .map_err(|error| format!("hdTrans 결과가 UTF-8이 아닙니다: {error}"))
    }

    fn translate(&self, text: &str) -> Result<String, String> {
        self.text(|buffer, length| unsafe {
            (self.translate)(text.as_ptr().cast(), text.len(), buffer, length)
        })
    }

    fn report_dictionary_errors(&self) -> usize {
        let errors = self.text(|buffer, length| unsafe { (self.user_dict_error)(buffer, length) });
        let errors = errors.unwrap_or_else(|error| error);
        for line in errors.lines() {
            eprintln!("{line}");
        }
        errors.lines().count()
    }

    fn version(&self) -> String {
        unsafe { CStr::from_ptr((self.version)()) }
            .to_string_lossy()
            .into_owned()
    }
}

struct Engine {
    library: Library,
    folder: PathBuf,
    settled: Option<String>,
    attempted: Option<String>,
    retry_at: Instant,
}

impl Engine {
    fn start(folder: PathBuf) -> Result<Self, String> {
        let identity = engine_identity(&folder).ok();
        let library = Library::load(&folder)?;
        let started = unsafe { (library.initialize)(c"".as_ptr()) } == 0;
        let every_file_loaded = library.report_dictionary_errors() == 0;
        if !started {
            return Err("hdTrans 사전을 불러오지 못했습니다".into());
        }
        Ok(Self {
            library,
            folder,
            settled: identity.clone().filter(|_| every_file_loaded),
            attempted: identity,
            retry_at: Instant::now(),
        })
    }

    fn reload_changed_files(&mut self) {
        let current = engine_identity(&self.folder).ok();
        if current.is_some() && current == self.settled {
            return;
        }
        let changed = current != self.attempted;
        if !changed && Instant::now() < self.retry_at {
            return;
        }
        let accepted = unsafe { (self.library.reload)() } == 0;
        if changed {
            self.library.report_dictionary_errors();
        }
        self.settled = current.clone().filter(|_| accepted);
        self.attempted = current;
        self.retry_at = Instant::now() + RELOAD_RETRY;
    }

    fn answer(&mut self, request: ReceivedRequest) -> Response {
        self.reload_changed_files();
        let translated = self.translate_lines(&request.lines);
        let current = engine_identity(&self.folder).ok();
        let (lines, error) = match translated {
            Ok(lines) => (Some(lines), None),
            Err(error) => (None, Some(error)),
        };
        Response {
            id: request.id,
            lines,
            identity: self
                .settled
                .clone()
                .filter(|settled| current.as_ref() == Some(settled)),
            error,
        }
    }

    fn translate_lines(&self, lines: &[String]) -> Result<Vec<String>, String> {
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        let translated = self.library.translate(&lines.join("\n"))?;
        let mut parts = translated.split('\n');
        let mut grouped = Vec::with_capacity(lines.len());
        for line in lines {
            let count = line.matches('\n').count() + 1;
            let group: Vec<_> = parts.by_ref().take(count).collect();
            if group.len() != count {
                return Err("hdTrans 결과의 줄 수가 원문보다 적습니다".into());
            }
            grouped.push(group.join("\n"));
        }
        if parts.next().is_some() {
            return Err("hdTrans 결과의 줄 수가 원문보다 많습니다".into());
        }
        Ok(grouped)
    }
}

fn take_protocol_output() -> std::io::Result<File> {
    unsafe {
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        if output.is_null() || SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE)) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(File::from_raw_handle(output))
    }
}

fn send(output: &mut File, message: &impl serde::Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    output.write_all(&line)
}

pub(super) fn serve() -> std::io::Result<()> {
    let mut output = take_protocol_output()?;
    let mut engine = match Engine::start(std::env::current_dir()?) {
        Ok(engine) => engine,
        Err(error) => {
            return send(
                &mut output,
                &ReadyLine {
                    ready: false,
                    version: None,
                    error: Some(error),
                },
            );
        }
    };
    send(
        &mut output,
        &ReadyLine {
            ready: true,
            version: Some(engine.library.version()),
            error: None,
        },
    )?;
    for line in std::io::stdin().lock().lines() {
        let request = serde_json::from_str(&line?)?;
        send(&mut output, &engine.answer(request))?;
    }
    Ok(())
}
