use crate::hook::HookRequest;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum HookInstallError {
    InstallRequest,
    RemoveRequest,
}

pub(super) fn queue_hook_replacement<F>(
    hook_param: Box<lunahook_rs::params::RawHookParam>,
    previous: Option<u64>,
    mut request: F,
) -> std::result::Result<u64, HookInstallError>
where
    F: FnMut(HookRequest) -> std::result::Result<(), ()>,
{
    let address = hook_param.address;
    request(HookRequest::NewHook(hook_param)).map_err(|_| HookInstallError::InstallRequest)?;
    if let Some(previous) = previous.filter(|previous| *previous != address)
        && request(HookRequest::RemoveHook(previous)).is_err()
    {
        return Err(HookInstallError::RemoveRequest);
    }
    Ok(address)
}

#[cfg(test)]
#[path = "../../../tests/unit/dialogs/hook_find/install.rs"]
mod tests;
