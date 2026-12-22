//! Söz veri modeli ve tanıma token'larından kelime/satır oluşturma.

use crate::{Error, Result};
use serde::{Deserialize, Serialize};

pub const FORMAT_VERSION: u32 = 1;

const MAX_LINE_CHARS: usize = 42;
const LINE_GAP_MS: u64 = 1_200;
/// Satır bu uzunluğa ulaştıysa cümle sonunda ya da virgülde bölünür.
const SENTENCE_BREAK_CHARS: usize = 12;
const CLAUSE_BREAK_CHARS: usize = 22;
/// Son hecesi uzayan kelime makul bir süre parlasın, sessizlikte takılı kalmasın.
const MAX_WORD_MS: u64 = 2_500;
const MIN_WORD_MS: u64 = 60;
/// Model bitişi başlangıçtan önce verdiğinde kelimenin sayılacağı süre.
const UNKNOWN_WORD_MS: u64 = 600;
/// Modelin verdiği kelime başlangıcı hep geç kalır ve gecikme, önceki kelimeye
/// uzaklıkla büyür. Değerler, kelime zamanları bilinen bir kayıtta seçildi ve
/// farklı hızdaki iki kayıtta doğrulandı (ortalama hata 100+ ms'den 50-70 ms'ye).
const ONSET_LAG_PERCENT: u64 = 80;
const MAX_ONSET_LAG_MS: u64 = 360;
const MAX_WORDS: usize = 50_000;
const MAX_WORD_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    /// 0 ile 1 arası; arayüz düşük değerleri "kontrol et" diye işaretler.
    pub confidence: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub words: Vec<Word>,
}

impl Line {
    pub fn text(&self) -> String {
        let words: Vec<&str> = self.words.iter().map(|w| w.text.as_str()).collect();
        words.join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lyrics {
    pub version: u32,
    pub language: String,
    pub duration_ms: u64,
    /// Kullanıcı elle düzelttiyse yeniden analizden önce onay istenir.
    pub edited: bool,
    pub lines: Vec<Line>,
}

impl Lyrics {
    /// Arayüzden veya diskten gelen veriyi kaydetmeden önce denetler.
    pub fn validate(&self) -> Result<()> {
        let invalid = |m: &str| Err(Error::InvalidLyrics(m.to_owned()));
        if self.version != FORMAT_VERSION {
            return invalid("bilinmeyen kayıt sürümü");
        }
        if self.language.len() > 16 || !self.language.chars().all(|c| c.is_ascii_alphanumeric()) {
            return invalid("dil kodu hatalı");
        }
        let mut count = 0;
        let mut previous = 0;
        for line in &self.lines {
            if line.words.is_empty() {
                return invalid("boş satır var");
            }
            for word in &line.words {
                count += 1;
                if count > MAX_WORDS {
                    return invalid("çok fazla kelime var");
                }
                if word.text.trim().is_empty() {
                    return invalid("boş kelime var");
                }
                if word.text.chars().count() > MAX_WORD_CHARS || word.text.chars().any(char::is_control) {
                    return invalid("kelime çok uzun ya da geçersiz karakter içeriyor");
                }
                if word.end_ms < word.start_ms {
                    return invalid("bir kelime başlamadan bitiyor");
                }
                if word.start_ms < previous {
                    return invalid("kelimelerin zamanı sıralı değil");
                }
                if !(0.0..=1.0).contains(&word.confidence) {
                    return invalid("güven değeri aralık dışında");
                }
                previous = word.start_ms;
            }
        }
        Ok(())
    }
}

/// Modelden gelen ham token. Tek bir harf birden çok token'a bölünebildiği için
/// metin değil bayt taşır.
#[derive(Debug, Clone)]
pub struct RawToken {
    pub bytes: Vec<u8>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub probability: f32,
}

struct Pending {
    bytes: Vec<u8>,
    start_ms: u64,
    end_ms: u64,
    probabilities: Vec<f32>,
}

impl Pending {
    fn finish(self) -> Option<Word> {
        let text = String::from_utf8_lossy(&self.bytes);
        let text: String =
            text.chars().filter(|c| !matches!(c, '♪' | '♫' | '♩' | '♬' | '\u{fffd}') && !c.is_control()).collect();
        // Uzayan notalarda model boşluksuz yüzlerce harf üretebiliyor.
        let text: String = text.trim().chars().take(MAX_WORD_CHARS).collect();
        if text.is_empty() {
            return None;
        }
        let confidence = self.probabilities.iter().sum::<f32>() / self.probabilities.len() as f32;
        Some(Word {
            text,
            start_ms: self.start_ms,
            end_ms: self.end_ms,
            confidence: if confidence.is_finite() { confidence.clamp(0.0, 1.0) } else { 0.0 },
        })
    }
}

/// Boşluk kullanmayan yazılar (Çince, Japonca, Tayca vb.).
fn is_unspaced_script(c: char) -> bool {
    matches!(c as u32,
        0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF
        | 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

fn starts_new_word(current: &[u8], next: &[u8]) -> bool {
    if next.first() == Some(&b' ') {
        return true;
    }
    let (Ok(current), Ok(next)) = (std::str::from_utf8(current), std::str::from_utf8(next)) else {
        return false;
    };
    match (current.chars().last(), next.chars().next()) {
        (Some(_), Some(n)) => is_unspaced_script(n),
        _ => false,
    }
}

fn merge_words(tokens: &[RawToken]) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut current: Option<Pending> = None;
    let mut push = |p: Option<Pending>| {
        let Some(word) = p.and_then(Pending::finish) else { return };
        // Tek başına kalan noktalama önceki kelimeye aittir.
        if !word.text.chars().any(char::is_alphanumeric) {
            if let Some(last) = words.last_mut() {
                if last.text.chars().count() + word.text.chars().count() <= MAX_WORD_CHARS {
                    last.text.push_str(&word.text);
                }
                return;
            }
        }
        words.push(word);
    };
    for token in tokens.iter().filter(|t| !t.bytes.is_empty()) {
        match current.as_mut() {
            Some(c) if !starts_new_word(&c.bytes, &token.bytes) => {
                c.bytes.extend_from_slice(&token.bytes);
                c.end_ms = c.end_ms.max(token.end_ms);
                c.probabilities.push(token.probability);
            }
            _ => {
                push(current.take());
                current = Some(Pending {
                    bytes: token.bytes.clone(),
                    start_ms: token.start_ms,
                    end_ms: token.end_ms,
                    probabilities: vec![token.probability],
                });
            }
        }
    }
    push(current);
    words
}

/// "[Müzik]", "(Alkış)" gibi, söz olmayan açıklamalar.
fn is_annotation(words: &[Word]) -> bool {
    let (Some(first), Some(last)) = (words.first(), words.last()) else { return true };
    let last = last.text.trim_end_matches(['.', '!', '?', ',']);
    (first.text.starts_with('[') && last.ends_with(']'))
        || (first.text.starts_with('(') && last.ends_with(')'))
        || (first.text.starts_with('*') && last.ends_with('*'))
}

/// Whisper'ın sözsüz bölümlerde uydurduğu, altyazı verisinden kalma kalıplar.
/// Yalnızca bölümün tamamı eşleşirse atılır.
fn is_known_hallucination(words: &[Word]) -> bool {
    const PHRASES: &[&str] = &[
        "altyazı m k",
        "altyazı mk",
        "abone olmayı unutmayın",
        "izlediğiniz için teşekkürler",
        "izlediğiniz için teşekkür ederim",
        "thanks for watching",
        "thank you for watching",
        "subtitles by the amara org community",
    ];
    let joined: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
    let normalized: String = joined
        .join(" ")
        .to_lowercase()
        // "İ" küçülünce ayrı bir birleşen nokta bırakır.
        .replace('\u{307}', "")
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let normalized = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    PHRASES.contains(&normalized.as_str())
}

/// Model kelimenin bitişini başlangıcından önce verebilir; o bitişe güvenilmez.
fn gap_after(previous: &Word, next: &Word) -> u64 {
    next.start_ms.saturating_sub(previous.end_ms.max(previous.start_ms))
}

fn is_fragment(line: &Line) -> bool {
    let text = line.text();
    text.chars().count() < SENTENCE_BREAK_CHARS && text.ends_with(char::is_alphanumeric)
}

fn ends_phrase(line: &Line, chars: usize) -> bool {
    let Some(last) = line.words.last().and_then(|w| w.text.trim_end_matches(['"', '”', '’']).chars().last()) else {
        return false;
    };
    match last {
        '.' | '!' | '?' | '…' | '。' => chars >= SENTENCE_BREAK_CHARS,
        ',' | ';' | ':' | '،' | '、' => chars >= CLAUSE_BREAK_CHARS,
        _ => false,
    }
}

/// Bölümleri ekranda okunacak satırlara çevirir ve zamanları tutarlı hale getirir.
pub fn build_lines(segments: &[Vec<RawToken>], duration_ms: u64) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut segments: Vec<Vec<Word>> = segments.iter().map(|tokens| merge_words(tokens)).collect();
    correct_onsets(segments.iter_mut().flatten());
    for words in segments {
        if is_annotation(&words) || is_known_hallucination(&words) {
            continue;
        }
        // Model bazen cümleyi ortadan böler; yarım kalan kısa satır devam eder.
        let mut line = lines.pop_if(|l| is_fragment(l)).unwrap_or_default();
        let mut chars = line.text().chars().count();
        for word in words {
            let length = word.text.chars().count();
            let gap = line.words.last().map_or(0, |p| gap_after(p, &word));
            if !line.words.is_empty()
                && (chars + 1 + length > MAX_LINE_CHARS || gap > LINE_GAP_MS || ends_phrase(&line, chars))
            {
                lines.push(std::mem::take(&mut line));
                chars = 0;
            }
            chars += length + usize::from(!line.words.is_empty());
            line.words.push(word);
        }
        if !line.words.is_empty() {
            lines.push(line);
        }
    }
    normalize_times(&mut lines, duration_ms);
    lines
}

fn correct_onsets<'a>(words: impl Iterator<Item = &'a mut Word>) {
    let mut previous = None;
    for word in words {
        let measured = word.start_ms;
        let lag = previous.map_or(MAX_ONSET_LAG_MS, |p| measured.saturating_sub(p) * ONSET_LAG_PERCENT / 100);
        word.start_ms = measured.saturating_sub(lag.min(MAX_ONSET_LAG_MS));
        previous = Some(measured);
    }
}

fn normalize_times(lines: &mut [Line], duration_ms: u64) {
    let mut words: Vec<&mut Word> = lines.iter_mut().flat_map(|l| l.words.iter_mut()).collect();
    let mut previous = 0;
    for word in &mut words {
        word.start_ms = word.start_ms.clamp(previous, duration_ms.max(previous));
        previous = word.start_ms;
    }
    let mut next_start = duration_ms;
    for word in words.iter_mut().rev() {
        let latest = next_start.max(word.start_ms).min(word.start_ms + MAX_WORD_MS);
        let end = if word.end_ms > word.start_ms { word.end_ms } else { word.start_ms + UNKNOWN_WORD_MS };
        word.end_ms = end.max(word.start_ms + MIN_WORD_MS).min(latest);
        next_start = word.start_ms;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn token(text: &[u8], start_ms: u64, end_ms: u64) -> RawToken {
        RawToken { bytes: text.to_vec(), start_ms, end_ms, probability: 0.9 }
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines.iter().map(Line::text).collect()
    }

    fn sample() -> Lyrics {
        Lyrics {
            version: FORMAT_VERSION,
            language: "tr".into(),
            duration_ms: 2_000,
            edited: false,
            lines: build_lines(&[vec![token(b" bir", 0, 400), token(b" iki", 500, 900)]], 2_000),
        }
    }

    #[test]
    fn turkish_letter_split_across_tokens_survives() {
        // "ş" = C5 9F, iki ayrı token'da.
        let tokens =
            vec![token(b" a", 0, 100), token(&[0xC5], 100, 150), token(&[0x9F], 150, 200), token(b"k", 200, 300)];
        let lines = build_lines(&[tokens], 1_000);
        assert_eq!(texts(&lines), ["aşk"]);
        assert_eq!((lines[0].words[0].start_ms, lines[0].words[0].end_ms), (0, 300));
    }

    #[test]
    fn leading_space_starts_a_word_and_punctuation_attaches() {
        let tokens =
            vec![token(b" Sen", 0, 200), token(b" gel", 300, 500), token(b"din", 500, 700), token(b" ,", 700, 710)];
        assert_eq!(texts(&build_lines(&[tokens], 1_000)), ["Sen geldin,"]);
    }

    #[test]
    fn unspaced_scripts_split_per_token() {
        let tokens =
            vec![token("我".as_bytes(), 0, 200), token("爱".as_bytes(), 200, 400), token("你".as_bytes(), 400, 600)];
        assert_eq!(build_lines(&[tokens], 1_000)[0].words.len(), 3);
    }

    #[test]
    fn times_are_ordered_and_inside_the_song() {
        let tokens = vec![token(b" a", 500, 900), token(b" b", 400, 9_000), token(b" c", 1_200, 99_000)];
        let lines = build_lines(&[tokens], 2_000);
        let words: Vec<&Word> = lines.iter().flat_map(|l| &l.words).collect();
        for pair in words.windows(2) {
            assert!(pair[0].start_ms <= pair[1].start_ms);
            assert!(pair[0].end_ms <= pair[1].start_ms);
        }
        assert!(words.iter().all(|w| w.end_ms >= w.start_ms && w.end_ms <= 2_000));
    }

    #[test]
    fn late_onsets_are_pulled_back_in_proportion_to_the_gap() {
        let tokens = vec![token(b" a", 1_000, 1_100), token(b" b", 1_200, 1_300), token(b" c", 3_000, 3_300)];
        let lines = build_lines(&[tokens], 5_000);
        let starts: Vec<u64> = lines.iter().flat_map(|l| &l.words).map(|w| w.start_ms).collect();
        assert_eq!(starts, [640, 1_040, 2_640]);
    }

    #[test]
    fn long_lines_and_long_gaps_break() {
        let long: Vec<RawToken> = (0..20).map(|i| token(b" kelime", i * 100, i * 100 + 90)).collect();
        let lines = build_lines(&[long], 5_000);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|l| l.text().chars().count() <= MAX_LINE_CHARS));

        let gap = vec![token(b" bir", 0, 300), token(b" iki", 4_000, 4_300)];
        assert_eq!(texts(&build_lines(&[gap], 5_000)), ["bir", "iki"]);
    }

    #[test]
    fn lines_prefer_to_break_at_punctuation() {
        let text = " Walking through the silver rain tonight, I can hear your voice. Hey! Hey! Carry me home";
        let tokens: Vec<RawToken> = text
            .split_inclusive(' ')
            .filter(|w| w.trim() != "")
            .enumerate()
            .map(|(i, w)| token(format!(" {}", w.trim()).as_bytes(), i as u64 * 300, i as u64 * 300 + 280))
            .collect();
        assert_eq!(
            texts(&build_lines(&[tokens], 20_000)),
            ["Walking through the silver rain tonight,", "I can hear your voice.", "Hey! Hey! Carry me home"]
        );
    }

    #[test]
    fn word_ending_before_it_starts_neither_splits_the_line_nor_flashes() {
        // Gerçek MP3 çıktısı: "I" 3200'de başlıyor ama 2300'de bitmiş görünüyordu.
        let first = Word { text: "I".into(), start_ms: 3_200, end_ms: 2_300, confidence: 0.9 };
        let second = Word { text: "can".into(), start_ms: 3_604, end_ms: 2_500, confidence: 0.9 };
        assert!(gap_after(&first, &second) < LINE_GAP_MS);
        let mut lines = vec![Line { words: vec![first, second] }];
        normalize_times(&mut lines, 10_000);
        assert_eq!((lines[0].words[0].end_ms, lines[0].words[1].end_ms), (3_604, 4_204));
    }

    #[test]
    fn short_fragment_joins_the_next_segment_unless_far_away() {
        let near = [vec![token(b" I", 0, 300)], vec![token(b" can", 400, 700), token(b" hear", 700, 900)]];
        assert_eq!(texts(&build_lines(&near, 9_000)), ["I can hear"]);
        let far = [vec![token(b" I", 0, 300)], vec![token(b" can", 5_000, 5_300)]];
        assert_eq!(texts(&build_lines(&far, 9_000)), ["I", "can"]);
        let finished = [vec![token(b" Hey!", 0, 300)], vec![token(b" can", 400, 700)]];
        assert_eq!(texts(&build_lines(&finished, 9_000)), ["Hey!", "can"]);
    }

    #[test]
    fn runaway_model_output_still_produces_valid_lyrics() {
        let mut tokens = vec![token(b" a", 0, 100)];
        tokens.extend((0..500).map(|_| token(b"la", 100, 200)));
        tokens.extend((0..500).map(|_| token(b" !", 200, 300)));
        let mut lyrics = sample();
        lyrics.lines = build_lines(&[tokens], 2_000);
        assert!(lyrics.validate().is_ok());
    }

    #[test]
    fn annotations_and_known_hallucinations_are_dropped() {
        let segments = vec![
            vec![token("[Müzik]".as_bytes(), 0, 100)],
            vec![token(" ♪".as_bytes(), 100, 200)],
            vec![token(" Altyazı".as_bytes(), 200, 300), token(b" M", 300, 320), token(b".K.", 320, 340)],
            vec![
                token(" İzlediğiniz".as_bytes(), 340, 350),
                token(" için".as_bytes(), 350, 360),
                token(" teşekkürler.".as_bytes(), 360, 370),
            ],
            vec![token(b" merhaba", 400, 500)],
        ];
        assert_eq!(texts(&build_lines(&segments, 1_000)), ["merhaba"]);
    }

    #[test]
    fn validate_accepts_good_and_rejects_bad() {
        assert!(sample().validate().is_ok());

        let mut empty_word = sample();
        empty_word.lines[0].words[0].text = "  ".into();
        assert!(empty_word.validate().is_err());

        let mut newline = sample();
        newline.lines[0].words[0].text = "a\nb".into();
        assert!(newline.validate().is_err());

        let mut backwards = sample();
        backwards.lines[0].words[0].start_ms = 900;
        assert!(backwards.validate().is_err());

        let mut nan = sample();
        nan.lines[0].words[0].confidence = f32::NAN;
        assert!(nan.validate().is_err());

        let mut language = sample();
        language.language = "../x".into();
        assert!(language.validate().is_err());
    }
}
