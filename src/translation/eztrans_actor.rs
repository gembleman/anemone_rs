use super::{EzTransTranslator, Language, TranslationError, TranslationResult};
use std::sync::{Mutex, OnceLock, mpsc};

static EZTRANS_INITIALIZATION_GATE: OnceLock<Mutex<()>> = OnceLock::new();

pub(super) fn eztrans_initialization_gate() -> &'static Mutex<()> {
    EZTRANS_INITIALIZATION_GATE.get_or_init(|| Mutex::new(()))
}

struct EzTransState {
    engine: Option<EzTransTranslator>,
    loaded_paths: Option<(String, String)>,
}

impl EzTransState {
    fn new() -> Self {
        Self {
            engine: None,
            loaded_paths: None,
        }
    }

    fn init(&mut self, dictionary_path: &str, ehnd_path: &str) -> Result<(), String> {
        if let Some((loaded_dictionary, loaded_ehnd)) = &self.loaded_paths {
            if loaded_dictionary == dictionary_path
                && loaded_ehnd == ehnd_path
                && self.engine.is_some()
            {
                return Ok(());
            }
            self.engine = None;
            self.loaded_paths = None;
        }
        let _gate = eztrans_initialization_gate()
            .lock()
            .map_err(|_| "EzTrans 초기화 잠금이 손상되었습니다".to_string())?;
        let engine = EzTransTranslator::new(dictionary_path, ehnd_path)?;
        self.engine = Some(engine);
        self.loaded_paths = Some((dictionary_path.to_string(), ehnd_path.to_string()));
        Ok(())
    }
}

enum EzTransCommand {
    Init {
        dictionary_path: String,
        ehnd_path: String,
        response: mpsc::Sender<Result<(), String>>,
    },
    Translate {
        text: String,
        source: Language,
        target: Language,
        response: mpsc::Sender<TranslationResult>,
    },
}

struct EzTransActor {
    sender: mpsc::Sender<EzTransCommand>,
}

impl EzTransActor {
    fn spawn() -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel();
        std::thread::Builder::new()
            .name("anemone-eztrans".into())
            .spawn(move || {
                let mut state = EzTransState::new();
                while let Ok(command) = receiver.recv() {
                    match command {
                        EzTransCommand::Init {
                            dictionary_path,
                            ehnd_path,
                            response,
                        } => {
                            let _ = response.send(state.init(&dictionary_path, &ehnd_path));
                        }
                        EzTransCommand::Translate {
                            text,
                            source,
                            target,
                            response,
                        } => {
                            let result = state
                                .engine
                                .as_mut()
                                .ok_or(TranslationError::EngineNotInitialized("EzTrans"))
                                .and_then(|engine| engine.translate(&text, source, target));
                            let _ = response.send(result);
                        }
                    }
                }
            })
            .map_err(|error| format!("EzTrans 전용 스레드 시작 실패: {error}"))?;
        Ok(Self { sender })
    }

    fn init(&self, dictionary_path: &str, ehnd_path: &str) -> Result<(), String> {
        let (response, receiver) = mpsc::channel();
        self.sender
            .send(EzTransCommand::Init {
                dictionary_path: dictionary_path.to_string(),
                ehnd_path: ehnd_path.to_string(),
                response,
            })
            .map_err(|_| "EzTrans 전용 스레드가 종료되었습니다".to_string())?;
        receiver
            .recv()
            .map_err(|_| "EzTrans 초기화 응답을 받지 못했습니다".to_string())?
    }

    fn translate(&self, text: &str, source: Language, target: Language) -> TranslationResult {
        let (response, receiver) = mpsc::channel();
        self.sender
            .send(EzTransCommand::Translate {
                text: text.to_string(),
                source,
                target,
                response,
            })
            .map_err(|_| TranslationError::Engine("EzTrans 전용 스레드가 종료되었습니다".into()))?;
        receiver
            .recv()
            .map_err(|_| TranslationError::Engine("EzTrans 번역 응답을 받지 못했습니다".into()))?
    }
}

static EZTRANS_ACTOR: OnceLock<Result<EzTransActor, String>> = OnceLock::new();

fn eztrans_actor() -> Result<&'static EzTransActor, String> {
    EZTRANS_ACTOR
        .get_or_init(EzTransActor::spawn)
        .as_ref()
        .map_err(String::clone)
}

pub fn prepare_eztrans(dictionary_path: &str, ehnd_path: &str) -> Result<(), String> {
    eztrans_actor()?.init(dictionary_path, ehnd_path)
}

pub fn translate_with_eztrans(text: &str, source: Language, target: Language) -> TranslationResult {
    match eztrans_actor() {
        Ok(actor) => actor.translate(text, source, target),
        Err(error) => Err(TranslationError::Engine(error)),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/translation/eztrans_actor.rs"]
mod tests;
