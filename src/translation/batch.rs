use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(not(server_private), allow(dead_code))]
pub enum BatchError {
    #[error("사용자가 취소했습니다.")]
    Cancelled,
    #[error("{0}")]
    Engine(String),
    #[error("{0}")]
    Transport(String),
}

pub trait BatchTranslator: Send + Sync {
    fn translate(
        &self,
        lines: &[Arc<str>],
        cancelled: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Vec<Option<String>>, BatchError>;
}
