use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

/// Mesajlar doğrudan kullanıcıya gösterilir; bu yüzden Türkçedir ve ne
/// yapılabileceğini söyler.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("İşlem iptal edildi.")]
    Cancelled,
    #[error("Bu dosya açılamadı. Desteklenen biçimler: MP3, MP4/M4A (AAC-LC), WAV, FLAC, OGG Vorbis. ({0})")]
    UnsupportedAudio(String),
    #[error("Dosyada ses bulunamadı.")]
    NoAudio,
    #[error("Dosya çok uzun. En fazla {0} dakikalık dosya analiz edilebilir.")]
    TooLong(u64),
    #[error("Söz modeli yüklenemedi. Uygulamayı yeniden başlatıp tekrar dene. ({0})")]
    ModelLoad(String),
    #[error("Sözler çıkarılamadı. ({0})")]
    Transcription(String),
    #[error("Model indirilemedi. İnternet bağlantını kontrol edip tekrar dene. ({0})")]
    Download(String),
    #[error("İnen model doğrulanamadı ve silindi. Tekrar indir.")]
    Checksum,
    #[error("Sözler geçersiz: {0}")]
    InvalidLyrics(String),
    #[error("Kayıtlı sözler okunamadı: {path} ({reason})")]
    CorruptStore { path: PathBuf, reason: String },
    #[error("Dosya işlemi başarısız: {0}")]
    Io(#[from] std::io::Error),
}
