use crate::quiet::Quiet;
use async_trait::async_trait;
use oxide_protocol::{VoiceBackendKind, VoiceConfig};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use uuid::Uuid;

use crate::drivers::resolve_cli_binary;
use crate::error::{OxideError, OxideResult};

/// Unified Speech-to-Text trait supporting both local offline models (whisper.cpp)
/// and cloud/OpenAI-compatible APIs (Groq Whisper, Gemini, OpenAI, custom).
#[async_trait]
pub trait SttProvider: Send + Sync {
    fn backend(&self) -> VoiceBackendKind;
    async fn transcribe(&self, audio_bytes: &[u8], mime_type: &str) -> OxideResult<String>;
}

/// Unified Text-to-Speech trait supporting both local voices (Piper/Kokoro/OS native)
/// and cloud/OpenAI-compatible APIs (Gemini, ElevenLabs, OpenAI TTS, custom).
#[async_trait]
pub trait TtsProvider: Send + Sync {
    fn backend(&self) -> VoiceBackendKind;
    async fn synthesize(&self, text: &str, voice: &str) -> OxideResult<Vec<u8>>;
}

/// Read-only availability report for optional local voice binaries (zero RAM used).
#[derive(Debug, Clone, Serialize)]
pub struct LocalVoiceStatus {
    pub voice_dir: String,
    pub whisper_binary: Option<String>,
    pub whisper_model_found: bool,
    pub piper_binary: Option<String>,
    pub piper_model_found: bool,
}

struct TempFileGuard(PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Resolves an optional local binary from: explicit path -> `<oxide_home>/voice/<name>` -> PATH.
fn resolve_voice_binary(oxide_home: &Path, explicit: Option<&str>, names: &[&str]) -> Option<PathBuf> {
    if let Some(ep) = explicit.map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("http")) {
        let p = PathBuf::from(ep);
        if p.is_file() {
            return Some(p);
        }
    }
    let voice_dir = oxide_home.join("voice");
    for name in names {
        let with_ext = if cfg!(windows) {
            format!("{name}.exe")
        } else {
            (*name).to_string()
        };
        let local = voice_dir.join(&with_ext);
        if local.is_file() {
            return Some(local);
        }
        if let Some(found) = resolve_cli_binary(name) {
            return Some(found);
        }
    }
    None
}

fn resolve_whisper_model(oxide_home: &Path, model: &str) -> Option<PathBuf> {
    let m = model.trim();
    if m.is_empty() {
        return None;
    }
    let direct = PathBuf::from(m);
    if direct.is_file() {
        return Some(direct);
    }
    let voice_dir = oxide_home.join("voice");
    [
        voice_dir.join(m),
        voice_dir.join(format!("ggml-{m}.bin")),
        voice_dir.join(format!("{m}.bin")),
    ]
    .into_iter()
    .find(|candidate| candidate.is_file())
}

fn resolve_piper_model(oxide_home: &Path, voice: &str) -> Option<PathBuf> {
    let v = voice.trim();
    if v.is_empty() {
        return None;
    }
    let direct = PathBuf::from(v);
    if direct.is_file() {
        return Some(direct);
    }
    let voice_dir = oxide_home.join("voice");
    [voice_dir.join(v), voice_dir.join(format!("{v}.onnx"))]
        .into_iter()
        .find(|candidate| candidate.is_file())
}

pub fn probe_local_voice(oxide_home: &Path, cfg: &VoiceConfig) -> LocalVoiceStatus {
    let whisper_bin = resolve_voice_binary(
        oxide_home,
        cfg.stt_endpoint.as_deref(),
        &["whisper-cli", "whisper-cpp"],
    );
    let piper_bin = resolve_voice_binary(oxide_home, cfg.tts_endpoint.as_deref(), &["piper"]);
    LocalVoiceStatus {
        voice_dir: oxide_home.join("voice").display().to_string(),
        whisper_binary: whisper_bin.map(|p| p.display().to_string()),
        whisper_model_found: resolve_whisper_model(oxide_home, &cfg.stt_model).is_some(),
        piper_binary: piper_bin.map(|p| p.display().to_string()),
        piper_model_found: resolve_piper_model(oxide_home, &cfg.tts_voice).is_some(),
    }
}

/// On-demand `whisper.cpp` speech-to-text provider.
/// Spawns `whisper-cli` per request and exits immediately — zero RAM held when idle.
pub struct WhisperCppStt {
    oxide_home: PathBuf,
    model: String,
    endpoint: Option<String>,
}

impl WhisperCppStt {
    pub fn new(oxide_home: PathBuf, cfg: &VoiceConfig) -> Self {
        Self {
            oxide_home,
            model: cfg.stt_model.clone(),
            endpoint: cfg.stt_endpoint.clone(),
        }
    }

    pub fn build_args(model_path: &Path, wav_path: &Path) -> Vec<String> {
        vec![
            "-m".into(),
            model_path.display().to_string(),
            "-f".into(),
            wav_path.display().to_string(),
            "--no-timestamps".into(),
            "-nt".into(),
        ]
    }
}

#[async_trait]
impl SttProvider for WhisperCppStt {
    fn backend(&self) -> VoiceBackendKind {
        VoiceBackendKind::LocalWhisper
    }

    async fn transcribe(&self, audio_bytes: &[u8], _mime_type: &str) -> OxideResult<String> {
        if audio_bytes.is_empty() {
            return Err(OxideError::Voice("empty audio payload".into()));
        }
        let bin = resolve_voice_binary(
            &self.oxide_home,
            self.endpoint.as_deref(),
            &["whisper-cli", "whisper-cpp"],
        )
        .ok_or_else(|| {
            OxideError::Voice(format!(
                "whisper.cpp binary not found (install `whisper-cli` on PATH or place it in {})",
                self.oxide_home.join("voice").display()
            ))
        })?;
        let model_path = resolve_whisper_model(&self.oxide_home, &self.model).ok_or_else(|| {
            OxideError::Voice(format!(
                "whisper.cpp model `{}` not found in {}",
                self.model,
                self.oxide_home.join("voice").display()
            ))
        })?;

        let tmp_dir = self.oxide_home.join("tmp");
        tokio::fs::create_dir_all(&tmp_dir).await?;
        let wav_path = tmp_dir.join(format!("stt-{}.wav", Uuid::new_v4()));
        tokio::fs::write(&wav_path, audio_bytes).await?;
        let _guard = TempFileGuard(wav_path.clone());

        let args = Self::build_args(&model_path, &wav_path);
        let out = Command::new(&bin).quiet()
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output()
            .await?;

        if !out.status.success() {
            return Err(OxideError::Voice(format!(
                "whisper-cli failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        let text = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        Ok(text)
    }
}

/// On-demand `Piper` local text-to-speech provider.
/// Spawns `piper` per utterance and exits immediately — zero RAM held when idle.
pub struct PiperTts {
    oxide_home: PathBuf,
    endpoint: Option<String>,
}

impl PiperTts {
    pub fn new(oxide_home: PathBuf, cfg: &VoiceConfig) -> Self {
        Self {
            oxide_home,
            endpoint: cfg.tts_endpoint.clone(),
        }
    }

    pub fn build_args(model_path: &Path, out_wav: &Path) -> Vec<String> {
        vec![
            "--model".into(),
            model_path.display().to_string(),
            "--output_file".into(),
            out_wav.display().to_string(),
        ]
    }
}

#[async_trait]
impl TtsProvider for PiperTts {
    fn backend(&self) -> VoiceBackendKind {
        VoiceBackendKind::LocalPiper
    }

    async fn synthesize(&self, text: &str, voice: &str) -> OxideResult<Vec<u8>> {
        let clean = text.trim();
        if clean.is_empty() {
            return Err(OxideError::Voice("TTS text cannot be empty".into()));
        }
        let bin = resolve_voice_binary(&self.oxide_home, self.endpoint.as_deref(), &["piper"])
            .ok_or_else(|| {
                OxideError::Voice(format!(
                    "Piper binary not found (install `piper` on PATH or place it in {})",
                    self.oxide_home.join("voice").display()
                ))
            })?;
        let model_path = resolve_piper_model(&self.oxide_home, voice).ok_or_else(|| {
            OxideError::Voice(format!(
                "Piper voice model `{voice}.onnx` not found in {}",
                self.oxide_home.join("voice").display()
            ))
        })?;

        let tmp_dir = self.oxide_home.join("tmp");
        tokio::fs::create_dir_all(&tmp_dir).await?;
        let wav_path = tmp_dir.join(format!("tts-{}.wav", Uuid::new_v4()));
        let _guard = TempFileGuard(wav_path.clone());

        let args = Self::build_args(&model_path, &wav_path);
        let mut child = Command::new(&bin).quiet()
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(clean.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
            let _ = stdin.shutdown().await;
        }

        let out = child.wait_with_output().await?;
        if !out.status.success() {
            return Err(OxideError::Voice(format!(
                "piper failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        let bytes = tokio::fs::read(&wav_path).await?;
        Ok(bytes)
    }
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
        let mut cfg = VoiceConfig { stt_backend: VoiceBackendKind::CustomOpenAiCompatible, ..Default::default() };
        assert!(validate_voice_config(&cfg).is_err());

        cfg.stt_endpoint = Some("http://127.0.0.1:8080/v1/audio/transcriptions".into());
        assert!(validate_voice_config(&cfg).is_ok());
    }

    #[tokio::test]
    async fn whisper_and_piper_stay_optional_with_clear_args_and_zero_ram_probe() {
        let dir = std::env::temp_dir().join(format!("oxide-voice-{}", Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("voice")).unwrap();
        let cfg = VoiceConfig::default();

        let status = probe_local_voice(&dir, &cfg);
        assert!(!status.whisper_model_found);
        assert!(!status.piper_model_found);

        let w_args = WhisperCppStt::build_args(Path::new("ggml-base.en.bin"), Path::new("in.wav"));
        assert_eq!(w_args, vec!["-m", "ggml-base.en.bin", "-f", "in.wav", "--no-timestamps", "-nt"]);

        let p_args = PiperTts::build_args(Path::new("en_US-lessac.onnx"), Path::new("out.wav"));
        assert_eq!(p_args, vec!["--model", "en_US-lessac.onnx", "--output_file", "out.wav"]);

        let stt = WhisperCppStt::new(dir.clone(), &cfg);
        assert_eq!(stt.backend(), VoiceBackendKind::LocalWhisper);
        assert!(stt.transcribe(b"RIFF", "audio/wav").await.is_err());

        let tts = PiperTts::new(dir.clone(), &cfg);
        assert_eq!(tts.backend(), VoiceBackendKind::LocalPiper);
        assert!(tts.synthesize("hello", "en_US-lessac").await.is_err());

        let _ = std::fs::remove_dir_all(dir);
    }
}
