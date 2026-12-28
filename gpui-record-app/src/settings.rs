use std::fs;
use std::path::{Path, PathBuf};

use crate::transcribe::LanguageMode;

pub const SETTINGS_FILE: &str = "settings.txt";
pub const LEGACY_SETTINGS_FILE: &str = "recordings/settings.txt";
pub const DEFAULT_NOTES_DIR: &str = "recordings";

/// Speech recognition engine used to transcribe recordings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechModel {
    /// AI4Bharat IndicConformer ML (fp32 ONNX via `ort`) — Malayalam / mixed speech.
    IndicConformerFp32,
    /// AI4Bharat IndicConformer ML (int8 ONNX via `ort`) — smaller, faster.
    IndicConformerInt8,
    /// Whisper small (GGML via `whisper-rs`) — English classes only.
    WhisperSmall,
}

impl SpeechModel {
    pub const ALL: [SpeechModel; 3] = [
        SpeechModel::IndicConformerFp32,
        SpeechModel::IndicConformerInt8,
        SpeechModel::WhisperSmall,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SpeechModel::IndicConformerFp32 => "IndicConformer fp32 (AI4Bharat)",
            SpeechModel::IndicConformerInt8 => "IndicConformer int8 (AI4Bharat)",
            SpeechModel::WhisperSmall => "Whisper small",
        }
    }

    pub fn from_setting(value: &str) -> Self {
        match value.trim() {
            "IndicConformerInt8" | "IndicConformer int8" | "int8" => SpeechModel::IndicConformerInt8,
            "WhisperSmall" | "Whisper small" | "whisper" => SpeechModel::WhisperSmall,
            // Legacy value from earlier builds.
            "IndicConformer" | "IndicConformerFp32" | "IndicConformer fp32" | "fp32" => {
                SpeechModel::IndicConformerFp32
            }
            _ => SpeechModel::IndicConformerFp32,
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            SpeechModel::IndicConformerFp32 => "IndicConformerFp32",
            SpeechModel::IndicConformerInt8 => "IndicConformerInt8",
            SpeechModel::WhisperSmall => "WhisperSmall",
        }
    }

    /// IndicConformer is Malayalam-only; Whisper small is English-only.
    pub fn supports(self, language: LanguageMode) -> bool {
        match self {
            SpeechModel::IndicConformerFp32 | SpeechModel::IndicConformerInt8 => {
                language != LanguageMode::English
            }
            SpeechModel::WhisperSmall => language == LanguageMode::English,
        }
    }
}

/// Everything the user can change on the Settings screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSettings {
    pub model: SpeechModel,
    pub language: LanguageMode,
    /// Exact cpal device name; `None` means "System default".
    pub microphone: Option<String>,
    /// Folder where new WAV/TXT notes are saved and Notes reads from.
    pub notes_dir: PathBuf,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            model: SpeechModel::IndicConformerFp32,
            language: LanguageMode::Malayalam,
            microphone: None,
            notes_dir: PathBuf::from(DEFAULT_NOTES_DIR),
        }
    }
}

impl AppSettings {
    /// Load the shared settings file, migrating the old `recordings/settings.txt`
    /// language value if this is the first run after the upgrade.
    pub fn load() -> Self {
        Self::load_from(Path::new(SETTINGS_FILE), Path::new(LEGACY_SETTINGS_FILE))
    }

    pub fn load_from(path: &Path, legacy_path: &Path) -> Self {
        let mut settings = Self::default();
        let content = fs::read_to_string(path)
            .ok()
            .or_else(|| fs::read_to_string(legacy_path).ok());
        if let Some(content) = content {
            settings.apply_text(&content);
        }
        settings.normalize();
        settings
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(Path::new(SETTINGS_FILE))
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(path, self.serialize())
    }

    fn apply_text(&mut self, text: &str) {
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "model" => self.model = SpeechModel::from_setting(value),
                "language" => self.language = LanguageMode::from_setting(value),
                "microphone" => self.microphone = (!value.is_empty()).then(|| value.to_string()),
                "notes_dir" => {
                    if !value.is_empty() {
                        self.notes_dir = PathBuf::from(value);
                    }
                }
                _ => {}
            }
        }
    }

    fn serialize(&self) -> String {
        format!(
            "model={}\nlanguage={}\nmicrophone={}\nnotes_dir={}\n",
            self.model.as_setting(),
            self.language.as_setting(),
            self.microphone.as_deref().unwrap_or(""),
            self.notes_dir.display()
        )
    }

    /// Keep model and language compatible: English uses Whisper small, while
    /// Malayalam and Malayalam + English always use IndicConformer.
    pub fn normalize(&mut self) {
        if !self.model.supports(self.language) {
            self.model = match self.language {
                LanguageMode::English => SpeechModel::WhisperSmall,
                LanguageMode::Malayalam | LanguageMode::MalayalamEnglish => {
                    SpeechModel::IndicConformerFp32
                }
            };
        }
        if self.notes_dir.as_os_str().is_empty() {
            self.notes_dir = PathBuf::from(DEFAULT_NOTES_DIR);
        }
    }
}

/// Resolve the saved microphone name to an index in the current device list.
pub fn select_device_index(devices: &[String], saved: Option<&str>) -> usize {
    saved
        .and_then(|name| devices.iter().position(|device| device == name))
        .unwrap_or(0)
}

/// Concrete engine and language configuration that transcription will use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptionPlan {
    IndicConformer { model_path: PathBuf },
    Whisper {
        model_path: PathBuf,
        language: Option<&'static str>,
    },
}

/// Root folders searched for downloaded model files (working dir, parent, exe dir).
pub fn default_model_roots() -> Vec<PathBuf> {
    let mut roots = vec![PathBuf::from("."), PathBuf::from("..")];
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
    {
        roots.push(exe_dir.clone());
        if let Some(parent) = exe_dir.parent() {
            roots.push(parent.to_path_buf());
        }
    }
    roots
}

/// Find an installed Whisper small model file for English classes.
pub fn find_whisper_model(roots: &[PathBuf]) -> Option<PathBuf> {
    let candidates = ["ggml-small.en.bin", "ggml-small.bin"];
    let subdirs = ["models/whisper", "models", ""];
    for file in candidates {
        for root in roots {
            for subdir in subdirs {
                let candidate = root.join(subdir).join(file);
                if candidate.is_file() {
                    return Some(candidate.canonicalize().unwrap_or(candidate));
                }
            }
        }
    }
    None
}

/// Whether Whisper small can be selected for `language` given installed model files.
/// Whisper small is English-only: Malayalam and Malayalam + English always use IndicConformer.
pub fn whisper_selectable_for_language(language: LanguageMode) -> bool {
    whisper_selectable_with_roots(&default_model_roots(), language)
}

/// Same as `whisper_selectable_for_language`, but searches only the given roots.
pub fn whisper_selectable_with_roots(roots: &[PathBuf], language: LanguageMode) -> bool {
    language == LanguageMode::English && find_whisper_model(roots).is_some()
}

/// Human-readable reason why Whisper small is unavailable for `language`.
pub fn whisper_unavailable_message(language: LanguageMode) -> String {
    match language {
        LanguageMode::Malayalam | LanguageMode::MalayalamEnglish => {
            "Whisper small is English-only. Malayalam and Malayalam + English use IndicConformer."
                .to_string()
        }
        LanguageMode::English => {
            "Whisper model file (`ggml-small.en.bin` or `ggml-small.bin`) not found in models/whisper/. Download it first (see README.md)."
                .to_string()
        }
    }
}

/// Validate that `model` can be used for `language` given the model files on disk.
/// Whisper small is only allowed for English and only when a model file is present.
pub fn validate_model_selection(
    roots: &[PathBuf],
    model: SpeechModel,
    language: LanguageMode,
) -> Result<(), String> {
    if !model.supports(language) {
        return Err(match language {
            LanguageMode::English => format!(
                "{} does not support English. Use Whisper small.",
                model.label()
            ),
            LanguageMode::Malayalam | LanguageMode::MalayalamEnglish => format!(
                "Whisper small is English-only; {} uses IndicConformer.",
                language.label()
            ),
        });
    }
    if model == SpeechModel::WhisperSmall && find_whisper_model(roots).is_none() {
        return Err(whisper_unavailable_message(language));
    }
    Ok(())
}

/// Turn the saved settings into the actual transcription backend.
pub fn transcription_plan(settings: &AppSettings) -> Result<TranscriptionPlan, String> {
    transcription_plan_with_roots(settings, &default_model_roots())
}

/// Same as `transcription_plan`, but searches only the given root folders
/// (used by tests to keep model discovery deterministic).
pub fn transcription_plan_with_roots(
    settings: &AppSettings,
    roots: &[PathBuf],
) -> Result<TranscriptionPlan, String> {
    let mut settings = settings.clone();
    settings.normalize();
    match settings.model {
        SpeechModel::IndicConformerFp32 | SpeechModel::IndicConformerInt8 => {
            let preferred = match settings.model {
                SpeechModel::IndicConformerInt8 => "model.int8.onnx",
                _ => "model.onnx",
            };
            let model_path = find_indic_model(roots, preferred).ok_or_else(|| {
                format!(
                    "IndicConformer model `{preferred}` not found. Download it into models/indicconformer-ml-onnx/ (see README.md)."
                )
            })?;
            Ok(TranscriptionPlan::IndicConformer { model_path })
        }
        SpeechModel::WhisperSmall => {
            let model_path = find_whisper_model(roots)
                .ok_or_else(|| whisper_unavailable_message(settings.language))?;
            Ok(TranscriptionPlan::Whisper {
                model_path,
                language: settings.language.whisper_language_code(),
            })
        }
    }
}

fn find_indic_model(roots: &[PathBuf], preferred: &str) -> Option<PathBuf> {
    let subdirs = ["models/indicconformer-ml-onnx", "models", ""];
    for root in roots {
        for subdir in subdirs {
            let candidate = root.join(subdir).join(preferred);
            if candidate.is_file() {
                return Some(candidate.canonicalize().unwrap_or(candidate));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_settings_roundtrip_through_file() {
        let dir = std::env::temp_dir().join("lecture-notes-settings-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.txt");
        let legacy = dir.join("recordings/settings.txt");

        let custom = AppSettings {
            model: SpeechModel::WhisperSmall,
            language: LanguageMode::English,
            microphone: Some("USB Microphone".to_string()),
            notes_dir: PathBuf::from("D:/lecture notes"),
        };
        custom.save_to(&path).unwrap();
        assert_eq!(AppSettings::load_from(&path, &legacy), custom);

        // Missing settings file falls back to defaults.
        let _ = fs::remove_file(&path);
        assert_eq!(AppSettings::load_from(&path, &legacy), AppSettings::default());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_language_setting_is_migrated() {
        let dir = std::env::temp_dir().join("lecture-notes-legacy-settings-test");
        let _ = fs::remove_dir_all(&dir);
        let legacy_dir = dir.join("recordings");
        fs::create_dir_all(&legacy_dir).unwrap();
        let path = dir.join("settings.txt");
        let legacy = legacy_dir.join("settings.txt");
        fs::write(&legacy, "language=Malayalam + English\n").unwrap();

        let loaded = AppSettings::load_from(&path, &legacy);
        assert_eq!(loaded.language, LanguageMode::MalayalamEnglish);
        assert_eq!(loaded.model, SpeechModel::IndicConformerFp32);
        assert_eq!(loaded.notes_dir, PathBuf::from("recordings"));

        // New settings file takes precedence over the legacy one.
        let mut updated = loaded.clone();
        updated.language = LanguageMode::English;
        updated.save_to(&path).unwrap();
        assert_eq!(
            AppSettings::load_from(&path, &legacy).language,
            LanguageMode::English
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn model_is_locked_to_class_language() {
        let mut settings = AppSettings {
            model: SpeechModel::IndicConformerFp32,
            language: LanguageMode::English,
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.model, SpeechModel::WhisperSmall);

        // Whisper small is never allowed for Malayalam or Malayalam + English,
        // even if a multilingual Whisper file is installed.
        for language in [LanguageMode::Malayalam, LanguageMode::MalayalamEnglish] {
            let mut settings = AppSettings {
                model: SpeechModel::WhisperSmall,
                language,
                ..Default::default()
            };
            settings.normalize();
            assert_eq!(settings.model, SpeechModel::IndicConformerFp32);
        }

        assert!(SpeechModel::IndicConformerFp32.supports(LanguageMode::Malayalam));
        assert!(SpeechModel::IndicConformerFp32.supports(LanguageMode::MalayalamEnglish));
        assert!(!SpeechModel::IndicConformerFp32.supports(LanguageMode::English));
        assert!(!SpeechModel::IndicConformerInt8.supports(LanguageMode::English));
        assert!(SpeechModel::WhisperSmall.supports(LanguageMode::English));
        assert!(!SpeechModel::WhisperSmall.supports(LanguageMode::Malayalam));
        assert!(!SpeechModel::WhisperSmall.supports(LanguageMode::MalayalamEnglish));
    }

    #[test]
    fn saved_microphone_selects_matching_device() {
        let devices = vec!["Mic A".to_string(), "Mic B".to_string(), "Mic C".to_string()];
        assert_eq!(select_device_index(&devices, None), 0);
        assert_eq!(select_device_index(&devices, Some("Mic B")), 1);
        // Unplugged saved device falls back to the first available one.
        assert_eq!(select_device_index(&devices, Some("Missing Mic")), 0);
    }

    #[test]
    fn each_setting_changes_the_transcription_plan() {
        let dir = std::env::temp_dir().join("lecture-notes-plan-test");
        let _ = fs::remove_dir_all(&dir);
        let whisper_dir = dir.join("models/whisper");
        let indic_dir = dir.join("models/indicconformer-ml-onnx");
        fs::create_dir_all(&whisper_dir).unwrap();
        fs::create_dir_all(&indic_dir).unwrap();
        fs::write(whisper_dir.join("ggml-small.bin"), b"dummy").unwrap();
        fs::write(whisper_dir.join("ggml-small.en.bin"), b"dummy").unwrap();
        fs::write(indic_dir.join("model.onnx"), b"dummy").unwrap();
        fs::write(indic_dir.join("model.int8.onnx"), b"dummy").unwrap();
        let roots = [dir.clone()];

        let mut base = AppSettings::default();
        base.model = SpeechModel::IndicConformerFp32;
        base.language = LanguageMode::Malayalam;

        assert_eq!(
            transcription_plan_with_roots(&base, &roots).unwrap(),
            TranscriptionPlan::IndicConformer {
                model_path: indic_dir.join("model.onnx").canonicalize().unwrap(),
            }
        );

        // Changing model to int8 changes the actual model file used.
        let mut indic_int8 = base.clone();
        indic_int8.model = SpeechModel::IndicConformerInt8;
        assert_eq!(
            transcription_plan_with_roots(&indic_int8, &roots).unwrap(),
            TranscriptionPlan::IndicConformer {
                model_path: indic_dir.join("model.int8.onnx").canonicalize().unwrap(),
            }
        );

        // Whisper small cannot be chosen for Malayalam or Malayalam + English;
        // normalization puts those languages back on IndicConformer fp32.
        let mut whisper_ml = base.clone();
        whisper_ml.model = SpeechModel::WhisperSmall;
        assert_eq!(
            transcription_plan_with_roots(&whisper_ml, &roots).unwrap(),
            transcription_plan_with_roots(&base, &roots).unwrap()
        );

        let mut whisper_mixed = whisper_ml.clone();
        whisper_mixed.language = LanguageMode::MalayalamEnglish;
        assert_eq!(
            transcription_plan_with_roots(&whisper_mixed, &roots).unwrap(),
            transcription_plan_with_roots(&base, &roots).unwrap()
        );

        // Only English uses Whisper small, forced to `en`.
        let mut whisper_en = whisper_ml.clone();
        whisper_en.language = LanguageMode::English;
        assert_eq!(
            transcription_plan_with_roots(&whisper_en, &roots).unwrap(),
            TranscriptionPlan::Whisper {
                model_path: whisper_dir.join("ggml-small.en.bin").canonicalize().unwrap(),
                language: Some("en"),
            }
        );

        // Choosing English while on IndicConformer falls back to Whisper.
        let mut indic_en = base.clone();
        indic_en.language = LanguageMode::English;
        assert_eq!(
            transcription_plan_with_roots(&indic_en, &roots).unwrap(),
            transcription_plan_with_roots(&whisper_en, &roots).unwrap()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn whisper_is_english_only_even_with_multilingual_model_file() {
        let dir = std::env::temp_dir().join("lecture-notes-whisper-language-test");
        let _ = fs::remove_dir_all(&dir);
        let whisper_dir = dir.join("models/whisper");
        let indic_dir = dir.join("models/indicconformer-ml-onnx");
        fs::create_dir_all(&whisper_dir).unwrap();
        fs::create_dir_all(&indic_dir).unwrap();
        fs::write(indic_dir.join("model.onnx"), b"dummy").unwrap();
        let roots = [dir.clone()];

        // Case 1: only the English-only model is installed.
        fs::write(whisper_dir.join("ggml-small.en.bin"), b"dummy").unwrap();
        assert_eq!(
            find_whisper_model(&roots),
            Some(whisper_dir.join("ggml-small.en.bin").canonicalize().unwrap())
        );
        assert!(validate_model_selection(&roots, SpeechModel::WhisperSmall, LanguageMode::English).is_ok());
        assert!(
            validate_model_selection(&roots, SpeechModel::WhisperSmall, LanguageMode::Malayalam)
                .is_err()
        );
        assert!(
            validate_model_selection(
                &roots,
                SpeechModel::WhisperSmall,
                LanguageMode::MalayalamEnglish
            )
            .is_err()
        );
        assert!(
            validate_model_selection(&roots, SpeechModel::IndicConformerFp32, LanguageMode::English)
                .is_err()
        );

        // Case 2: even with a multilingual Whisper file installed, Whisper small
        // stays unavailable for Malayalam and Malayalam + English.
        fs::write(whisper_dir.join("ggml-small.bin"), b"dummy").unwrap();
        for language in [LanguageMode::Malayalam, LanguageMode::MalayalamEnglish] {
            assert!(validate_model_selection(&roots, SpeechModel::WhisperSmall, language).is_err());
            assert!(!whisper_selectable_with_roots(&roots, language));
            let hand_edited = AppSettings {
                model: SpeechModel::WhisperSmall,
                language,
                ..Default::default()
            };
            assert_eq!(
                transcription_plan_with_roots(&hand_edited, &roots).unwrap(),
                TranscriptionPlan::IndicConformer {
                    model_path: indic_dir.join("model.onnx").canonicalize().unwrap(),
                }
            );
        }

        // Case 3: English prefers `ggml-small.en.bin` and falls back to `ggml-small.bin`.
        assert!(whisper_selectable_with_roots(&roots, LanguageMode::English));
        assert_eq!(
            transcription_plan_with_roots(
                &AppSettings {
                    language: LanguageMode::English,
                    ..Default::default()
                },
                &roots
            )
            .unwrap(),
            TranscriptionPlan::Whisper {
                model_path: whisper_dir.join("ggml-small.en.bin").canonicalize().unwrap(),
                language: Some("en"),
            }
        );
        let _ = fs::remove_file(whisper_dir.join("ggml-small.en.bin"));
        assert_eq!(
            find_whisper_model(&roots),
            Some(whisper_dir.join("ggml-small.bin").canonicalize().unwrap())
        );
        assert!(whisper_selectable_with_roots(&roots, LanguageMode::English));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_dir_setting_survives_restart() {
        let dir = std::env::temp_dir().join("lecture-notes-notesdir-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.txt");
        let legacy = dir.join("recordings/settings.txt");

        let mut settings = AppSettings::default();
        settings.notes_dir = PathBuf::from("D:/my custom notes");
        settings.save_to(&path).unwrap();

        // Simulate restart by loading from disk.
        let loaded = AppSettings::load_from(&path, &legacy);
        assert_eq!(loaded.notes_dir, PathBuf::from("D:/my custom notes"));
        let _ = fs::remove_dir_all(&dir);
    }
}
