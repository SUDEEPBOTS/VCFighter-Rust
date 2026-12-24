//! Real-time in-memory PCM Audio DSP pipeline & FFmpeg filter bridge.
//!
//! Unlike the legacy Python implementation that writes `*_filtered.ogg` temp files
//! to disk on every call, `PcmDsp` processes signed 16-bit PCM frames directly in RAM
//! with zero disk I/O and zero subprocess startup overhead.

use crate::config::{DspSettings, FxMode, PitchMode};
use std::f32::consts::PI;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::process::Command;
use tracing::{info, warn};

static FILTERED_SEQ: AtomicU64 = AtomicU64::new(1);

/// Build an FFmpeg `-af` filter chain matching `DspSettings`.
/// Always resamples to 48 kHz first and disables `alimiter` auto-attenuation
/// (`level=0`) so loud presets hit full scale across every input format.
pub fn build_ffmpeg_filter_str(cfg: &DspSettings) -> String {
    if cfg.is_clean() {
        return String::new();
    }
    let mut filters = vec!["aresample=48000".to_string()];

    // Heavy FX chains already include tuned EQ/compression/saturation stages.
    match cfg.fx {
        FxMode::None => {
            if (cfg.volume - 1.0).abs() > 0.01 {
                filters.push(format!("volume={:.2}", cfg.volume.clamp(0.1, 100.0)));
            }
            if cfg.compressor {
                filters.push(
                    "acompressor=threshold=-24dB:ratio=20:attack=2:release=40:makeup=24dB"
                        .to_string(),
                );
            }
            if cfg.bass > 0 {
                filters.push(format!("bass=g={}:f=90:w=0.6", cfg.bass.clamp(0, 40)));
            }
            if cfg.echo {
                filters.push("aecho=0.8:0.9:350:0.35".to_string());
            }
        }
        FxMode::Warzone => {
            filters.push(format!("bass=g={}:f=90:w=0.6", cfg.bass.max(28).clamp(0, 40)));
            filters.push("equalizer=f=2500:t=q:w=1.2:g=10".to_string());
            filters.push(
                "acompressor=threshold=-24dB:ratio=20:attack=2:release=40:makeup=24dB".to_string(),
            );
            filters.push(format!("volume={:.2}", cfg.volume.max(12.0).clamp(0.1, 100.0)));
            filters.push("asoftclip=type=tanh:param=3".to_string());
            filters.push("extrastereo=m=2.2".to_string());
        }
        FxMode::Subquake => {
            filters.push(format!("bass=g={}:f=60:w=0.6", cfg.bass.max(38).clamp(0, 40)));
            filters.push("bass=g=24:f=110:w=0.7".to_string());
            filters.push("equalizer=f=3000:t=q:w=1.5:g=6".to_string());
            filters.push("acompressor=threshold=-22dB:ratio=16:makeup=18dB".to_string());
            filters.push(format!("volume={:.2}", cfg.volume.max(6.0).clamp(0.1, 100.0)));
            filters.push("asoftclip=type=atan:param=3".to_string());
            filters.push("extrastereo=m=1.8".to_string());
        }
        FxMode::Overdrive => {
            filters.push(
                "acompressor=threshold=-24dB:ratio=18:attack=2:release=40:makeup=22dB".to_string(),
            );
            filters.push("equalizer=f=2200:t=q:w=1.2:g=10".to_string());
            filters.push(format!("volume={:.2}", cfg.volume.max(4.0).clamp(0.1, 100.0)));
            filters.push("asoftclip=type=tanh:param=3".to_string());
        }
        FxMode::Cursed => {
            filters.push("acompressor=threshold=-26dB:ratio=20:makeup=22dB".to_string());
            filters.push("acrusher=level_in=4:level_out=2:bits=5:mode=log:aa=0".to_string());
            filters.push("equalizer=f=1000:t=q:w=0.8:g=10".to_string());
            filters.push("aecho=0.8:0.88:120|240:0.45|0.3".to_string());
            filters.push("asoftclip=type=tanh:param=3".to_string());
            filters.push(format!("volume={:.2}", cfg.volume.max(4.0).clamp(0.1, 100.0)));
        }
        FxMode::Stadium => {
            filters.push(format!("bass=g={}:f=80:w=0.7", cfg.bass.max(18).clamp(0, 40)));
            filters.push("acompressor=threshold=-26dB:ratio=18:makeup=22dB".to_string());
            filters.push("extrastereo=m=2.5".to_string());
            filters.push("aecho=0.8:0.9:180|360|540:0.45|0.35|0.25".to_string());
            filters.push(format!("volume={:.2}", cfg.volume.max(4.0).clamp(0.1, 100.0)));
            filters.push("asoftclip=type=tanh:param=2.5".to_string());
        }
        FxMode::Siren => {
            filters.push("acompressor=threshold=-26dB:ratio=20:makeup=24dB".to_string());
            filters.push("tremolo=f=9:d=0.85".to_string());
            filters.push("flanger=delay=4:depth=5:speed=2.5".to_string());
            filters.push(format!("volume={:.2}", cfg.volume.max(6.0).clamp(0.1, 100.0)));
            filters.push("asoftclip=type=tanh:param=3".to_string());
        }
    }

    match cfg.pitch {
        PitchMode::Normal => {}
        PitchMode::Demon => {
            filters.push("asetrate=33600,aresample=48000,atempo=1.4286".to_string())
        }
        PitchMode::Chipmunk => {
            filters.push("asetrate=76800,aresample=48000,atempo=0.625".to_string())
        }
    }

    if cfg.limiter || cfg.fx != FxMode::None {
        filters.push("alimiter=limit=0.99:level=0".to_string());
    }
    filters.join(",")
}

/// Apply FFmpeg DSP filters to an encoded input file, returning a filtered path
/// (or the original path if no filters are active or FFmpeg fails).
pub async fn apply_ffmpeg_filters(input_path: &Path, cfg: &DspSettings) -> PathBuf {
    let filter_str = build_ffmpeg_filter_str(cfg);
    if filter_str.is_empty() {
        return input_path.to_path_buf();
    }

    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("audio");
    let seq = FILTERED_SEQ.fetch_add(1, Ordering::Relaxed);
    let out_path = input_path.with_file_name(format!("{stem}_filtered_{seq}.ogg"));

    let status = Command::new("ffmpeg")
        .arg("-y")
        .arg("-i")
        .arg(input_path)
        .arg("-af")
        .arg(&filter_str)
        .arg("-c:a")
        .arg("libopus")
        .arg("-b:a")
        .arg("128k")
        .arg("-vbr")
        .arg("on")
        .arg("-application")
        .arg("audio")
        .arg("-ar")
        .arg("48000")
        .arg("-ac")
        .arg("2")
        .arg("-f")
        .arg("ogg")
        .arg(&out_path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await;

    match status {
        Ok(s) if s.success() => {
            info!("FFmpeg DSP applied ({filter_str}) -> {}", out_path.display());
            out_path
        }
        _ => {
            warn!("FFmpeg DSP failed — falling back to original file");
            input_path.to_path_buf()
        }
    }
}

/// Streaming in-memory PCM processor (stereo interleaved f32/i16 at 48 kHz).
pub struct PcmDsp {
    sample_rate: f32,
    channels: usize,
    cfg: DspSettings,
    // Low-shelf biquad coefficients (bass boost)
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    // Per-channel biquad state (max 2 channels)
    x1: [f32; 2],
    x2: [f32; 2],
    y1: [f32; 2],
    y2: [f32; 2],
    // Echo ring buffer (350 ms)
    echo_buf: Vec<f32>,
    echo_idx: usize,
    // Compressor envelope
    env: f32,
}

impl PcmDsp {
    pub fn new(sample_rate: u32, channels: usize, cfg: DspSettings) -> Self {
        let ch = channels.clamp(1, 2);
        let sr = sample_rate as f32;
        let (b0, b1, b2, a1, a2) = low_shelf_coeffs(sr, 120.0, cfg.bass.clamp(0, 40) as f32, 0.707);
        let echo_len = ((sr * 0.35) as usize).max(1) * ch;
        Self {
            sample_rate: sr,
            channels: ch,
            cfg,
            b0,
            b1,
            b2,
            a1,
            a2,
            x1: [0.0; 2],
            x2: [0.0; 2],
            y1: [0.0; 2],
            y2: [0.0; 2],
            echo_buf: vec![0.0; echo_len],
            echo_idx: 0,
            env: 0.0,
        }
    }

    pub fn update_settings(&mut self, cfg: DspSettings) {
        let (b0, b1, b2, a1, a2) =
            low_shelf_coeffs(self.sample_rate, 120.0, cfg.bass.clamp(0, 40) as f32, 0.707);
        self.b0 = b0;
        self.b1 = b1;
        self.b2 = b2;
        self.a1 = a1;
        self.a2 = a2;
        self.cfg = cfg;
    }

    /// Process interleaved `i16` PCM samples in-place with zero allocations.
    pub fn process_i16_in_place(&mut self, samples: &mut [i16]) {
        if self.cfg.is_clean() {
            return;
        }
        let gain = self.cfg.volume.clamp(0.1, 100.0);
        let use_bass = self.cfg.bass > 0;
        let use_comp = self.cfg.compressor;
        let use_lim = self.cfg.limiter;
        let use_echo = self.cfg.echo;
        let limiter_ceil = 0.944_f32; // -0.5 dB linear
        let ch_count = self.channels;
        let echo_len = self.echo_buf.len();

        for (i, s) in samples.iter_mut().enumerate() {
            let ch = i % ch_count;
            let mut x = (*s as f32) / 32768.0;

            if use_bass {
                let y = self.b0 * x + self.b1 * self.x1[ch] + self.b2 * self.x2[ch]
                    - self.a1 * self.y1[ch]
                    - self.a2 * self.y2[ch];
                self.x2[ch] = self.x1[ch];
                self.x1[ch] = x;
                self.y2[ch] = self.y1[ch];
                self.y1[ch] = y;
                x = y;
            }

            if use_comp {
                let level = x.abs();
                let coeff = if level > self.env { 0.02 } else { 0.0005 };
                self.env += coeff * (level - self.env);
                if self.env > 0.15 {
                    let over = self.env / 0.15;
                    x /= over.powf(0.85);
                }
                x *= 2.2;
            }

            x *= gain;

            if use_echo && echo_len > 0 {
                let delayed = self.echo_buf[self.echo_idx];
                self.echo_buf[self.echo_idx] = (x + delayed * 0.35).clamp(-1.0, 1.0);
                self.echo_idx = (self.echo_idx + 1) % echo_len;
                x = x * 0.8 + delayed * 0.35;
            }

            if use_lim {
                if x > limiter_ceil {
                    x = limiter_ceil;
                } else if x < -limiter_ceil {
                    x = -limiter_ceil;
                }
            } else {
                x = x.clamp(-1.0, 1.0);
            }

            *s = (x * 32767.0) as i16;
        }
    }

    /// Simple linear-interpolated pitch shift helper for interleaved `i16` buffers.
    pub fn apply_pitch_resample(samples: &[i16], channels: usize, mode: PitchMode) -> Vec<i16> {
        let factor = mode.factor();
        if (factor - 1.0).abs() < 0.01 || samples.is_empty() || channels == 0 {
            return samples.to_vec();
        }
        let frames_in = samples.len() / channels;
        let frames_out = ((frames_in as f32) / factor).max(1.0) as usize;
        let mut out = Vec::with_capacity(frames_out * channels);
        for fo in 0..frames_out {
            let pos = fo as f32 * factor;
            let idx0 = (pos as usize).min(frames_in.saturating_sub(1));
            let idx1 = (idx0 + 1).min(frames_in.saturating_sub(1));
            let frac = pos - idx0 as f32;
            for ch in 0..channels {
                let s0 = samples[idx0 * channels + ch] as f32;
                let s1 = samples[idx1 * channels + ch] as f32;
                out.push((s0 + (s1 - s0) * frac) as i16);
            }
        }
        out
    }
}

/// RBJ Audio EQ Cookbook low-shelf filter coefficients.
fn low_shelf_coeffs(sample_rate: f32, freq: f32, gain_db: f32, q: f32) -> (f32, f32, f32, f32, f32) {
    if gain_db.abs() < 0.01 {
        return (1.0, 0.0, 0.0, 0.0, 0.0);
    }
    let a = 10.0_f32.powf(gain_db / 40.0);
    let w0 = 2.0 * PI * freq / sample_rate;
    let cos_w0 = w0.cos();
    let sin_w0 = w0.sin();
    let alpha = sin_w0 / (2.0 * q);
    let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;

    let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
    let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0);
    let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
    let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
    let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0);
    let a2 = (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha;

    (b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_bypass_is_bit_exact() {
        let mut dsp = PcmDsp::new(48_000, 2, DspSettings::default());
        let orig = vec![1000_i16, -2000, 3000, -4000, 500, -500];
        let mut buf = orig.clone();
        dsp.process_i16_in_place(&mut buf);
        assert_eq!(buf, orig);
    }

    #[test]
    fn limiter_clamps_to_ceiling() {
        let cfg = DspSettings {
            volume: 20.0,
            limiter: true,
            ..Default::default()
        };
        let mut dsp = PcmDsp::new(48_000, 1, cfg);
        let mut buf = vec![10_000_i16, -10_000];
        dsp.process_i16_in_place(&mut buf);
        let ceil = (0.944_f32 * 32767.0) as i16;
        assert!(buf[0] <= ceil && buf[0] > ceil - 5);
        assert!(buf[1] >= -ceil && buf[1] < -ceil + 5);
    }

    #[test]
    fn ffmpeg_filter_chain_matches_settings() {
        let cfg = DspSettings {
            volume: 2.0,
            compressor: true,
            limiter: true,
            bass: 15,
            pitch: PitchMode::Demon,
            echo: true,
            fx: FxMode::None,
        };
        let s = build_ffmpeg_filter_str(&cfg);
        assert!(s.contains("volume=2.00"));
        assert!(s.contains("acompressor="));
        assert!(s.contains("alimiter=limit=0.99:level=0"));
        assert!(s.contains("bass=g=15:f=90"));
        assert!(s.contains("asetrate=33600,aresample=48000,atempo=1.4286"));
        assert!(s.contains("aecho="));

        let war = DspSettings::from_preset("war").unwrap();
        let ws = build_ffmpeg_filter_str(&war);
        assert!(ws.contains("asoftclip=type=tanh:param=3"));
        assert!(ws.contains("extrastereo=m=2.2"));
        assert!(ws.contains("alimiter=limit=0.99:level=0"));

        let chip = DspSettings {
            pitch: PitchMode::Chipmunk,
            ..Default::default()
        };
        assert_eq!(
            build_ffmpeg_filter_str(&chip),
            "aresample=48000,asetrate=76800,aresample=48000,atempo=0.625"
        );
    }

    #[test]
    fn pitch_resample_scales_length() {
        let input: Vec<i16> = (0..1600).map(|i| (i * 10) as i16).collect();
        let high = PcmDsp::apply_pitch_resample(&input, 1, PitchMode::Chipmunk);
        let low = PcmDsp::apply_pitch_resample(&input, 1, PitchMode::Demon);
        assert!(high.len() < input.len());
        assert!(low.len() > input.len());
    }
}
