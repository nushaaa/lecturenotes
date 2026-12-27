use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use ort::{inputs, session::Session, value::Value};

const N_FFT: usize = 512;
const WIN_LENGTH: usize = 400;
const HOP: usize = 160;
const N_MELS: usize = 80;
const PREEMPH: f32 = 0.97;
const LOG_GUARD: f32 = 1.0 / 16_777_216.0; // 2^-24
const BLANK: usize = 256;
const TARGET_SR: u32 = 16_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LanguageMode {
    Malayalam,
    MalayalamEnglish,
    English,
}

impl LanguageMode {
    pub const ALL: [LanguageMode; 3] = [
        LanguageMode::Malayalam,
        LanguageMode::MalayalamEnglish,
        LanguageMode::English,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LanguageMode::Malayalam => "Malayalam",
            LanguageMode::MalayalamEnglish => "Malayalam + English",
            LanguageMode::English => "English",
        }
    }

    pub fn from_setting(value: &str) -> Self {
        match value.trim() {
            "Malayalam" => LanguageMode::Malayalam,
            "Malayalam + English" | "MalayalamEnglish" => LanguageMode::MalayalamEnglish,
            "English" => LanguageMode::English,
            _ => LanguageMode::Malayalam,
        }
    }

    pub fn as_setting(self) -> &'static str {
        self.label()
    }
}

const SETTINGS_FILE: &str = "recordings/settings.txt";

/// Load the remembered class language choice (defaults to Malayalam).
pub fn load_language() -> LanguageMode {
    std::fs::read_to_string(SETTINGS_FILE)
        .ok()
        .and_then(|content| {
            content
                .lines()
                .find_map(|line| line.strip_prefix("language=").map(|v| v.trim().to_string()))
        })
        .map(|v| LanguageMode::from_setting(&v))
        .unwrap_or(LanguageMode::Malayalam)
}

/// Persist the class language choice locally (git-ignored recordings folder).
pub fn save_language(mode: LanguageMode) {
    let _ = std::fs::create_dir_all("recordings");
    let _ = std::fs::write(SETTINGS_FILE, format!("language={}\n", mode.as_setting()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_choice_roundtrips() {
        let original = std::fs::read_to_string(SETTINGS_FILE).ok();
        for mode in LanguageMode::ALL {
            save_language(mode);
            assert_eq!(load_language(), mode);
            assert_eq!(LanguageMode::from_setting(mode.as_setting()), mode);
        }
        match original {
            Some(content) => {
                let _ = std::fs::write(SETTINGS_FILE, content);
            }
            None => {
                let _ = std::fs::remove_file(SETTINGS_FILE);
            }
        }
    }
}

fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let wlen_re = ang.cos();
        let wlen_im = ang.sin();
        for i in (0..n).step_by(len) {
            let mut w_re = 1.0f32;
            let mut w_im = 0.0f32;
            for k in 0..len / 2 {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + len / 2] * w_re - im[i + k + len / 2] * w_im;
                let v_im = re[i + k + len / 2] * w_im + im[i + k + len / 2] * w_re;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + len / 2] = u_re - v_re;
                im[i + k + len / 2] = u_im - v_im;
                let next_re = w_re * wlen_re - w_im * wlen_im;
                w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_re;
            }
        }
        len *= 2;
    }
}

fn read_wav(path: &Path) -> std::io::Result<(Vec<f32>, u32, u16)> {
    let data = std::fs::read(path)?;
    let mut pos = 12usize;
    let mut channels = 1u16;
    let mut sample_rate = 16_000u32;
    let mut bits = 16u16;
    let mut pcm_offset = 0usize;
    let mut pcm_len = 0usize;
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let sz = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        if id == b"fmt " && body + 16 <= data.len() {
            channels = u16::from_le_bytes(data[body + 2..body + 4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(data[body + 4..body + 8].try_into().unwrap());
            bits = u16::from_le_bytes(data[body + 14..body + 16].try_into().unwrap());
        } else if id == b"data" {
            pcm_offset = body;
            pcm_len = sz.min(data.len().saturating_sub(body));
            break;
        }
        pos = body + sz + (sz % 2);
    }
    if pcm_offset == 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "no data chunk"));
    }
    let samples: Vec<f32> = match bits {
        16 => data[pcm_offset..pcm_offset + pcm_len]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect(),
        32 => data[pcm_offset..pcm_offset + pcm_len]
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect(),
        _ => return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("unsupported bit depth {bits}"))),
    };
    Ok((samples, sample_rate, channels))
}

fn to_mono(samples: &[f32], channels: u16) -> Vec<f32> {
    let ch = channels.max(1) as usize;
    if ch == 1 {
        return samples.to_vec();
    }
    samples
        .chunks(ch)
        .map(|frame| frame.iter().sum::<f32>() / ch as f32)
        .collect()
}

fn resample_linear(samples: &[f32], from_sr: u32, to_sr: u32) -> Vec<f32> {
    if from_sr == to_sr || samples.is_empty() {
        return samples.to_vec();
    }
    let ratio = to_sr as f64 / from_sr as f64;
    let out_len = ((samples.len() as f64) * ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = i as f64 / ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let a = samples.get(idx).copied().unwrap_or(0.0);
        let b = samples.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// Read a WAV file and return 16 kHz mono f32 samples.
pub fn read_wav_16k_mono(path: &Path) -> std::io::Result<Vec<f32>> {
    let (samples, sr, channels) = read_wav(path)?;
    let mono = to_mono(&samples, channels);
    Ok(resample_linear(&mono, sr, TARGET_SR))
}

fn compute_features(wav: &[f32], fbanks: &[f32]) -> (Vec<f32>, usize) {
    let n = wav.len();
    // Pre-emphasis
    let mut pre = vec![0.0f32; n];
    for i in 0..n {
        let prev = if i > 0 { wav[i - 1] } else { 0.0 };
        pre[i] = wav[i] - PREEMPH * prev;
    }
    // Pad N_FFT/2 on both sides
    let pad = N_FFT / 2;
    let mut padded = vec![0.0f32; n + 2 * pad];
    padded[pad..pad + n].copy_from_slice(&pre);

    // Hanning(400) zero-padded to 512
    let mut window = vec![0.0f32; N_FFT];
    let off = (N_FFT - WIN_LENGTH) / 2;
    for i in 0..WIN_LENGTH {
        window[off + i] =
            0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (WIN_LENGTH - 1) as f32).cos();
    }

    let feat_lens = n / HOP;
    let num_frames = padded.len().saturating_sub(N_FFT) / HOP + 1;
    let mut log_mel = vec![vec![0.0f32; N_MELS]; num_frames];
    let mut re = [0.0f32; N_FFT];
    let mut im = [0.0f32; N_FFT];
    let mut power = [0.0f32; N_FFT / 2 + 1];

    for t in 0..num_frames {
        let start = t * HOP;
        for k in 0..N_FFT {
            re[k] = padded[start + k] * window[k];
            im[k] = 0.0;
        }
        fft(&mut re, &mut im);
        for k in 0..=N_FFT / 2 {
            power[k] = re[k] * re[k] + im[k] * im[k];
        }
        for m in 0..N_MELS {
            let mut sum = 0.0f32;
            for k in 0..=N_FFT / 2 {
                sum += power[k] * fbanks[k * N_MELS + m];
            }
            log_mel[t][m] = (sum + LOG_GUARD).ln();
        }
    }

    // Per-feature (per mel bin) mean/variance normalization over valid frames
    let fl = feat_lens.max(2) as f32;
    let mut mean = vec![0.0f32; N_MELS];
    let mut var = vec![0.0f32; N_MELS];
    for m in 0..N_MELS {
        let mut s = 0.0f32;
        for t in 0..feat_lens.min(num_frames) {
            s += log_mel[t][m];
        }
        mean[m] = s / fl;
        let mut v = 0.0f32;
        for t in 0..feat_lens.min(num_frames) {
            let d = log_mel[t][m] - mean[m];
            v += d * d;
        }
        var[m] = v / (fl - 1.0);
    }

    // Transpose to [1, 80, T]
    let mut out = vec![0.0f32; N_MELS * num_frames];
    for t in 0..num_frames {
        for m in 0..N_MELS {
            out[m * num_frames + t] = if t < feat_lens {
                (log_mel[t][m] - mean[m]) / (var[m].sqrt() + 1e-5)
            } else {
                0.0
            };
        }
    }
    (out, feat_lens)
}

fn load_vocab(path: &Path) -> std::io::Result<Vec<String>> {
    let mut vocab = vec![String::new(); 257];
    for line in std::fs::read_to_string(path)?.lines() {
        let mut it = line.split_whitespace();
        let Some(tok) = it.next() else { continue };
        let Some(id_str) = it.next() else { continue };
        let id: usize = id_str.parse().unwrap_or(0);
        if id < vocab.len() {
            vocab[id] = tok.replace('\u{2581}', " ");
        }
    }
    Ok(vocab)
}

fn load_fbanks(path: &Path) -> std::io::Result<Vec<f32>> {
    let fbanks_bytes = std::fs::read(path)?;
    let fbanks: Vec<f32> = fbanks_bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    if fbanks.len() != N_MELS * (N_FFT / 2 + 1) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unexpected fbanks size {}", fbanks.len()),
        ));
    }
    Ok(fbanks)
}

fn find_model_dir() -> PathBuf {
    // Local models folder (git-ignored) next to the working dir / app.
    PathBuf::from("models").join("indicconformer-ml-onnx")
}

struct Engine {
    session: Mutex<Session>,
    fbanks: Vec<f32>,
    vocab: Vec<String>,
}

static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();

fn engine() -> Result<&'static Engine, String> {
    match ENGINE.get_or_init(|| Engine::new().map_err(|e| e.to_string())) {
        Ok(e) => Ok(e),
        Err(e) => Err(e.clone()),
    }
}

impl Engine {
    fn new() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let model_dir = find_model_dir();
        let model_path = model_dir.join("model.onnx");
        let vocab_path = model_dir.join("vocab.txt");

        // fbanks is small and shipped with the app; look next to exe/cwd, then models dir.
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let mut fbanks_candidates: Vec<PathBuf> = vec![
            PathBuf::from("fbanks_nemo80.bin"),
            PathBuf::from("gpui-record-app/fbanks_nemo80.bin"),
            model_dir.join("fbanks_nemo80.bin"),
        ];
        if let Some(dir) = exe_dir {
            fbanks_candidates.push(dir.join("fbanks_nemo80.bin"));
        }
        let fbanks_path = fbanks_candidates
            .into_iter()
            .find(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("fbanks_nemo80.bin"));

        if !model_path.exists() {
            return Err(format!(
                "Model not found at {}. Download the model (see README.md) into models/indicconformer-ml-onnx/.",
                model_path.display()
            )
            .into());
        }
        if !vocab_path.exists() {
            return Err(format!("Vocab not found at {}.", vocab_path.display()).into());
        }
        if !fbanks_path.exists() {
            return Err(format!(
                "fbanks_nemo80.bin not found (looked in working dir and {}).",
                model_dir.display()
            )
            .into());
        }

        let fbanks = load_fbanks(&fbanks_path)?;
        let vocab = load_vocab(&vocab_path)?;

        // Initialize ORT environment once for the whole process, then load the model once.
        let env = ort::init().with_name("indicconformer-rust").build()?;
        let env = Box::leak(Box::new(env));
        let session = Session::builder(env)?.commit_from_file(&model_path)?;
        eprintln!("Loaded IndicConformer model");

        Ok(Self {
            session: Mutex::new(session),
            fbanks,
            vocab,
        })
    }
}

fn transcribe_samples(
    engine: &Engine,
    wav: &[f32],
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    if wav.is_empty() {
        return Ok(String::new());
    }
    let t1 = Instant::now();
    let (features, feat_lens) = compute_features(wav, &engine.fbanks);
    let t_feat = t1.elapsed().as_secs_f64();

    let t2 = Instant::now();
    let audio = Value::from_array(([1usize, N_MELS, features.len() / N_MELS], features))?;
    let length = Value::from_array(([1usize], vec![feat_lens as i64]))?;
    let mut session = engine.session.lock().map_err(|_| "session lock poisoned")?;
    let outputs = session.run(inputs![
        "audio_signal" => audio,
        "length" => length
    ])?;
    let (shape, logprobs) = outputs["logprobs"].try_extract_tensor::<f32>()?;
    let frames = shape[1] as usize;
    let classes = shape[2] as usize;
    let out_lens = (feat_lens - 1) / 4 + 1; // subsampling_factor = 4

    let mut prev = BLANK;
    let mut text = String::new();
    for t in 0..frames.min(out_lens) {
        let base = t * classes;
        let mut best = 0usize;
        let mut best_val = f32::NEG_INFINITY;
        for c in 0..classes {
            let v = logprobs[base + c];
            if v > best_val {
                best_val = v;
                best = c;
            }
        }
        if best != BLANK && best != prev {
            text.push_str(&engine.vocab[best]);
        }
        prev = best;
    }
    let t_infer = t2.elapsed().as_secs_f64();
    eprintln!(
        "  chunk: {:.2}s audio, features {:.2}s, ONNX {:.2}s, frames {} -> {}",
        wav.len() as f64 / TARGET_SR as f64,
        t_feat,
        t_infer,
        frames,
        out_lens
    );
    Ok(text.trim().to_string())
}

#[derive(Clone)]
struct AudioChunk {
    samples: Vec<f32>,
    /// This chunk overlaps with the previous chunk (no real silence boundary).
    overlap_prev: bool,
}

/// Split 16 kHz mono audio into chunks of ~15-25 seconds.
/// Prefers the longest real silence in each window; if none, overlaps slightly.
fn split_at_pauses(wav: &[f32], max_secs: f32) -> Vec<AudioChunk> {
    let sr = TARGET_SR as usize;
    let max_len = ((max_secs * TARGET_SR as f32) as usize).max(sr);
    let min_secs = (max_secs * 0.6).max(5.0); // ~15s when max is 25s
    let min_len = ((min_secs * TARGET_SR as f32) as usize).min(max_len.saturating_sub(sr));
    let overlap_len = ((1.5 * TARGET_SR as f32) as usize).min(sr * 3); // ~1.5s overlap fallback

    if wav.len() <= max_len {
        return vec![AudioChunk { samples: wav.to_vec(), overlap_prev: false }];
    }

    // Frame RMS for pause detection.
    let frame = (0.020 * TARGET_SR as f32) as usize; // 20ms
    let frame = frame.max(1);
    let n_frames = (wav.len() + frame - 1) / frame;
    let mut rms = vec![0.0f32; n_frames];
    for i in 0..n_frames {
        let start_f = i * frame;
        let end_f = (start_f + frame).min(wav.len());
        let mut sum = 0.0f32;
        for &s in &wav[start_f..end_f] {
            sum += s * s;
        }
        rms[i] = (sum / (end_f - start_f).max(1) as f32).sqrt();
    }

    let overall = (wav.iter().map(|s| s * s).sum::<f32>() / wav.len().max(1) as f32).sqrt();
    let thresh = (overall * 0.15).max(0.003);

    // Real pauses: contiguous low-energy runs lasting >= 300ms.
    let min_pause_frames = ((0.300 * TARGET_SR as f32) / frame as f32).ceil() as usize;
    let mut pauses: Vec<(usize, usize)> = Vec::new(); // (start_sample, end_sample)
    let mut i = 0usize;
    while i < n_frames {
        if rms[i] < thresh {
            let start_p = i;
            while i < n_frames && rms[i] < thresh {
                i += 1;
            }
            let len_frames = i - start_p;
            if len_frames >= min_pause_frames {
                pauses.push((start_p * frame, (i * frame).min(wav.len())));
            }
        } else {
            i += 1;
        }
    }

    let mut chunks: Vec<AudioChunk> = Vec::new();
    let mut start = 0usize;
    let mut pending_overlap = false;
    while start < wav.len() {
        let remaining = wav.len() - start;
        if remaining <= max_len {
            chunks.push(AudioChunk { samples: wav[start..].to_vec(), overlap_prev: pending_overlap });
            break;
        }

        let window_start = start + min_len;
        let window_end = (start + max_len).min(wav.len());

        // Pick the LONGEST real silence whose midpoint lies inside [window_start, window_end].
        let mut best_pause: Option<(usize, usize)> = None; // (mid, pause_len_samples)
        for &(ps, pe) in &pauses {
            let mid = ps + (pe - ps) / 2;
            let pause_len = pe.saturating_sub(ps);
            if mid >= window_start && mid <= window_end && mid > start + sr / 2 {
                match best_pause {
                    None => best_pause = Some((mid, pause_len)),
                    Some((best_mid, best_len)) => {
                        let window_mid = start + ((min_len + max_len) / 2);
                        let better = pause_len > best_len
                            || (pause_len == best_len
                                && mid.abs_diff(window_mid) < best_mid.abs_diff(window_mid));
                        if better {
                            best_pause = Some((mid, pause_len));
                        }
                    }
                }
            }
        }

        if let Some((cut, pause_len)) = best_pause {
            let cut = cut.min(wav.len()).max(start + 1);
            eprintln!(
                "  split: cut at {:.2}s (pause {:.0}ms) chunk {:.2}s",
                cut as f64 / sr as f64,
                pause_len as f64 / sr as f64 * 1000.0,
                (cut - start) as f64 / sr as f64
            );
            chunks.push(AudioChunk { samples: wav[start..cut].to_vec(), overlap_prev: pending_overlap });
            start = cut;
            pending_overlap = false;
        } else {
            // No real silence: cut at max_len and overlap next chunk slightly.
            let cut = window_end.min(wav.len());
            eprintln!(
                "  split: no silence in window, hard cut at {:.2}s with {:.1}s overlap (chunk {:.2}s)",
                cut as f64 / sr as f64,
                overlap_len as f64 / sr as f64,
                (cut - start) as f64 / sr as f64
            );
            chunks.push(AudioChunk { samples: wav[start..cut].to_vec(), overlap_prev: pending_overlap });
            let next_start = cut.saturating_sub(overlap_len);
            if next_start > start {
                start = next_start;
                pending_overlap = true;
            } else {
                start = cut;
                pending_overlap = false;
            }
        }
    }

    chunks
}

fn normalize_word(w: &str) -> String {
    w.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn join_transcripts(parts: &[String], overlapped: &[bool]) -> String {
    let mut out: Vec<String> = Vec::new();
    for (idx, part) in parts.iter().enumerate() {
        let words: Vec<&str> = part.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        if idx == 0 || !overlapped.get(idx).copied().unwrap_or(false) || out.is_empty() {
            out.extend(words.iter().map(|s| s.to_string()));
            continue;
        }
        // Overlap join: remove duplicated words at boundary.
        let max_k = out.len().min(words.len()).min(30);
        let mut best_k = 0usize;
        for k in 1..=max_k {
            let tail = &out[out.len() - k..];
            let head = &words[..k];
            let matches = tail
                .iter()
                .zip(head.iter())
                .filter(|(a, b)| normalize_word(a) == normalize_word(b))
                .count();
            // Accept if almost all words match (allows minor ASR variation).
            let needed = if k <= 2 { k } else { (k * 2) / 3 + 1 };
            if matches >= needed {
                best_k = k;
            }
        }
        // If no strong match, try a smaller exact-ish match of >=2 words.
        if best_k == 0 {
            for k in (2..=max_k).rev() {
                let tail = &out[out.len() - k..];
                let head = &words[..k];
                let matches = tail
                    .iter()
                    .zip(head.iter())
                    .filter(|(a, b)| normalize_word(a) == normalize_word(b))
                    .count();
                if matches == k {
                    best_k = k;
                    break;
                }
            }
        }
        if best_k > 0 {
            eprintln!("  join: removed {} overlapping word(s)", best_k);
            out.extend(words[best_k..].iter().map(|s| s.to_string()));
        } else {
            eprintln!("  join: overlap boundary but no duplicate words found, concatenating");
            out.extend(words.iter().map(|s| s.to_string()));
        }
    }
    out.join(" ")
}

struct WhisperEngine {
    ctx: Mutex<whisper_rs::WhisperContext>,
}

// whisper.cpp context is safe to use from the background transcription thread
// while serialized behind the Mutex (one transcription at a time).
unsafe impl Send for WhisperEngine {}
unsafe impl Sync for WhisperEngine {}

static WHISPER: OnceLock<Result<WhisperEngine, String>> = OnceLock::new();

fn whisper_engine() -> Result<&'static WhisperEngine, String> {
    match WHISPER.get_or_init(|| WhisperEngine::new().map_err(|e| e.to_string())) {
        Ok(e) => Ok(e),
        Err(e) => Err(e.clone()),
    }
}

fn find_whisper_model_path() -> Option<PathBuf> {
    let candidates = [
        PathBuf::from("models/whisper/ggml-small.en.bin"),
        PathBuf::from("models/whisper/ggml-small.bin"),
        PathBuf::from("models/ggml-small.en.bin"),
        PathBuf::from("models/ggml-small.bin"),
    ];
    candidates.into_iter().find(|p| p.exists())
}

impl WhisperEngine {
    fn new() -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        whisper_rs::install_logging_hooks();
        let model_path = find_whisper_model_path().ok_or_else(|| {
            "Whisper model not found. Download ggml-small.en.bin (see README.md) into models/whisper/."
                .to_string()
        })?;
        let ctx = whisper_rs::WhisperContext::new_with_params(
            model_path.to_str().ok_or("invalid whisper model path")?,
            whisper_rs::WhisperContextParameters::default(),
        )?;
        eprintln!("Loaded Whisper model from {}", model_path.display());
        Ok(Self { ctx: Mutex::new(ctx) })
    }

    fn transcribe_chunk(
        &self,
        samples: &[f32],
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        if samples.is_empty() {
            return Ok(String::new());
        }
        let t0 = Instant::now();
        let mut params =
            whisper_rs::FullParams::new(whisper_rs::SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some("en"));
        params.set_translate(false);
        params.set_no_context(true);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);

        let ctx = self.ctx.lock().map_err(|_| "whisper context lock poisoned")?;
        let mut state = ctx.create_state()?;
        state.full(params, samples)?;
        let n = state.full_n_segments();
        let mut out = String::new();
        for i in 0..n {
            let seg = state.get_segment(i).ok_or("invalid whisper segment")?;
            out.push_str(seg.to_str()?);
        }
        eprintln!(
            "  whisper chunk: {:.2}s audio, {:.2}s",
            samples.len() as f64 / TARGET_SR as f64,
            t0.elapsed().as_secs_f64()
        );
        Ok(out.trim().to_string())
    }
}

/// Transcribe a WAV file using the local IndicConformer ONNX model.
/// The WAV is converted to 16 kHz mono before inference.
/// Long audio is split at pauses into chunks of at most ~25 seconds.
#[allow(dead_code)]
pub fn transcribe_wav(wav_path: &Path) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    transcribe_wav_with_progress(wav_path, LanguageMode::Malayalam, &|_, _| {})
}

/// Same as `transcribe_wav` but reports progress as (done_chunks, total_chunks).
pub fn transcribe_wav_with_progress(
    wav_path: &Path,
    mode: LanguageMode,
    progress: &dyn Fn(usize, usize),
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let t0 = Instant::now();
    let wav = read_wav_16k_mono(wav_path)?;
    let chunks = split_at_pauses(&wav, 25.0);
    let total = chunks.len();
    eprintln!("Audio {:.1}s split into {} chunk(s) (mode={})", wav.len() as f64 / TARGET_SR as f64, total, mode.label());

    let mut parts: Vec<String> = Vec::new();
    let mut overlapped: Vec<bool> = Vec::new();

    match mode {
        LanguageMode::English => {
            let engine = whisper_engine()
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            for (i, chunk) in chunks.iter().enumerate() {
                progress(i, total);
                let text = engine.transcribe_chunk(&chunk.samples)?;
                if !text.is_empty() {
                    overlapped.push(chunk.overlap_prev);
                    parts.push(text);
                }
                progress(i + 1, total);
            }
        }
        LanguageMode::Malayalam | LanguageMode::MalayalamEnglish => {
            let engine = engine().map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            for (i, chunk) in chunks.iter().enumerate() {
                progress(i, total);
                let text = transcribe_samples(engine, &chunk.samples)?;
                if !text.is_empty() {
                    overlapped.push(chunk.overlap_prev);
                    parts.push(text);
                }
                progress(i + 1, total);
            }
        }
    }

    let joined = join_transcripts(&parts, &overlapped);
    eprintln!("Transcription done in {:.2}s ({} chunks)", t0.elapsed().as_secs_f64(), total);
    Ok(joined)
}
