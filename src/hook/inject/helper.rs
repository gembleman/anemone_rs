use std::path::Path;

use super::InjectError;

pub fn inject_via_helper(helper: &Path, pid: u32, dll_path: &Path) -> Result<u64, InjectError> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !helper.is_file() {
        return Err(InjectError::Helper(format!(
            "{} 파일이 없습니다",
            helper.display()
        )));
    }
    let output = std::process::Command::new(helper)
        .arg(pid.to_string())
        .arg(dll_path)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| InjectError::Helper(error.to_string()))?;

    parse_inject_output(&output)
}

fn parse_inject_output(output: &std::process::Output) -> Result<u64, InjectError> {
    if output.status.success() {
        let module = String::from_utf8_lossy(&output.stdout);
        return module.trim().parse::<u64>().map_err(|error| {
            InjectError::Helper(format!("모듈 핸들 출력이 잘못되었습니다: {error}"))
        });
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    let detail = detail.trim();
    if detail.is_empty() {
        return Err(InjectError::Helper(format!(
            "exit code {}",
            output.status.code().unwrap_or(-1)
        )));
    }
    Err(InjectError::Helper(detail.to_string()))
}

pub fn uninject_via_helper(helper: &Path, pid: u32, module: u64) -> Result<(), InjectError> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if !helper.is_file() {
        return Err(InjectError::Helper(format!(
            "{} 파일이 없습니다",
            helper.display()
        )));
    }
    let module = u32::try_from(module)
        .map_err(|_| InjectError::Helper("x86 모듈 핸들이 범위를 벗어났습니다".to_string()))?;
    let output = std::process::Command::new(helper)
        .arg("--uninject")
        .arg(pid.to_string())
        .arg(module.to_string())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| InjectError::Helper(error.to_string()))?;

    parse_uninject_output(&output)
}

fn parse_uninject_output(output: &std::process::Output) -> Result<(), InjectError> {
    if output.status.success() {
        return Ok(());
    }
    let detail = String::from_utf8_lossy(&output.stderr);
    let detail = detail.trim();
    if detail.is_empty() {
        return Err(InjectError::Helper(format!(
            "uninject exit code {}",
            output.status.code().unwrap_or(-1)
        )));
    }
    Err(InjectError::Helper(detail.to_string()))
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/inject/helper.rs"]
mod tests;
