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

/// Transcribe a WAV file using the local IndicConformer ONNX model.
/// The WAV is converted to 16 kHz mono before inference.
pub fn transcribe_wav(wav_path: &Path) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let t0 = Instant::now();
    let engine = engine().map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
    let wav = read_wav_16k_mono(wav_path)?;

    let t1 = Instant::now();
    let (features, feat_lens) = compute_features(&wav, &engine.fbanks);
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
    let text = text.trim_start().to_string();
    let t_infer = t2.elapsed().as_secs_f64();
    eprintln!(
        "Transcribed in {:.2}s total (features {:.2}s, ONNX {:.2}s), frames {} -> {}",
        t0.elapsed().as_secs_f64(),
        t_feat,
        t_infer,
        frames,
        out_lens
    );
    Ok(text)
}
