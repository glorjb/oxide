use async_trait::async_trait;
use oxide_protocol::{VoiceBackendKind, VoiceConfig};

use crate::error::{OxideError, OxideResult};

/// Unified Speech-to-Text trait supporting both local offline models (Whisper/ONNX)
/// and cloud/OpenAI-compatible APIs (Groq Whisper, OpenAI, Deepgram, custom).
#[async_trait]
pub trait SttProvider: Send + Sync {
    fn backend(&self) -> VoiceBackendKind;
    async fn transcribe(&self, audio_bytes: &[u8], mime_type: &str) -> OxideResult<String>;
}

/// Unified Text-to-Speech trait supporting both local voices (Kokoro/Piper/OS native)
/// and cloud/OpenAI-compatible APIs (ElevenLabs, OpenAI TTS, Cartesia, custom).
#[async_trait]
pub trait TtsProvider: Send + Sync {
    fn backend(&self) -> VoiceBackendKind;
    async fn synthesize(&self, text: &str, voice: &str) -> OxideResult<Vec<u8>>;
}

/// Validates voice configuration before persisting so malformed URLs or empty models
/// are caught immediately instead of failing mid-session.
pub fn validate_voice_config(cfg: &VoiceConfig) -> OxideResult<()> {
    if cfg.stt_model.trim().is_empty() {
        return Err(OxideError::Voice("STT model name cannot be empty".into()));
    }
    if cfg.tts_voice.trim().is_empty() {
        return Err(OxideError::Voice("TTS voice name cannot be empty".into()));
    }
    if cfg.stt_backend == VoiceBackendKind::CustomOpenAiCompatible
        && cfg.stt_endpoint.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err(OxideError::Voice(
            "Custom STT backend requires a non-empty endpoint URL".into(),
        ));
    }
    if cfg.tts_backend == VoiceBackendKind::CustomOpenAiCompatible
        && cfg.tts_endpoint.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err(OxideError::Voice(
            "Custom TTS backend requires a non-empty endpoint URL".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_custom_voice_without_endpoint() {
        let mut cfg = VoiceConfig::default();
        cfg.stt_backend = VoiceBackendKind::CustomOpenAiCompatible;
        assert!(validate_voice_config(&cfg).is_err());

        cfg.stt_endpoint = Some("http://127.0.0.1:8080/v1/audio/transcriptions".into());
        assert!(validate_voice_config(&cfg).is_ok());
    }
}
