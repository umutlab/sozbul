//! whisper.cpp ile söz tanıma.

use crate::audio::SAMPLE_RATE;
use crate::lyrics::{build_lines, Lyrics, RawToken, FORMAT_VERSION};
use crate::{Error, Result};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use whisper_rs::{
    get_lang_id, get_lang_str, DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext,
    WhisperContextParameters, WhisperSegment,
};

/// Bu düzeyin altındaki ses sessizliktir; model sessizlikte söz uydurur.
const SILENCE_RMS: f32 = 1e-4;

pub struct Transcriber {
    context: WhisperContext,
}

impl Transcriber {
    /// GPU desteğiyle derlendiyse GPU'yu, bulunamazsa CPU'yu kullanır.
    pub fn load(model: &Path) -> Result<Self> {
        // Kütüphanenin konsola yazmasını engeller.
        whisper_rs::install_logging_hooks();
        let mut parameters = WhisperContextParameters::default();
        parameters.dtw_parameters(DtwParameters {
            mode: DtwMode::ModelPreset { model_preset: DtwModelPreset::LargeV3Turbo },
            ..Default::default()
        });
        let context =
            WhisperContext::new_with_params(model, parameters).map_err(|e| Error::ModelLoad(e.to_string()))?;
        Ok(Self { context })
    }

    /// `language` boşsa dil otomatik bulunur. `progress` yüzde alır.
    pub fn run(
        &self,
        samples: &[f32],
        language: Option<&str>,
        cancel: Arc<AtomicBool>,
        progress: impl FnMut(i32) + 'static,
    ) -> Result<Lyrics> {
        if let Some(language) = language {
            // Bilinmeyen kod whisper.cpp içinde tanımsız sonuç verir.
            if language.contains('\0') || get_lang_id(language).is_none() {
                return Err(Error::Transcription("bilinmeyen dil".into()));
            }
        }
        let duration_ms = samples.len() as u64 * 1_000 / u64::from(SAMPLE_RATE);
        if is_silent(samples) {
            return Ok(lyrics(language.unwrap_or("tr"), duration_ms, &[]));
        }

        let mut params = FullParams::new(SamplingStrategy::BeamSearch { beam_size: 5, patience: -1.0 });
        params.set_language(language);
        params.set_n_threads(thread_count());
        params.set_token_timestamps(true);
        // Önceki metni taşımak nakaratlarda sonsuz tekrara yol açabiliyor.
        params.set_no_context(true);
        params.set_n_max_text_ctx(0);
        params.set_suppress_nst(true);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_progress_callback_safe(progress);
        // whisper-rs 0.16 geri çağrıyı F olarak kaydeder ama işaretçiyi
        // Box<dyn FnMut> olarak verir. F tam olarak bu tür olmazsa tanımsız
        // davranış oluşur; tür bildirimi bu yüzden gereklidir.
        let flag = Arc::clone(&cancel);
        let abort: Box<dyn FnMut() -> bool> = Box::new(move || flag.load(Ordering::Relaxed));
        params.set_abort_callback_safe::<_, Box<dyn FnMut() -> bool>>(abort);

        let mut state = self.context.create_state().map_err(|e| Error::ModelLoad(e.to_string()))?;
        // Çok kısa kayıtlarda model çalışmaz; sonuna sessizlik eklenir.
        let minimum = SAMPLE_RATE as usize * 3 / 2;
        let result = if samples.len() < minimum {
            let mut padded = samples.to_vec();
            padded.resize(minimum, 0.0);
            state.full(params, &padded)
        } else {
            state.full(params, samples)
        };
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        result.map_err(|e| Error::Transcription(e.to_string()))?;

        let end_of_text = self.context.token_eot();
        let segments = state.as_iter().map(|segment| read_tokens(&segment, end_of_text)).collect::<Result<Vec<_>>>()?;
        let detected = get_lang_str(state.full_lang_id_from_state()).unwrap_or("en");
        Ok(lyrics(language.unwrap_or(detected), duration_ms, &segments))
    }
}

fn lyrics(language: &str, duration_ms: u64, segments: &[Vec<RawToken>]) -> Lyrics {
    Lyrics {
        version: FORMAT_VERSION,
        language: language.to_owned(),
        duration_ms,
        edited: false,
        lines: build_lines(segments, duration_ms),
    }
}

fn is_silent(samples: &[f32]) -> bool {
    let energy: f64 = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    samples.is_empty() || (energy / samples.len() as f64).sqrt() < f64::from(SILENCE_RMS)
}

fn thread_count() -> i32 {
    let available = std::thread::available_parallelism().map_or(4, usize::from);
    (available / 2).clamp(1, 8) as i32
}

fn read_tokens(segment: &WhisperSegment<'_>, end_of_text: i32) -> Result<Vec<RawToken>> {
    let to_ms = |centis: i64| u64::try_from(centis).unwrap_or(0) * 10;
    let mut tokens = Vec::new();
    for token in (0..segment.n_tokens()).filter_map(|i| segment.get_token(i)) {
        // Metin sonundan büyük kimlikler zaman ve dil işaretleridir.
        if token.token_id() >= end_of_text {
            continue;
        }
        let data = token.token_data();
        let start = if data.t_dtw >= 0 { data.t_dtw } else { data.t0 };
        tokens.push(RawToken {
            bytes: token.to_bytes().map_err(|e| Error::Transcription(e.to_string()))?.to_vec(),
            start_ms: to_ms(start),
            end_ms: to_ms(data.t1),
            probability: token.token_probability(),
        });
    }
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_is_detected() {
        assert!(is_silent(&[]));
        assert!(is_silent(&[0.0; 100]));
        assert!(!is_silent(&[0.1; 100]));
    }
}
