use super::UpdateError;
use super::check::UpdateCheck;

pub(crate) fn should_auto_check(
    enabled: bool,
    last_check: i64,
    now: i64,
    interval_secs: i64,
) -> bool {
    if !enabled {
        return false;
    }
    if last_check <= 0 {
        return true;
    }
    now.saturating_sub(last_check) >= interval_secs
}

pub(crate) const AUTO_CHECK_INTERVAL_SECS: i64 = 24 * 60 * 60;

pub(crate) fn should_update_last_check(result: &Result<UpdateCheck, UpdateError>) -> bool {
    match result {
        Ok(_) => true,
        Err(UpdateError::Network(_)) => false,
        Err(_) => true,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/update/schedule.rs"]
mod tests;
