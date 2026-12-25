use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lunahook_rs::params::HookType;
use lunahook_rs::protocol::{MESSAGE_SIZE, TEXT_BUFFER_SIZE};

use super::super::pipe_client::{Notification, PipeError, PipeServer, TextNotification};
use super::super::text_bridge::{HookSource, HookText, LeadBytes};
use super::super::{Arch, HookFiles, dll_path, inject, inject32_helper_path};
use super::{EventSlot, HookEvent, SessionShared, push_event};
use crate::logging::LUNAHOOK_TARGET;

const MAX_NOTIFICATION_OVERHEAD: usize = MESSAGE_SIZE * 2;

struct InjectedGuard {
    pid: u32,
    arch: Arch,
    module: Option<u64>,
}

impl InjectedGuard {
    fn armed(pid: u32, arch: Arch, module: u64) -> Self {
        Self {
            pid,
            arch,
            module: Some(module),
        }
    }

    fn disarm(mut self) {
        self.module = None;
    }
}

impl Drop for InjectedGuard {
    fn drop(&mut self) {
        let Some(module) = self.module.take() else {
            return;
        };
        let result = match self.arch {
            Arch::X64 => unsafe { inject::uninject_same_bitness(self.pid, module) },
            Arch::X86 => inject::uninject_via_helper(&inject32_helper_path(), self.pid, module),
        };
        if let Err(error) = result {
            tracing::warn!(
                pid = self.pid,
                "인젝션 실패 정리(uninject)에 실패했습니다: {error}"
            );
        }
    }
}

struct SetupError {
    message: String,
    suppress_if_stopped: bool,
}

impl SetupError {
    fn always(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            suppress_if_stopped: false,
        }
    }

    fn unless_stopped(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            suppress_if_stopped: true,
        }
    }
}

pub(super) fn run_session(
    pid: u32,
    process_name: String,
    shared: &Arc<SessionShared>,
    events: &EventSlot,
    hwnd_raw: usize,
    message: u32,
) {
    tracing::info!(target: LUNAHOOK_TARGET, "attach 시작: pid={pid} process={process_name}");
    let (arch, server) = match attach_and_handshake(pid, shared, &|| {
        push_event(events, hwnd_raw, message, HookEvent::UpdatingFiles);
    }) {
        Ok(value) => value,
        Err(error) => {
            tracing::info!(target: LUNAHOOK_TARGET, "attach 실패: pid={pid} {}", error.message);
            if !error.suppress_if_stopped || !shared.is_stopped() {
                push_event(
                    events,
                    hwnd_raw,
                    message,
                    HookEvent::AttachFailed {
                        pid,
                        error: error.message,
                    },
                );
            }
            return;
        }
    };

    let exe_sha256 = super::super::compute_exe_digest(pid);
    push_event(
        events,
        hwnd_raw,
        message,
        HookEvent::Attached {
            pid,
            arch,
            process_name,
            exe_sha256,
        },
    );

    run_notification_loop(pid, &server, shared, events, hwnd_raw, message);

    let by_user = shared.is_stopped();
    tracing::info!(
        target: LUNAHOOK_TARGET,
        "세션 종료: pid={pid} {}",
        if by_user {
            "사용자 중지"
        } else {
            "연결 끊김"
        }
    );
    drop(server);
    shared.connected.store(false, Ordering::Release);
    *shared.server_slot() = None;
    if !by_user {
        push_event(
            events,
            hwnd_raw,
            message,
            HookEvent::Detached {
                pid,
                by_user: false,
            },
        );
    }
}

fn attach_and_handshake(
    pid: u32,
    shared: &Arc<SessionShared>,
    on_file_update: &dyn Fn(),
) -> Result<(Arch, Arc<PipeServer>), SetupError> {
    let process =
        inject::hold_process(pid).map_err(|error| SetupError::always(error.to_string()))?;
    let arch = unsafe { inject::detect_arch(pid) }
        .map_err(|error| SetupError::always(error.to_string()))?;
    let hook_files = HookFiles::beside_app()
        .ensure(&shared.stop, on_file_update)
        .map_err(|error| SetupError::unless_stopped(error.to_string()))?;
    let dll = dll_path(arch);
    if !dll.is_file() {
        return Err(SetupError::always(format!(
            "후킹 DLL이 없습니다: {}",
            dll.display()
        )));
    }

    let guard = inject_target(pid, arch, &dll).map_err(SetupError::always)?;
    drop(hook_files);
    drop(process);

    let server = match PipeServer::create(pid) {
        Ok(server) => Arc::new(server),
        Err(error @ PipeError::Create(_)) => return Err(SetupError::always(error.to_string())),
        Err(PipeError::ConnectTimeout) => {
            return Err(SetupError::always(
                "게임이 후킹 DLL에 접속하지 않았습니다 (접속 대기 제한 시간 초과)".to_string(),
            ));
        }
        Err(_) => {
            return Err(SetupError::always(
                "게임이 후킹 DLL에 접속하지 않았습니다".to_string(),
            ));
        }
    };
    *shared.server_slot() = Some(Arc::clone(&server));

    if let Err(error) = server.wait_connect() {
        server.cancel_pending();
        *shared.server_slot() = None;
        let message = match error {
            PipeError::ConnectTimeout => {
                "게임이 후킹 DLL에 접속하지 않았습니다 (접속 대기 제한 시간 초과)".to_string()
            }
            other => format!("게임이 후킹 DLL에 접속하지 않았습니다: {other}"),
        };
        return Err(SetupError::unless_stopped(message));
    }
    shared.connected.store(true, Ordering::Release);

    let cwd = match server.handshake() {
        Ok(cwd) => cwd,
        Err(error) => {
            server.cancel_pending();
            shared.connected.store(false, Ordering::Release);
            *shared.server_slot() = None;
            return Err(SetupError::unless_stopped(error.to_string()));
        }
    };
    tracing::info!(pid, ?arch, %cwd, "후킹 세션 연결됨");
    tracing::info!(target: LUNAHOOK_TARGET, "핸드셰이크 완료: pid={pid} arch={arch:?} dll cwd={cwd}");
    debug_assert_eq!(server.pid(), pid);

    guard.disarm();
    Ok((arch, server))
}

fn inject_target(pid: u32, arch: Arch, dll: &Path) -> Result<InjectedGuard, String> {
    let module = match arch {
        Arch::X64 => unsafe { inject::inject_same_bitness(pid, dll) },
        Arch::X86 => inject::inject_via_helper(&inject32_helper_path(), pid, dll),
    }
    .map_err(|error| error.to_string())?;
    Ok(InjectedGuard::armed(pid, arch, module))
}

fn run_notification_loop(
    pid: u32,
    server: &PipeServer,
    shared: &Arc<SessionShared>,
    events: &EventSlot,
    hwnd_raw: usize,
    message: u32,
) {
    let mut buffer = vec![0u8; TEXT_BUFFER_SIZE + MAX_NOTIFICATION_OVERHEAD];
    let mut lead_bytes = LeadBytes::default();
    loop {
        if shared.is_stopped() {
            break;
        }
        let Some(notification) = server.read_notification(&mut buffer) else {
            break;
        };
        handle_notification(
            pid,
            notification,
            &mut lead_bytes,
            shared,
            events,
            hwnd_raw,
            message,
        );
    }
}

fn handle_notification(
    pid: u32,
    notification: Notification,
    lead_bytes: &mut LeadBytes,
    shared: &SessionShared,
    events: &EventSlot,
    hwnd_raw: usize,
    message: u32,
) {
    match notification {
        Notification::Text(text) => {
            handle_text_notification(text, lead_bytes, events, hwnd_raw, message)
        }
        Notification::EngineDetected(engine_name) => {
            tracing::info!(%engine_name, "게임 엔진 탐지");
            tracing::info!(target: LUNAHOOK_TARGET, "엔진 탐지: {engine_name}");
            push_event(
                events,
                hwnd_raw,
                message,
                HookEvent::EngineDetected(engine_name),
            );
        }
        Notification::FoundHook(found) => {
            tracing::info!(
                address = found.hook_address,
                flags = found.hook_type_flags,
                text = %found.text,
                "후보 후크 발견"
            );
            tracing::info!(
                target: LUNAHOOK_TARGET,
                "후보 발견: @{:x} flags={:x} {}",
                found.hook_address,
                found.hook_type_flags,
                found.text
            );
            let generation = shared.search_generation.load(Ordering::Acquire);
            push_event(
                events,
                hwnd_raw,
                message,
                HookEvent::FoundHook { found, generation },
            );
        }
        Notification::Info {
            warning,
            message: info_message,
        } => {
            if warning {
                tracing::warn!(pid, "DLL 경고: {info_message}");
            } else {
                tracing::info!(pid, "DLL: {info_message}");
            }
            tracing::info!(
                target: LUNAHOOK_TARGET,
                "[dll{}] {info_message}",
                if warning { " 경고" } else { "" }
            );
            push_event(events, hwnd_raw, message, HookEvent::Info(info_message));
        }
        Notification::Removed(address) => {
            tracing::debug!(address, "후크 제거 통지");
            tracing::info!(target: LUNAHOOK_TARGET, "후크 제거: @{address:x}");
        }
        Notification::Inserting { address, hook_code } => {
            tracing::debug!(address, "후크 설치 진행");
            tracing::info!(target: LUNAHOOK_TARGET, "후크 설치: {hook_code} @{address:x}");
            push_event(
                events,
                hwnd_raw,
                message,
                HookEvent::HookInserted { address, hook_code },
            );
        }
        Notification::Ignored(kind) => tracing::trace!(kind, "무시된 알림"),
    }
}

fn handle_text_notification(
    text: TextNotification,
    lead_bytes: &mut LeadBytes,
    events: &EventSlot,
    hwnd_raw: usize,
    message: u32,
) {
    let received_at = std::time::Instant::now();
    tracing::trace!(
        pid = text.process_id,
        address = text.hook_address,
        name = %text.hook_name,
        ctx2 = text.thread_ctx2,
        "텍스트 수신"
    );
    let source = HookSource {
        address: text.thread_addr,
        context: text.thread_ctx,
        subcontext: text.thread_ctx2,
    };
    let decoded = lead_bytes.decode(
        source,
        text.hook_type_flags,
        text.detected_codepage as u16,
        &text.payload,
    );
    if decoded.is_empty() {
        return;
    }
    if crate::hook::is_selected_text_source(source) {
        tracing::info!(
            target: LUNAHOOK_TARGET,
            "[text @{:x} t={:x} ctx={:x} ctx2={:x} {}]{decoded}",
            text.hook_address,
            text.hook_type_flags,
            source.context,
            source.subcontext,
            text.hook_name,
        );
    }
    push_event(
        events,
        hwnd_raw,
        message,
        HookEvent::Text {
            text: HookText {
                source,
                hook_name: text.hook_name,
                text: decoded,
                full_string: HookType::from_bits_truncate(text.hook_type_flags)
                    .contains(HookType::FULL_STRING),
            },
            received_at,
        },
    );
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/worker/session.rs"]
mod tests;
