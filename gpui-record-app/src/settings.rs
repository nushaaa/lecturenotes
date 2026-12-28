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
    /// Whisper small (GGML via `whisper-rs`) — uses the chosen class language.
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

    /// IndicConformer is a Malayalam-only model; English classes need Whisper.
    pub fn supports(self, language: LanguageMode) -> bool {
        match self {
            SpeechModel::IndicConformerFp32 | SpeechModel::IndicConformerInt8 => {
                language != LanguageMode::English
            }
            SpeechModel::WhisperSmall => true,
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

    /// Keep model and language compatible (English requires Whisper).
    pub fn normalize(&mut self) {
        if !self.model.supports(self.language) {
            self.model = SpeechModel::WhisperSmall;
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

/// Whether a Whisper model filename supports the given class language.
/// English-only exports (`.en` in the filename, e.g. `ggml-small.en.bin`) only support
/// English. Multilingual exports (e.g. `ggml-small.bin`) support all languages.
pub fn whisper_file_supports_language(file_name: &str, language: LanguageMode) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let english_only = lower.contains(".en.");
    match language {
        LanguageMode::English => true,
        LanguageMode::Malayalam | LanguageMode::MalayalamEnglish => !english_only,
    }
}

/// Find an installed Whisper model file that supports `language`.
/// Never returns an English-only model file for Malayalam or mixed classes.
pub fn find_whisper_model_for_language(
    roots: &[PathBuf],
    language: LanguageMode,
) -> Option<PathBuf> {
    let candidates: &[&str] = match language {
        LanguageMode::English => &["ggml-small.en.bin", "ggml-small.bin"],
        LanguageMode::Malayalam | LanguageMode::MalayalamEnglish => &["ggml-small.bin"],
    };
    let subdirs = ["models/whisper", "models", ""];
    for file in candidates {
        if !whisper_file_supports_language(file, language) {
            continue;
        }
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
pub fn whisper_selectable_for_language(language: LanguageMode) -> bool {
    find_whisper_model_for_language(&default_model_roots(), language).is_some()
}

/// Human-readable reason why Whisper small is unavailable for `language`.
pub fn whisper_unavailable_message(language: LanguageMode) -> String {
    match language {
        LanguageMode::Malayalam | LanguageMode::MalayalamEnglish => format!(
            "Whisper small needs a multilingual model (`ggml-small.bin`) for {}. `ggml-small.en.bin` is English-only. Download `ggml-small.bin` into models/whisper/ to enable it.",
            language.label()
        ),
        LanguageMode::English => {
            "Whisper model file (`ggml-small.en.bin` or `ggml-small.bin`) not found in models/whisper/. Download it first (see README.md)."
                .to_string()
        }
    }
}

/// Validate that `model` can be used for `language` given the model files on disk.
/// Whisper small is only allowed when a model file supporting `language` is present.
pub fn validate_model_selection(
    roots: &[PathBuf],
    model: SpeechModel,
    language: LanguageMode,
) -> Result<(), String> {
    if !model.supports(language) {
        return Err(format!(
            "{} does not support {}. Choose Malayalam or Malayalam + English, or use Whisper small.",
            model.label(),
            language.label()
        ));
    }
    if model == SpeechModel::WhisperSmall
        && find_whisper_model_for_language(roots, language).is_none()
    {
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
            let model_path = find_whisper_model_for_language(roots, settings.language)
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
    fn english_language_requires_whisper_model() {
        let mut settings = AppSettings {
            model: SpeechModel::IndicConformerFp32,
            language: LanguageMode::English,
            ..Default::default()
        };
        settings.normalize();
        assert_eq!(settings.model, SpeechModel::WhisperSmall);
        assert!(SpeechModel::IndicConformerFp32.supports(LanguageMode::Malayalam));
        assert!(SpeechModel::IndicConformerFp32.supports(LanguageMode::MalayalamEnglish));
        assert!(!SpeechModel::IndicConformerFp32.supports(LanguageMode::English));
        assert!(!SpeechModel::IndicConformerInt8.supports(LanguageMode::English));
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

        // Changing only the model to Whisper switches engine and uses `ml`.
        let mut whisper_ml = base.clone();
        whisper_ml.model = SpeechModel::WhisperSmall;
        assert_eq!(
            transcription_plan_with_roots(&whisper_ml, &roots).unwrap(),
            TranscriptionPlan::Whisper {
                model_path: whisper_dir.join("ggml-small.bin").canonicalize().unwrap(),
                language: Some("ml"),
            }
        );

        // Changing only the language changes the Whisper language code.
        let mut whisper_mixed = whisper_ml.clone();
        whisper_mixed.language = LanguageMode::MalayalamEnglish;
        assert_eq!(
            transcription_plan_with_roots(&whisper_mixed, &roots).unwrap(),
            TranscriptionPlan::Whisper {
                model_path: whisper_dir.join("ggml-small.bin").canonicalize().unwrap(),
                language: None,
            }
        );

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
    fn whisper_model_file_must_support_chosen_language() {
        assert!(!whisper_file_supports_language("ggml-small.en.bin", LanguageMode::Malayalam));
        assert!(!whisper_file_supports_language("ggml-small.en.bin", LanguageMode::MalayalamEnglish));
        assert!(whisper_file_supports_language("ggml-small.en.bin", LanguageMode::English));
        assert!(whisper_file_supports_language("ggml-small.bin", LanguageMode::English));
        assert!(whisper_file_supports_language("ggml-small.bin", LanguageMode::Malayalam));
        assert!(whisper_file_supports_language("ggml-small.bin", LanguageMode::MalayalamEnglish));

        let dir = std::env::temp_dir().join("lecture-notes-whisper-language-test");
        let _ = fs::remove_dir_all(&dir);
        let whisper_dir = dir.join("models/whisper");
        fs::create_dir_all(&whisper_dir).unwrap();
        let roots = [dir.clone()];

        // Case 1: only the English-only model is installed.
        fs::write(whisper_dir.join("ggml-small.en.bin"), b"dummy").unwrap();
        assert_eq!(
            find_whisper_model_for_language(&roots, LanguageMode::English),
            Some(whisper_dir.join("ggml-small.en.bin").canonicalize().unwrap())
        );
        assert_eq!(find_whisper_model_for_language(&roots, LanguageMode::Malayalam), None);
        assert_eq!(
            find_whisper_model_for_language(&roots, LanguageMode::MalayalamEnglish),
            None
        );
        // UI selection guard: Whisper small is only selectable for English here.
        assert!(validate_model_selection(&roots, SpeechModel::WhisperSmall, LanguageMode::English).is_ok());
        assert!(validate_model_selection(&roots, SpeechModel::WhisperSmall, LanguageMode::Malayalam).is_err());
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

        // Even a hand-edited settings.txt asking for Whisper + Malayalam must not use `.en.bin`.
        let ml_whisper = AppSettings {
            model: SpeechModel::WhisperSmall,
            language: LanguageMode::Malayalam,
            ..Default::default()
        };
        assert!(transcription_plan_with_roots(&ml_whisper, &roots).is_err());

        // Case 2: multilingual model is installed; both are usable for their languages.
        fs::write(whisper_dir.join("ggml-small.bin"), b"dummy").unwrap();
        let multi_path = whisper_dir.join("ggml-small.bin").canonicalize().unwrap();
        assert_eq!(
            find_whisper_model_for_language(&roots, LanguageMode::Malayalam),
            Some(multi_path.clone())
        );
        assert_eq!(
            find_whisper_model_for_language(&roots, LanguageMode::MalayalamEnglish),
            Some(multi_path.clone())
        );
        assert_eq!(
            find_whisper_model_for_language(&roots, LanguageMode::English),
            Some(whisper_dir.join("ggml-small.en.bin").canonicalize().unwrap())
        );
        assert_eq!(
            transcription_plan_with_roots(&ml_whisper, &roots).unwrap(),
            TranscriptionPlan::Whisper {
                model_path: multi_path,
                language: Some("ml"),
            }
        );

        // Case 3: multilingual model alone also supports English (no .en fallback error).
        let _ = fs::remove_file(whisper_dir.join("ggml-small.en.bin"));
        assert_eq!(
            find_whisper_model_for_language(&roots, LanguageMode::English),
            Some(whisper_dir.join("ggml-small.bin").canonicalize().unwrap())
        );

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
