//! Ses dosyasını tanıma modelinin beklediği 16 kHz tek kanala çevirir.

use crate::{Error, Result};
use std::f64::consts::PI;
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as MediaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

pub const SAMPLE_RATE: u32 = 16_000;
pub const MAX_MINUTES: u64 = 120;
pub const EXTENSIONS: &[&str] = &["mp3", "mp4", "m4a", "wav", "flac", "ogg", "oga"];

pub fn is_supported_extension(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// `cancel` true olursa en geç bir paket sonra `Error::Cancelled` döner.
pub fn decode_to_16k_mono(path: &Path, cancel: &AtomicBool) -> Result<Vec<f32>> {
    let unsupported = |e: MediaError| Error::UnsupportedAudio(e.to_string());
    let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
        .map_err(unsupported)?;
    let track = format.default_track(TrackType::Audio).ok_or(Error::NoAudio)?;
    let track_id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or(Error::NoAudio)?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(unsupported)?;

    let mut mono: Vec<f32> = Vec::new();
    let mut interleaved: Vec<f32> = Vec::new();
    let mut rate = 0;
    let mut last_error = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) | Err(MediaError::ResetRequired) => break,
            // Sonu kesik dosyalarda o ana kadar çözülen kısım kullanılabilir.
            Err(MediaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(unsupported(e)),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // Tek bozuk paket tüm şarkıyı geçersiz kılmaz.
            Err(e @ (MediaError::DecodeError(_) | MediaError::IoError(_))) => {
                last_error = Some(e.to_string());
                continue;
            }
            Err(e) => return Err(unsupported(e)),
        };
        let packet_rate = decoded.spec().rate();
        let channels = decoded.spec().channels().count();
        if packet_rate == 0 || channels == 0 {
            continue;
        }
        // Bozuk başlıktaki uçuk hız, yeniden örneklemede belleği tüketir.
        if !(1_000..=768_000).contains(&packet_rate) {
            return Err(Error::UnsupportedAudio(format!("geçersiz örnekleme hızı: {packet_rate}")));
        }
        if rate == 0 {
            rate = packet_rate;
        } else if rate != packet_rate {
            return Err(Error::UnsupportedAudio("örnekleme hızı dosya içinde değişiyor".into()));
        }
        interleaved.clear();
        decoded.copy_to_vec_interleaved(&mut interleaved);
        mono.extend(interleaved.chunks_exact(channels).map(|frame| {
            let mean = frame.iter().sum::<f32>() / channels as f32;
            if mean.is_finite() {
                mean
            } else {
                0.0
            }
        }));
        if mono.len() as u64 > u64::from(rate) * 60 * MAX_MINUTES {
            return Err(Error::TooLong(MAX_MINUTES));
        }
    }
    if mono.is_empty() {
        return Err(last_error.map_or(Error::NoAudio, Error::UnsupportedAudio));
    }
    Ok(resample(&mono, rate, SAMPLE_RATE))
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Hann pencereli sinc ile çok fazlı yeniden örnekleme. Hız düşürürken
/// katlanmayı önlemek için kesim frekansı çıkışa göre ayarlanır.
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() || from == 0 || to == 0 {
        return input.to_vec();
    }
    const ZERO_CROSSINGS: f64 = 24.0;
    let divisor = gcd(from, to);
    let (up, down) = (u64::from(to / divisor), u64::from(from / divisor));
    let cutoff = 0.95 * (f64::from(to) / f64::from(from)).min(1.0);
    let half = (ZERO_CROSSINGS / cutoff).ceil() as i64;
    let taps = (2 * half + 1) as usize;

    let mut table = Vec::with_capacity(up as usize * taps);
    for phase in 0..up {
        let fraction = phase as f64 / up as f64;
        let row: Vec<f64> = (-half..=half)
            .map(|k| {
                let x = k as f64 - fraction;
                let window = if x.abs() > half as f64 { 0.0 } else { 0.5 + 0.5 * (PI * x / half as f64).cos() };
                let angle = PI * x * cutoff;
                let sinc = if angle.abs() < 1e-9 { 1.0 } else { angle.sin() / angle };
                sinc * window
            })
            .collect();
        // Her fazda toplam kazanç 1 olsun.
        let sum: f64 = row.iter().sum();
        table.extend(row.iter().map(|v| (v / sum) as f32));
    }

    let output_len = (input.len() as u64 * up).div_ceil(down);
    (0..output_len)
        .map(|n| {
            let position = n * down;
            let first = (position / up) as i64 - half;
            let phase = (position % up) as usize;
            let kernel = &table[phase * taps..(phase + 1) * taps];
            let skip = (-first).max(0) as usize;
            let begin = first.max(0) as usize;
            kernel.iter().skip(skip).zip(input.get(begin..).unwrap_or_default()).map(|(k, s)| k * s).sum()
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: u32, seconds: f64) -> Vec<f32> {
        (0..(f64::from(rate) * seconds) as usize)
            .map(|i| (2.0 * PI * hz * i as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn write_wav(path: &Path, channels: u16, rate: u32, frames: &[Vec<f32>]) {
        let spec = hound::WavSpec {
            channels,
            sample_rate: rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for frame in frames {
            for sample in frame {
                writer.write_sample(*sample).unwrap();
            }
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn resampling_keeps_duration_and_audible_tone() {
        for rate in [44_100, 48_000, 22_050, 8_000] {
            let output = resample(&tone(1_000.0, rate, 1.0), rate, SAMPLE_RATE);
            assert!((output.len() as i64 - 16_000).abs() <= 1, "{rate}: {}", output.len());
            let expected = tone(1_000.0, SAMPLE_RATE, 1.0);
            let error: Vec<f32> =
                output[1_000..15_000].iter().zip(&expected[1_000..15_000]).map(|(a, b)| a - b).collect();
            assert!(rms(&error) < 0.01, "{rate}: hata {}", rms(&error));
        }
    }

    #[test]
    fn resampling_suppresses_aliasing() {
        let output = resample(&tone(12_000.0, 44_100, 1.0), 44_100, SAMPLE_RATE);
        assert!(rms(&output[1_000..15_000]) < 0.01);
    }

    #[test]
    fn stereo_wav_is_mixed_to_mono() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("şarkı.wav");
        write_wav(&path, 2, 16_000, &vec![vec![0.5, 0.1]; 16_000]);
        let samples = decode_to_16k_mono(&path, &AtomicBool::new(false)).unwrap();
        assert_eq!(samples.len(), 16_000);
        assert!((samples[8_000] - 0.3).abs() < 1e-4);
    }

    #[test]
    fn broken_and_empty_files_give_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bozuk.mp3");
        for content in [&b""[..], &[0x42; 5_000][..]] {
            std::fs::write(&path, content).unwrap();
            assert!(decode_to_16k_mono(&path, &AtomicBool::new(false)).is_err());
        }
        let silent = dir.path().join("bos.wav");
        write_wav(&silent, 1, 16_000, &[]);
        assert!(decode_to_16k_mono(&silent, &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn absurd_sample_rate_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_wav(&path, 1, 400_000_001, &vec![vec![0.1]; 1_000]);
        assert!(matches!(decode_to_16k_mono(&path, &AtomicBool::new(false)), Err(Error::UnsupportedAudio(_))));
    }

    #[test]
    fn cancel_stops_decoding() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_wav(&path, 1, 16_000, &vec![vec![0.1]; 16_000]);
        assert!(matches!(decode_to_16k_mono(&path, &AtomicBool::new(true)), Err(Error::Cancelled)));
    }

    #[test]
    fn extension_check_ignores_case() {
        assert!(is_supported_extension(Path::new("a.MP3")));
        assert!(!is_supported_extension(Path::new("a.exe")));
        assert!(!is_supported_extension(Path::new("mp3")));
    }
}
