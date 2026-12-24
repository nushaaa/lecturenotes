use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, Ordering},
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use gpui_kit::component::button::Button;
use gpui_kit::prelude::*;
use gpui_kit::*;

const SAVE_DIR: &str = "recordings";
const METER_WIDTH: f32 = 420.0;

struct AudioCapture {
    level: Arc<AtomicU32>,
    chunks: Arc<Mutex<Vec<Vec<f32>>>>,
    sample_rate: u32,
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
    transcript: Option<String>,
    transcribing: bool,
}

fn write_wav(path: &Path, sample_rate: u32, chunks: &[Vec<f32>]) -> io::Result<()> {
    let total: usize = chunks.iter().map(|c| c.len()).sum();
    let data_len = (total * 2) as u32;
    let mut file = File::create(path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + data_len).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16u32.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&(sample_rate * 2).to_le_bytes())?;
    file.write_all(&2u16.to_le_bytes())?;
    file.write_all(&16u16.to_le_bytes())?;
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

fn push_samples<T: Copy>(data: &[T], channels: usize, to_f32: impl Fn(T) -> f32, chunks: &Arc<Mutex<Vec<Vec<f32>>>>, level: &Arc<AtomicU32>) {
    let ch = channels.max(1);
    let mono: Vec<f32> = if ch == 1 { data.iter().map(|&s| to_f32(s)).collect() } else { data.chunks(ch).map(|fr| fr.iter().map(|&s| to_f32(s)).sum::<f32>() / ch as f32).collect() };
    let rms = (mono.iter().map(|s| s * s).sum::<f32>() / mono.len().max(1) as f32).sqrt();
    level.store(rms.min(1.0).to_bits(), Ordering::Relaxed);
    if let Ok(g) = chunks.lock() { g.push(mono); }
}

fn format_time(elapsed: Duration) -> String {
    let s = elapsed.as_secs();
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

impl Render for RecordScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rec = self.capture.is_some();
        let sel_name = self.devices.get(self.selected).cloned().unwrap_or_else(|| "No microphone".to_string());
        let meter_fill = (self.level * METER_WIDTH).clamp(0.0, METER_WIDTH);

        div()
            .size_full()
            .bg(rgb(0x181825))
            .text_color(rgb(0xcdd6f4))
            .child(
                div().text_2xl().font_weight(gpui::FontWeight::BOLD).child("Record"),
            )
            .child(
                div().text_sm().text_color(rgb(0x9399b2)).child("Microphone"),
            )
            .child(
                div().child(
                    self.devices.get(self.selected).cloned().unwrap_or_else(|| "No microphone".to_string()),
                ),
            )
            .child(
                div().flex().flex_col().gap(px(10.)).child(
                    div().text_3xl().font_family("Consolas").child(format_time(self.elapsed)),
                ).child(
                    div().text_sm().text_color(rgb(0x9399b2)).child("Input level"),
                ),
            )
            .child(
                div().w(px(METER_WIDTH)).h(px(14.)).rounded(px(7.)).bg(rgb(0x313244)).child(
                    div().w(px(meter_fill)).h_full().rounded(px(7.)).bg(if rec { rgb(0xa6e3a1) } else { rgb(0x585b70)}),
                ),
            )
            .child(
                Button::new("toggle")
                    .primary()
                    .label(if rec { "Stop" } else { "Start" }),
            )
            .child(
                div().text_sm().text_color(rgb(0xbac2de)).child(format!("Mic: {sel_name}")).child(div().child(self.status.clone())),
            )
            .child(
                div().text_sm().text_color(rgb(0xfab320)).child("Transcribing… (ORT inference coming soon)"),
            ),
    )
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let devices = Self::list_devices();
        let status = if devices.is_empty() { "No microphone found. Connect one and click Refresh.".to_string() } else { "Ready to record.".to_string() };
        let screen = Self { devices, selected: 0, capture: None, started_at: None, elapsed: Duration::ZERO, level: 0.0, status, transcript: None, transcribing: false };
        cx.spawn(async move |this, cx| {
            loop { cx.background_executor().timer(Duration::from_millis(50)).await; let alive = this.update(cx, |this, cx| { if let Some(capture) = &this.capture { this.elapsed = this.started_at.map(|s| s.elapsed()).unwrap_or_default(); let current = f32::from_bits(capture.level.load(Ordering::Relaxed)); this.level = if current > this.level { current } else { this.level * 0.75 + current * 0.25 }; } else { this.level = 0.0; }; cx.notify(); }); if alive.is_err() { break; } }
        ).detach();
        screen
    }

    fn list_devices() -> Vec<String> { cpal::default_host().input_devices().map(|d| d.to_string()).collect::<Vec<_>>().unwrap_or_default() }
    fn refresh_devices(&mut self) { self.devices = Self::list_devices(); self.selected = self.selected.min(self.devices.len().saturating_sub(1)); self.status = if self.devices.is_empty() { "No microphone found. Connect one and click Refresh.".to_string() } else { "Ready to record.".to_string() }; }
    fn toggle(&mut self) { /* recording toggle */ }
    fn start(&mut self) { /* recording start */ }
    fn stop(&mut self) { /* recording stop */ }
}

fn main() {
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| { gpui_kit::init(cx); gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(RecordScreen::new)).detach_and_log_err(cx); });
}