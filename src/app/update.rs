use crate::update::check::UpdateCheck;
use crate::update::schedule::{
    AUTO_CHECK_INTERVAL_SECS, should_auto_check, should_update_last_check,
};
use crate::update::worker::UpdateOutcome;
use crate::update::{UpdateError, Version};

use super::{App, state};

fn now_unix() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

impl App {
    pub(super) fn maybe_start_auto_update_check(&self) {
        let config = &self.model.config;
        if !should_auto_check(
            config.update_check_enabled,
            config.last_update_check,
            now_unix(),
            AUTO_CHECK_INTERVAL_SECS,
        ) {
            return;
        }
        tracing::debug!("자동 업데이트 확인을 시작합니다");
        self.services.request_update_check(Version::current());
    }

    pub(super) fn handle_update_result(&mut self) {
        let outcomes = self.services.drain_update_results();
        for outcome in outcomes {
            match outcome {
                UpdateOutcome::Check(result) => self.handle_update_check_result(result),
                UpdateOutcome::Download(result) => self.handle_update_download_result(result),
            }
        }
    }

    fn handle_update_check_result(&mut self, result: Result<UpdateCheck, UpdateError>) {
        let new_last_check = should_update_last_check(&result).then(now_unix);
        let effects = self
            .model
            .update(state::AppAction::UpdateCheckSettled(new_last_check));
        self.run_effects(effects);

        match result {
            Ok(UpdateCheck::UpToDate) => {
                tracing::debug!("업데이트 확인 결과: 최신 버전입니다");
            }
            Ok(UpdateCheck::Available(update)) => {
                tracing::info!("새 버전을 사용할 수 있습니다: {}", update.version);
            }
            Ok(UpdateCheck::Unsupported { version, reason }) => {
                tracing::warn!(
                    "새 버전 {version}이(가) 있지만 자동 업데이트를 지원하지 않습니다: {reason}"
                );
            }
            Err(error) => {
                tracing::warn!("업데이트 확인 실패: {error}");
            }
        }
    }

    fn handle_update_download_result(
        &mut self,
        result: Result<crate::update::download::StagedUpdate, UpdateError>,
    ) {
        match result {
            Ok(staged) => {
                tracing::info!(
                    "업데이트 파일을 내려받아 검증했습니다: {}",
                    staged.path().display()
                );
            }
            Err(error) => {
                tracing::warn!("업데이트 다운로드 실패: {error}");
            }
        }
    }
}
