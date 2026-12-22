//! Sözleri LRC, SRT ve düz metin olarak yazar.

use crate::lyrics::{Line, Lyrics};
use serde::Deserialize;
use std::fmt::Write;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Kelime zamanlı (gelişmiş) LRC.
    Lrc,
    Srt,
    Txt,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Lrc => "lrc",
            Self::Srt => "srt",
            Self::Txt => "txt",
        }
    }
}

fn lrc_time(ms: u64) -> String {
    let centis = ms / 10;
    format!("{:02}:{:02}.{:02}", centis / 6_000, centis / 100 % 60, centis % 100)
}

fn srt_time(ms: u64) -> String {
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1_000 % 60, ms % 1_000)
}

fn lrc_line(line: &Line) -> Option<String> {
    let (first, last) = (line.words.first()?, line.words.last()?);
    let words: Vec<String> = line.words.iter().map(|w| format!("<{}>{}", lrc_time(w.start_ms), w.text)).collect();
    Some(format!("[{}]{} <{}>\n", lrc_time(first.start_ms), words.join(" "), lrc_time(last.end_ms)))
}

pub fn render(lyrics: &Lyrics, format: Format) -> String {
    let mut out = String::new();
    match format {
        Format::Txt => {
            for line in &lyrics.lines {
                out.push_str(&line.text());
                out.push('\n');
            }
        }
        Format::Lrc => out.extend(lyrics.lines.iter().filter_map(lrc_line)),
        Format::Srt => {
            let lines = lyrics.lines.iter().filter_map(|l| Some((l, l.words.first()?, l.words.last()?)));
            for (index, (line, first, last)) in lines.enumerate() {
                // String'e yazmak başarısız olamaz.
                let _ = write!(
                    out,
                    "{}\n{} --> {}\n{}\n\n",
                    index + 1,
                    srt_time(first.start_ms),
                    srt_time(last.end_ms),
                    line.text()
                );
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::{Word, FORMAT_VERSION};

    fn lyrics() -> Lyrics {
        let word = |text: &str, start_ms, end_ms| Word { text: text.into(), start_ms, end_ms, confidence: 1.0 };
        Lyrics {
            version: FORMAT_VERSION,
            language: "tr".into(),
            duration_ms: 4_000_000,
            edited: false,
            lines: vec![
                Line { words: vec![word("Gel", 61_230, 61_500), word("aşkım", 61_600, 62_000)] },
                Line { words: vec![word("son", 3_661_005, 3_661_999)] },
            ],
        }
    }

    #[test]
    fn lrc_has_word_times_and_long_minutes() {
        assert_eq!(
            render(&lyrics(), Format::Lrc),
            "[01:01.23]<01:01.23>Gel <01:01.60>aşkım <01:02.00>\n[61:01.00]<61:01.00>son <61:01.99>\n"
        );
    }

    #[test]
    fn srt_is_numbered_with_hours() {
        assert_eq!(
            render(&lyrics(), Format::Srt),
            "1\n00:01:01,230 --> 00:01:02,000\nGel aşkım\n\n2\n01:01:01,005 --> 01:01:01,999\nson\n\n"
        );
    }

    #[test]
    fn txt_is_plain() {
        assert_eq!(render(&lyrics(), Format::Txt), "Gel aşkım\nson\n");
    }
}
