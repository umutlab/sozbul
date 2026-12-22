//! Tanıma modelinin bir kerelik indirilmesi ve doğrulanması.

use crate::store::to_hex;
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const PARTIAL_PREFIX: &str = ".sozbul-indirme-";
const STALL_LIMIT: Duration = Duration::from_secs(60);
const CANCEL_POLL: Duration = Duration::from_millis(200);

pub struct ModelSpec {
    pub file_name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// Adres belirli bir sürüme sabitlenmiştir; içerik sonradan değişemez.
pub const MODEL: ModelSpec = ModelSpec {
    file_name: "ggml-large-v3-turbo-q5_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
    size: 574_041_195,
    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
};

impl ModelSpec {
    pub fn path(&self, dir: &Path) -> PathBuf {
        dir.join(self.file_name)
    }

    /// Dosya yalnızca özet doğrulandıktan sonra bu ada taşındığı için her
    /// açılışta yüzlerce MB'ı yeniden okumak yerine boyuta bakmak yeterlidir.
    pub fn is_ready(&self, dir: &Path) -> bool {
        std::fs::metadata(self.path(dir)).is_ok_and(|m| m.is_file() && m.len() == self.size)
    }

    /// `progress(inen, toplam)` yaklaşık her MB'ta bir çağrılır.
    pub fn download(&self, dir: &Path, cancel: &AtomicBool, progress: impl FnMut(u64, u64)) -> Result<()> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .user_agent("sozbul")
            .build()
            .into();
        let response = agent.get(self.url).call().map_err(|e| Error::Download(e.to_string()))?;
        let limit = self.size + 1;
        let chunks = read_in_background(move || response.into_body().into_with_config().limit(limit).reader());
        self.install(&chunks, STALL_LIMIT, dir, cancel, progress)
    }

    fn install(
        &self,
        chunks: &Receiver<std::io::Result<Vec<u8>>>,
        stall_limit: Duration,
        dir: &Path,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        // Hata, iptal ve yanlış özet durumunda geçici dosya kendiliğinden silinir.
        remove_partial_downloads(dir)?;
        let mut file = tempfile::Builder::new().prefix(PARTIAL_PREFIX).tempfile_in(dir)?;
        let mut hasher = Sha256::new();
        let mut received = 0;
        let mut last_data = Instant::now();
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let chunk = match chunks.recv_timeout(CANCEL_POLL) {
                Ok(chunk) => chunk.map_err(|e| Error::Download(e.to_string()))?,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) if last_data.elapsed() > stall_limit => {
                    return Err(Error::Download("bağlantı yanıt vermiyor".into()));
                }
                Err(RecvTimeoutError::Timeout) => continue,
            };
            last_data = Instant::now();
            received += chunk.len() as u64;
            if received > self.size {
                return Err(Error::Checksum);
            }
            hasher.update(&chunk);
            file.write_all(&chunk)?;
            progress(received, self.size);
        }
        if received < self.size {
            return Err(Error::Download("bağlantı erken kapandı".into()));
        }
        if to_hex(&hasher.finalize()) != self.sha256 {
            return Err(Error::Checksum);
        }
        file.as_file().sync_all()?;
        file.persist(self.path(dir)).map_err(|e| e.error)?;
        Ok(())
    }
}

/// İndirme sırasında uygulama kapanırsa geçici dosya yerinde kalır.
fn remove_partial_downloads(dir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(PARTIAL_PREFIX) {
            std::fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Ağ okuması süresiz bekleyebilir. Ayrı iş parçacığında yapılır ki iptal
/// düğmesi donmuş bağlantıda da çalışsın. Alıcı bırakılınca iş parçacığı biter.
fn read_in_background<R: Read>(open: impl FnOnce() -> R + Send + 'static) -> Receiver<std::io::Result<Vec<u8>>> {
    let (sender, receiver) = sync_channel(4);
    std::thread::spawn(move || {
        let mut reader = open();
        loop {
            let mut buffer = vec![0; 1 << 20];
            let chunk = match reader.read(&mut buffer) {
                Ok(0) => return,
                Ok(read) => {
                    buffer.truncate(read);
                    Ok(buffer)
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => Err(e),
            };
            let failed = chunk.is_err();
            if sender.send(chunk).is_err() || failed {
                return;
            }
        }
    });
    receiver
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const ABC: ModelSpec = ModelSpec {
        file_name: "abc.bin",
        url: "",
        size: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };

    fn install(content: &'static [u8], cancelled: bool) -> (Result<()>, bool, usize) {
        let dir = tempfile::tempdir().unwrap();
        let result = ABC.install(
            &read_in_background(move || content),
            STALL_LIMIT,
            dir.path(),
            &AtomicBool::new(cancelled),
            |_, _| {},
        );
        let files = std::fs::read_dir(dir.path()).unwrap().count();
        (result, ABC.is_ready(dir.path()), files)
    }

    #[test]
    fn verified_download_becomes_ready() {
        let (result, ready, files) = install(b"abc", false);
        assert!(result.is_ok() && ready);
        assert_eq!(files, 1);
    }

    #[test]
    fn bad_downloads_leave_nothing_behind() {
        for (content, cancelled) in [(&b"abd"[..], false), (b"ab", false), (b"abcd", false), (b"abc", true)] {
            let (result, ready, files) = install(content, cancelled);
            assert!(result.is_err() && !ready);
            assert_eq!(files, 0);
        }
    }

    #[test]
    fn stalled_connection_can_be_cancelled_and_times_out() {
        // Gönderen açık ama veri gelmiyor: donmuş bağlantı.
        let (_sender, chunks) = sync_channel(1);
        let dir = tempfile::tempdir().unwrap();
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| ABC.install(&chunks_forever(), STALL_LIMIT, dir.path(), &cancel, |_, _| {}));
            std::thread::sleep(Duration::from_millis(50));
            cancel.store(true, Ordering::Relaxed);
            assert!(matches!(waiting.join().unwrap(), Err(Error::Cancelled)));
        });
        let result = ABC.install(&chunks, Duration::ZERO, dir.path(), &AtomicBool::new(false), |_, _| {});
        assert!(matches!(result, Err(Error::Download(_))));
    }

    fn chunks_forever() -> Receiver<std::io::Result<Vec<u8>>> {
        let (sender, receiver) = sync_channel(1);
        std::mem::forget(sender);
        receiver
    }

    #[test]
    fn leftovers_of_an_interrupted_download_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(format!("{PARTIAL_PREFIX}x")), b"yarim").unwrap();
        std::fs::write(dir.path().join("baska.txt"), b"kalsin").unwrap();
        let chunks = read_in_background(|| &b"abc"[..]);
        ABC.install(&chunks, STALL_LIMIT, dir.path(), &AtomicBool::new(false), |_, _| {}).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        assert!(dir.path().join("baska.txt").exists());
    }

    #[test]
    fn missing_model_is_not_ready() {
        assert!(!MODEL.is_ready(Path::new("yok-boyle-bir-klasor")));
    }
}
