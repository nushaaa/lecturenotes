use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::*;
use gpui_kit::*;

mod notes;
mod settings;
mod transcribe;

use settings::{AppSettings, SpeechModel};

const METER_WIDTH: f32 = 420.0;

/// Everything the audio callback needs to share with the UI thread.
struct AudioCapture {
    /// Latest RMS input level as f32 bits (atomic, so the audio thread never blocks).
    level: Arc<AtomicU32>,
    /// Mono f32 sample chunks collected from the audio callback.
    chunks: Arc<Mutex<Vec<Vec<f32>>>>,
    sample_rate: u32,
    /// Holding the stream keeps the microphone open; dropping it stops recording.
    _stream: cpal::Stream,
}

struct RecordScreen {
    devices: Vec<String>,
    selected: usize,
    capture: Option<AudioCapture>,
    started_at: Option<Instant>,
    elapsed: Duration,
    level: f32,
    status: String,
    transcript: String,
    transcribing: bool,
    progress: Arc<Mutex<(usize, usize)>>,
    pending_transcript: Arc<Mutex<Option<Result<(String, PathBuf), String>>>>,
}

impl RecordScreen {
    fn new(cx: &mut Context<Self>) -> Self {
        let devices = Self::list_devices();
        let settings = AppSettings::load();
        let selected = settings::select_device_index(&devices, settings.microphone.as_deref());
        let status = if devices.is_empty() {
            "No microphone found. Connect one and click Refresh.".to_string()
        } else {
            format!("Ready to record with {}.", devices[selected])
        };
        let screen = Self {
            devices,
            selected,
            capture: None,
            started_at: None,
            elapsed: Duration::ZERO,
            level: 0.0,
            status,
            transcript: String::new(),
            transcribing: false,
            progress: Arc::new(Mutex::new((0, 0))),
            pending_transcript: Arc::new(Mutex::new(None)),
        };

        // Poll the level and timer ~20 times a second, independent of the audio callback.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if let Some(capture) = &this.capture {
                        this.elapsed = this
                            .started_at
                            .map(|start| start.elapsed())
                            .unwrap_or_default();
                        let current = f32::from_bits(capture.level.load(Ordering::Relaxed));
                        // Smooth decay so the meter falls gently between audio buffers.
                        this.level = if current > this.level {
                            current
                        } else {
                            this.level * 0.75 + current * 0.25
                        };
                    } else {
                        this.level = 0.0;
                    }

                    // Pick up background transcription result / progress, if any.
                    if this.transcribing {
                        if let Ok(p) = this.progress.lock() {
                            let (done, total) = *p;
                            if total > 0 {
                                this.status = format!("Transcribing... {done}/{total} chunks");
                            }
                        }
                        let result = this
                            .pending_transcript
                            .lock()
                            .ok()
                            .and_then(|mut g| g.take());
                        if let Some(result) = result {
                            this.transcribing = false;
                            match result {
                                Ok((text, txt_path)) => {
                                    this.transcript = text.clone();
                                    match fs::write(&txt_path, &text) {
                                        Ok(()) => {
                                            this.status = format!(
                                                "Saved transcript: {}",
                                                txt_path.display()
                                            );
                                        }
                                        Err(err) => {
                                            this.status = format!(
                                                "Transcribed, but could not save text: {err}"
                                            );
                                        }
                                    }
                                }
                                Err(err) => {
                                    this.status = format!("Transcription failed: {err}");
                                }
                            }
                        }
                    }

                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        screen
    }

    fn list_devices() -> Vec<String> {
        cpal::default_host()
            .input_devices()
            .map(|devices| {
                devices
                    .map(|d| d.to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    }

    fn refresh_devices(&mut self) {
        self.devices = Self::list_devices();
        let saved = AppSettings::load().microphone;
        self.selected = settings::select_device_index(&self.devices, saved.as_deref());
        self.status = if self.devices.is_empty() {
            "No microphone found. Connect one and click Refresh.".to_string()
        } else {
            format!("Ready to record with {}.", self.devices[self.selected])
        };
    }

    /// Pick up any changes made on the Settings screen before recording.
    fn sync_settings(&mut self) {
        if self.capture.is_none() && !self.transcribing {
            self.refresh_devices();
        }
    }

    fn toggle(&mut self) {
        if self.capture.is_some() {
            self.stop();
        } else {
            self.start();
        }
    }

    fn start(&mut self) {
        let host = cpal::default_host();
        let saved_mic = AppSettings::load().microphone;
        let device = match saved_mic
            .as_deref()
            .and_then(|name| {
                host.input_devices().ok()?.find(|d| d.to_string() == name)
            })
            .or_else(|| host.default_input_device())
            .or_else(|| host.input_devices().ok()?.next())
        {
            Some(device) => device,
            None => {
                self.status = "Could not open the selected microphone.".to_string();
                return;
            }
        };
        let config = match device.default_input_config() {
            Ok(config) => config,
            Err(err) => {
                self.status = format!("Could not read microphone settings: {err}");
                return;
            }
        };
        let stream_config = config.config().clone();
        let sample_rate = stream_config.sample_rate;
        let channels = stream_config.channels as usize;

        let level = Arc::new(AtomicU32::new(0));
        let chunks: Arc<Mutex<Vec<Vec<f32>>>> = Arc::new(Mutex::new(Vec::new()));
        let cb_level = level.clone();
        let cb_chunks = chunks.clone();
        let err_fn = |err| eprintln!("microphone stream error: {err}");

        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                stream_config.clone(),
                move |data: &[f32], _| push_samples(data, channels, |s| s, &cb_chunks, &cb_level),
                err_fn,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                stream_config.clone(),
                move |data: &[i16], _| {
                    push_samples(data, channels, |s| s as f32 / 32768.0, &cb_chunks, &cb_level)
                },
                err_fn,
                None,
            ),
            cpal::SampleFormat::U16 => device.build_input_stream(
                stream_config,
                move |data: &[u16], _| {
                    push_samples(
                        data,
                        channels,
                        |s| (s as f32 - 32768.0) / 32768.0,
                        &cb_chunks,
                        &cb_level,
                    )
                },
                err_fn,
                None,
            ),
            other => {
                self.status = format!("Unsupported microphone sample format: {other}");
                return;
            }
        };

        match stream.and_then(|s| {
            s.play()?;
            Ok(s)
        }) {
            Ok(stream) => {
                self.capture = Some(AudioCapture {
                    level,
                    chunks,
                    sample_rate,
                    _stream: stream,
                });
                self.started_at = Some(Instant::now());
                self.elapsed = Duration::ZERO;
                self.level = 0.0;
                self.transcript.clear();
                self.status = "Recording…".to_string();
            }
            Err(err) => self.status = format!("Could not start microphone: {err}"),
        }
    }

    fn stop(&mut self) {
        // Dropping the stream closes the microphone before we read the buffered samples.
        let Some(capture) = self.capture.take() else {
            return;
        };
        let chunks = capture.chunks.lock().unwrap_or_else(|e| e.into_inner());
        let total: usize = chunks.iter().map(|c| c.len()).sum();
        self.started_at = None;
        self.level = 0.0;

        if total == 0 {
            self.status = "Stopped, but no audio was captured.".to_string();
            return;
        }

        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let dir = AppSettings::load().notes_dir;
        if let Err(err) = fs::create_dir_all(&dir) {
            self.status = format!("Could not create {}: {err}", dir.display());
            return;
        }
        let wav_path = dir.join(format!("recording-{stamp}.wav"));
        match write_wav(&wav_path, capture.sample_rate, &chunks) {
            Ok(()) => {
                self.status = format!(
                    "Saved {} ({} Hz). Transcribing…",
                    wav_path.display(),
                    capture.sample_rate
                );
                self.start_transcription(wav_path);
            }
            Err(err) => self.status = format!("Could not save WAV: {err}"),
        }
    }

    fn start_transcription(&mut self, wav_path: PathBuf) {
        self.transcribing = true;
        if let Ok(mut p) = self.progress.lock() {
            *p = (0, 0);
        }
        let pending = self.pending_transcript.clone();
        let progress = self.progress.clone();
        let settings = AppSettings::load();
        let txt_path = wav_path.with_extension("txt");
        std::thread::spawn(move || {
            let result =
                transcribe::transcribe_wav_with_progress(&wav_path, &settings, &|done, total| {
                    if let Ok(mut p) = progress.lock() {
                        *p = (done, total);
                    }
                })
                .map(|text| (text, txt_path))
                .map_err(|e| e.to_string());
            if let Ok(mut g) = pending.lock() {
                *g = Some(result);
            }
        });
    }
}

fn push_samples<T: Copy>(
    data: &[T],
    channels: usize,
    to_f32: impl Fn(T) -> f32,
    chunks: &Arc<Mutex<Vec<Vec<f32>>>>,
    level: &Arc<AtomicU32>,
) {
    let channels = channels.max(1);
    // Keep the audio callback short: at most one allocation and one pass.
    let mono: Vec<f32> = if channels == 1 {
        data.iter().map(|&s| to_f32(s)).collect()
    } else {
        data.chunks(channels)
            .map(|frame| frame.iter().map(|&s| to_f32(s)).sum::<f32>() / channels as f32)
            .collect()
    };
    let sum_sq: f32 = mono.iter().map(|s| s * s).sum();
    let rms = (sum_sq / mono.len().max(1) as f32).sqrt();
    level.store(rms.min(1.0).to_bits(), Ordering::Relaxed);
    if let Ok(mut guard) = chunks.lock() {
        guard.push(mono);
    }
}

/// Write mono 16-bit PCM WAV (44-byte header followed by little-endian samples).
fn write_wav(path: &Path, sample_rate: u32, chunks: &[Vec<f32>]) -> io::Result<()> {
    let total: usize = chunks.iter().map(|c| c.len()).sum();
    let data_len = (total * 2) as u32;
    let mut file = File::create(path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + data_len).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?; // PCM header size
    file.write_all(&1u16.to_le_bytes())?; // PCM format
    file.write_all(&1u16.to_le_bytes())?; // mono
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&(sample_rate * 2).to_le_bytes())?; // bytes per second
    file.write_all(&2u16.to_le_bytes())?; // bytes per sample frame
    file.write_all(&16u16.to_le_bytes())?; // bits per sample
    file.write_all(b"data")?;
    file.write_all(&data_len.to_le_bytes())?;
    for chunk in chunks {
        for &sample in chunk {
            let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
            file.write_all(&value.to_le_bytes())?;
        }
    }
    Ok(())
}

fn format_time(elapsed: Duration) -> String {
    let total_secs = elapsed.as_secs();
    format!("{:02}:{:02}:{:02}", total_secs / 3600, (total_secs / 60) % 60, total_secs % 60)
}

impl Render for RecordScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let recording = self.capture.is_some();
        let active_settings = AppSettings::load();
        let selected_name = self
            .devices
            .get(self.selected)
            .cloned()
            .unwrap_or_else(|| "System default".to_string());
        let meter_fill = (self.level * METER_WIDTH).clamp(0.0, METER_WIDTH);

        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(rgb(0x181825))
            .text_color(rgb(0xcdd6f4))
            .p(px(32.))
            .gap(px(20.))
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("Record"),
            )
            // Read-only summary of the shared Settings screen.
            .child(
                div()
                    .w(px(480.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(rgb(0x1e1e2e))
                    .border_1()
                    .border_color(rgb(0x45475a))
                    .text_sm()
                    .text_color(rgb(0xbac2de))
                    .child(format!("Model: {}", active_settings.model.label()))
                    .child(format!("Language: {}", active_settings.language.label()))
                    .child(format!("Mic: {selected_name}"))
                    .child(format!("Notes folder: {}", active_settings.notes_dir.display()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x89b4fa))
                            .child("Change these in the Settings tab."),
                    ),
            )
            .child(
                div()
                    .w(px(480.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_3xl()
                            .font_family("Consolas")
                            .child(format_time(self.elapsed)),
                    )
                    .child(div().text_sm().text_color(rgb(0x9399b2)).child("Input level"))
                    .child(
                        div()
                            .w(px(METER_WIDTH))
                            .h(px(14.))
                            .rounded(px(7.))
                            .bg(rgb(0x313244))
                            .child(
                                div()
                                    .w(px(meter_fill))
                                    .h_full()
                                    .rounded(px(7.))
                                    .bg(if recording {
                                        rgb(0xa6e3a1)
                                    } else {
                                        rgb(0x585b70)
                                    }),
                            ),
                    ),
            )
            .child(
                Button::new("record-toggle")
                    .primary()
                    .label(if recording { "Stop" } else { "Start" })
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.toggle();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .w(px(480.))
                    .text_sm()
                    .text_color(rgb(0xbac2de))
                    .child(div().child(self.status.clone())),
            )
            .child(
                div()
                    .w(px(480.))
                    .min_h(px(80.))
                    .p(px(12.))
                    .rounded(px(8.))
                    .bg(rgb(0x1e1e2e))
                    .border_1()
                    .border_color(rgb(0x45475a))
                    .text_sm()
                    .text_color(if self.transcript.is_empty() {
                        rgb(0x6c7086)
                    } else {
                        rgb(0xcdd6f4)
                    })
                    .child(if self.transcribing {
                        "Transcribing…".to_string()
                    } else if self.transcript.is_empty() {
                        "Transcript will appear here after you stop recording.".to_string()
                    } else {
                        self.transcript.clone()
                    }),
            )
    }
}

/// Persistent settings shared by Record, Notes, and transcription.
struct SettingsScreen {
    settings: AppSettings,
    devices: Vec<String>,
    notes_input: Entity<InputState>,
    status: String,
}

impl SettingsScreen {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = AppSettings::load();
        let notes_input = cx.new(|cx| InputState::new(window, cx));
        notes_input.update(cx, |input, cx| {
            input.set_value(settings.notes_dir.to_string_lossy().to_string(), window, cx);
        });
        let devices = RecordScreen::list_devices();
        Self {
            settings,
            devices,
            notes_input,
            status: "Changes are saved automatically.".to_string(),
        }
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings = AppSettings::load();
        self.devices = RecordScreen::list_devices();
        self.notes_input.update(cx, |input, cx| {
            input.set_value(self.settings.notes_dir.to_string_lossy().to_string(), window, cx);
        });
        self.status = "Loaded saved settings.".to_string();
    }

    fn persist(&mut self, message: impl Into<String>) {
        self.settings.normalize();
        match self.settings.save() {
            Ok(()) => self.status = message.into(),
            Err(err) => self.status = format!("Could not save settings: {err}"),
        }
    }

    fn set_model(&mut self, model: SpeechModel, cx: &mut Context<Self>) {
        let roots = settings::default_model_roots();
        if let Err(message) =
            settings::validate_model_selection(&roots, model, self.settings.language)
        {
            self.status = message;
            cx.notify();
            return;
        }
        self.settings.model = model;
        self.persist(format!("Speech model: {}.", model.label()));
        cx.notify();
    }

    fn set_language(&mut self, language: transcribe::LanguageMode, cx: &mut Context<Self>) {
        let mut candidate = self.settings.clone();
        candidate.language = language;
        candidate.normalize();
        let roots = settings::default_model_roots();
        if let Err(message) = settings::validate_model_selection(&roots, candidate.model, candidate.language) {
            self.status = message;
            cx.notify();
            return;
        }
        let previous_model = self.settings.model;
        self.settings = candidate;
        let mut message = format!("Class language: {}.", language.label());
        if previous_model != self.settings.model {
            message.push_str(&format!(" Switched to {}.", self.settings.model.label()));
        }
        self.persist(message);
        cx.notify();
    }

    fn set_microphone(&mut self, microphone: Option<String>, cx: &mut Context<Self>) {
        let label = microphone.clone().unwrap_or_else(|| "System default".to_string());
        self.settings.microphone = microphone;
        self.persist(format!("Microphone: {label}."));
        cx.notify();
    }

    fn refresh_devices(&mut self, cx: &mut Context<Self>) {
        self.devices = RecordScreen::list_devices();
        let label = self
            .settings
            .microphone
            .clone()
            .unwrap_or_else(|| "System default".to_string());
        self.status = if self.devices.iter().any(|d| d == &label) {
            format!("{} microphone(s) found.", self.devices.len())
        } else {
            format!("{} microphone(s) found; saved microphone not connected.", self.devices.len())
        };
        cx.notify();
    }

    fn apply_notes_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.notes_input.read(cx).value().trim().to_string();
        if value.is_empty() {
            self.status = "Notes folder cannot be empty.".to_string();
            return;
        }
        let dir = PathBuf::from(&value);
        if let Err(err) = fs::create_dir_all(&dir) {
            self.status = format!("Could not use {value}: {err}");
            return;
        }
        self.settings.notes_dir = dir;
        self.persist(format!("Notes folder: {}.", self.settings.notes_dir.display()));
        self.notes_input.update(cx, |input, cx| {
            input.set_value(self.settings.notes_dir.to_string_lossy().to_string(), window, cx);
        });
        cx.notify();
    }

    fn use_default_notes_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.notes_dir = PathBuf::from(settings::DEFAULT_NOTES_DIR);
        self.persist(format!(
            "Notes folder: {}.",
            self.settings.notes_dir.display()
        ));
        self.notes_input.update(cx, |input, cx| {
            input.set_value(self.settings.notes_dir.to_string_lossy().to_string(), window, cx);
        });
        cx.notify();
    }
}

impl Render for SettingsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.))
            .p(px(20.))
            .bg(rgb(0x181825))
            .text_color(rgb(0xcdd6f4))
            .overflow_y_scrollbar()
            .child(
                div()
                    .w(px(640.))
                    .text_xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("Settings"),
            )
            .child(
                div()
                    .w(px(640.))
                    .text_sm()
                    .text_color(rgb(0x9399b2))
                    .child("Saved to settings.txt and applied on restart."),
            )
            // Speech model
            .child(
                div()
                    .w(px(640.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_sm().text_color(rgb(0x9399b2)).child("Speech model"))
                    .children(SpeechModel::ALL.iter().copied().enumerate().map(|(index, model)| {
                        let enabled = model.supports(self.settings.language)
                            && (model != SpeechModel::WhisperSmall
                                || settings::whisper_selectable_for_language(self.settings.language));
                        let active = self.settings.model == model && enabled;
                        let label = if enabled {
                            model.label().to_string()
                        } else if model == SpeechModel::WhisperSmall
                            && self.settings.language != transcribe::LanguageMode::English
                        {
                            format!("{} (English only)", model.label())
                        } else if model == SpeechModel::WhisperSmall {
                            format!("{} (no model file for {})", model.label(), self.settings.language.label())
                        } else {
                            format!("{} (not for {})", model.label(), self.settings.language.label())
                        };
                        div()
                            .id(("settings-model", index))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(if active { rgb(0x313244) } else { rgb(0x1e1e2e) })
                            .border_1()
                            .border_color(if active { rgb(0x89b4fa) } else { rgb(0x45475a) })
                            .text_color(if !enabled {
                                rgb(0x585b70)
                            } else if active {
                                rgb(0xcdd6f4)
                            } else {
                                rgb(0x9399b2)
                            })
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.set_model(model, cx);
                            }))
                            .child(label)
                    }))
                    .when(!settings::whisper_selectable_for_language(self.settings.language), |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(rgb(0x9399b2))
                                .child(settings::whisper_unavailable_message(self.settings.language)),
                        )
                    }),
            )
            // Class language
            .child(
                div()
                    .w(px(640.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x9399b2))
                            .child("Class language"),
                    )
                    .children(transcribe::LanguageMode::ALL.iter().copied().enumerate().map(|(index, language)| {
                        let active = self.settings.language == language;
                        div()
                            .id(("settings-language", index))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .bg(if active { rgb(0x313244) } else { rgb(0x1e1e2e) })
                            .border_1()
                            .border_color(if active { rgb(0x89b4fa) } else { rgb(0x45475a) })
                            .text_color(if active { rgb(0xcdd6f4) } else { rgb(0x9399b2) })
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.set_language(language, cx);
                            }))
                            .child(language.label())
                    })),
            )
            // Microphone
            .child(
                div()
                    .w(px(640.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_sm().text_color(rgb(0x9399b2)).child("Microphone"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .max_h(px(120.))
                            .overflow_y_scrollbar()
                            .child(
                                div()
                                    .id("settings-mic-default")
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(if self.settings.microphone.is_none() {
                                        rgb(0x313244)
                                    } else {
                                        rgb(0x1e1e2e)
                                    })
                                    .border_1()
                                    .border_color(if self.settings.microphone.is_none() {
                                        rgb(0x89b4fa)
                                    } else {
                                        rgb(0x45475a)
                                    })
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.set_microphone(None, cx);
                                    }))
                                    .child("System default"),
                            )
                            .children(self.devices.iter().enumerate().map(|(index, name)| {
                                let active = self.settings.microphone.as_deref() == Some(name.as_str());
                                div()
                                    .id(("settings-mic", index))
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(8.))
                                    .bg(if active { rgb(0x313244) } else { rgb(0x1e1e2e) })
                                    .border_1()
                                    .border_color(if active {
                                        rgb(0x89b4fa)
                                    } else {
                                        rgb(0x45475a)
                                    })
                                    .text_color(if active {
                                        rgb(0xcdd6f4)
                                    } else {
                                        rgb(0x9399b2)
                                    })
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        if let Some(name) = view.devices.get(index).cloned() {
                                            view.set_microphone(Some(name), cx);
                                        }
                                    }))
                                    .child(name.clone())
                            }))
                            .when(self.devices.is_empty(), |this| {
                                this.child(
                                    div()
                                        .px(px(12.))
                                        .py(px(6.))
                                        .text_sm()
                                        .text_color(rgb(0x9399b2))
                                        .child("No microphones detected"),
                                )
                            }),
                    )
                    .child(
                        div().flex().justify_end().child(
                            div()
                                .id("settings-refresh-devices")
                                .text_sm()
                                .text_color(rgb(0x89b4fa))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.refresh_devices(cx);
                                }))
                                .child("Refresh devices"),
                        ),
                    ),
            )
            // Notes folder
            .child(
                div()
                    .w(px(640.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0x9399b2))
                            .child("Folder where notes are saved"),
                    )
                    .child(Input::new(&self.notes_input))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                Button::new("settings-apply-folder")
                                    .primary()
                                    .label("Apply folder")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.apply_notes_dir(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("settings-default-folder")
                                    .label("Use default")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.use_default_notes_dir(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .w(px(640.))
                    .text_sm()
                    .text_color(rgb(0xbac2de))
                    .child(self.status.clone()),
            )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Record,
    Notes,
    Settings,
}

/// Top-level shell with navigation between the Record, Notes, and Settings screens.
struct AppShell {
    active: Tab,
    record: Entity<RecordScreen>,
    notes: Entity<notes::NotesScreen>,
    settings: Entity<SettingsScreen>,
}

impl AppShell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let record = cx.new(RecordScreen::new);
        let notes = cx.new(|cx| notes::NotesScreen::new(window, cx));
        let settings = cx.new(|cx| SettingsScreen::new(window, cx));
        Self {
            active: Tab::Record,
            record,
            notes,
            settings,
        }
    }

    fn switch_to(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.active == tab {
            return;
        }
        if self.active == Tab::Notes {
            // Save any edits before leaving the Notes screen.
            self.notes
                .update(cx, |notes, cx| notes.save_current(cx, false));
        }
        if self.active == Tab::Settings {
            // Reload in case settings were changed externally.
            self.settings
                .update(cx, |settings, cx| settings.reload(window, cx));
        }
        if tab == Tab::Notes {
            // Pick up recordings/transcripts created since the last visit.
            self.notes
                .update(cx, |notes, cx| notes.refresh(window, cx));
        }
        if tab == Tab::Record {
            // Apply any new model/language/microphone/notes folder choices.
            self.record.update(cx, |record, cx| {
                record.sync_settings();
                cx.notify();
            });
        }
        self.active = tab;
        cx.notify();
    }
}

impl Render for AppShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active;
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x181825))
            .text_color(rgb(0xcdd6f4))
            // Navigation bar
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(10.))
                    .bg(rgb(0x11111b))
                    .border_b_1()
                    .border_color(rgb(0x313244))
                    .child(
                        div()
                            .id("tab-record")
                            .px(px(16.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(if active == Tab::Record {
                                rgb(0x313244)
                            } else {
                                rgb(0x11111b)
                            })
                            .text_color(if active == Tab::Record {
                                rgb(0xcdd6f4)
                            } else {
                                rgb(0x9399b2)
                            })
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.switch_to(Tab::Record, window, cx);
                            }))
                            .child("Record"),
                    )
                    .child(
                        div()
                            .id("tab-notes")
                            .px(px(16.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(if active == Tab::Notes {
                                rgb(0x313244)
                            } else {
                                rgb(0x11111b)
                            })
                            .text_color(if active == Tab::Notes {
                                rgb(0xcdd6f4)
                            } else {
                                rgb(0x9399b2)
                            })
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.switch_to(Tab::Notes, window, cx);
                            }))
                            .child("Notes"),
                    )
                    .child(
                        div()
                            .id("tab-settings")
                            .px(px(16.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .bg(if active == Tab::Settings {
                                rgb(0x313244)
                            } else {
                                rgb(0x11111b)
                            })
                            .text_color(if active == Tab::Settings {
                                rgb(0xcdd6f4)
                            } else {
                                rgb(0x9399b2)
                            })
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.switch_to(Tab::Settings, window, cx);
                            }))
                            .child("Settings"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .child(match active {
                        Tab::Record => self.record.clone().into_any_element(),
                        Tab::Notes => self.notes.clone().into_any_element(),
                        Tab::Settings => self.settings.clone().into_any_element(),
                    }),
            )
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(
                WindowOptions {
                    titlebar: Some(TitlebarOptions {
                        title: Some("Lecture Notes".into()),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::Windowed(Bounds {
                        origin: point(px(120.), px(80.)),
                        size: Size {
                            width: px(900.),
                            height: px(760.),
                        },
                    })),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| AppShell::new(window, cx)),
            )
            .detach_and_log_err(cx);
        });
}


