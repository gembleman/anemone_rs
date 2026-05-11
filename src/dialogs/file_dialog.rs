use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST,
    FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog,
    IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::PCWSTR;

use crate::util::to_wide;

pub struct FileFilter<'a> {
    pub name: &'a str,
    pub spec: &'a str,
}

struct FilterStorage {
    _wide: Vec<Vec<u16>>,
    specs: Vec<COMDLG_FILTERSPEC>,
}

fn build_filters(filters: &[FileFilter]) -> FilterStorage {
    let mut wide: Vec<Vec<u16>> = Vec::with_capacity(filters.len() * 2);
    let mut specs: Vec<COMDLG_FILTERSPEC> = Vec::with_capacity(filters.len());

    for f in filters {
        let name_w = to_wide(f.name);
        let spec_w = to_wide(f.spec);
        let name_ptr = PCWSTR(name_w.as_ptr());
        let spec_ptr = PCWSTR(spec_w.as_ptr());
        wide.push(name_w);
        wide.push(spec_w);
        specs.push(COMDLG_FILTERSPEC {
            pszName: name_ptr,
            pszSpec: spec_ptr,
        });
    }

    FilterStorage { _wide: wide, specs }
}

unsafe fn shell_item_to_path(item: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let path_ptr = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .inspect_err(|e| tracing::warn!("IShellItem::GetDisplayName failed: {e}"))
            .ok()?;
        let path = path_ptr
            .to_string()
            .inspect_err(|e| tracing::warn!("Path conversion failed: {e}"))
            .ok()
            .map(PathBuf::from);
        CoTaskMemFree(Some(path_ptr.0 as *const _));
        path
    }
}

pub fn open_file(hwnd: HWND, title: &str, filters: &[FileFilter]) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);

        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)
                .inspect_err(|e| tracing::warn!("CoCreateInstance(FileOpenDialog) failed: {e}"))
                .ok()?;

            if !title.is_empty() {
                let title_w = to_wide(title);
                let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            }

            let storage = build_filters(filters);
            if !storage.specs.is_empty() {
                let _ = dialog.SetFileTypes(&storage.specs);
            }

            let _ = dialog.SetOptions(FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST);

            if dialog.Show(Some(hwnd)).is_err() {
                return None;
            }

            let item: IShellItem = dialog.GetResult().ok()?;
            shell_item_to_path(&item)
        })();

        CoUninitialize();
        result
    }
}

pub fn open_files_multi(hwnd: HWND, title: &str, filters: &[FileFilter]) -> Vec<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);

        let result: Vec<PathBuf> = (|| -> Vec<PathBuf> {
            let dialog: IFileOpenDialog = match CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)
            {
                Ok(d) => d,
                Err(e) => {
                    tracing::warn!("CoCreateInstance(FileOpenDialog) failed: {e}");
                    return Vec::new();
                }
            };

            if !title.is_empty() {
                let title_w = to_wide(title);
                let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            }

            let storage = build_filters(filters);
            if !storage.specs.is_empty() {
                let _ = dialog.SetFileTypes(&storage.specs);
            }

            let _ = dialog.SetOptions(
                FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT,
            );

            if dialog.Show(Some(hwnd)).is_err() {
                return Vec::new();
            }

            let items = match dialog.GetResults() {
                Ok(a) => a,
                Err(_) => return Vec::new(),
            };

            let count = items.GetCount().unwrap_or(0);
            let mut paths = Vec::with_capacity(count as usize);
            for i in 0..count {
                if let Ok(item) = items.GetItemAt(i) {
                    if let Some(p) = shell_item_to_path(&item) {
                        paths.push(p);
                    }
                }
            }
            paths
        })();

        CoUninitialize();
        result
    }
}

pub fn pick_folder(hwnd: HWND, title: &str) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);

        let result = (|| -> Option<PathBuf> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)
                .inspect_err(|e| tracing::warn!("CoCreateInstance(FileOpenDialog) failed: {e}"))
                .ok()?;

            let _ = dialog.SetOptions(FOS_PICKFOLDERS);

            if !title.is_empty() {
                let title_w = to_wide(title);
                let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            }

            if dialog.Show(Some(hwnd)).is_err() {
                return None;
            }

            let item: IShellItem = dialog.GetResult().ok()?;
            shell_item_to_path(&item)
        })();

        CoUninitialize();
        result
    }
}

pub fn save_file(
    hwnd: HWND,
    title: &str,
    filters: &[FileFilter],
    default_ext: Option<&str>,
    initial: Option<&std::path::Path>,
) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);

        let result = (|| -> Option<PathBuf> {
            let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL)
                .inspect_err(|e| tracing::warn!("CoCreateInstance(FileSaveDialog) failed: {e}"))
                .ok()?;

            if !title.is_empty() {
                let title_w = to_wide(title);
                let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
            }

            let storage = build_filters(filters);
            if !storage.specs.is_empty() {
                let _ = dialog.SetFileTypes(&storage.specs);
            }

            if let Some(ext) = default_ext {
                let ext_w = to_wide(ext);
                let _ = dialog.SetDefaultExtension(PCWSTR(ext_w.as_ptr()));
            }

            if let Some(path) = initial {
                if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                    let name_w = to_wide(name);
                    let _ = dialog.SetFileName(PCWSTR(name_w.as_ptr()));
                }
                if let Some(folder) = path.parent().and_then(|s| s.to_str()) {
                    if !folder.is_empty() {
                        let folder_w = to_wide(folder);
                        let item: windows::core::Result<IShellItem> =
                            SHCreateItemFromParsingName(PCWSTR(folder_w.as_ptr()), None);
                        if let Ok(item) = item {
                            let _ = dialog.SetFolder(&item);
                        }
                    }
                }
            }

            let _ = dialog.SetOptions(FOS_PATHMUSTEXIST | FOS_OVERWRITEPROMPT);

            if dialog.Show(Some(hwnd)).is_err() {
                return None;
            }

            let item: IShellItem = dialog.GetResult().ok()?;
            shell_item_to_path(&item)
        })();

        CoUninitialize();
        result
    }
}
