//! Çıkarılan sözleri, şarkının içerik özetine göre diskte saklar. Dosya
//! taşınsa veya adı değişse de sözler bulunur.

use crate::lyrics::Lyrics;
use crate::{Error, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    fn path(&self, id: &str) -> Result<PathBuf> {
        // Kimlik dosya adına dönüşür; özet dışında bir şey kabul edilmez.
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::InvalidLyrics("şarkı kimliği hatalı".into()));
        }
        Ok(self.dir.join(format!("{id}.json")))
    }

    pub fn load(&self, id: &str) -> Result<Option<Lyrics>> {
        let path = self.path(id)?;
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let corrupt = |reason: String| Error::CorruptStore { path: path.clone(), reason };
        let lyrics: Lyrics = serde_json::from_slice(&bytes).map_err(|e| corrupt(e.to_string()))?;
        lyrics.validate().map_err(|e| corrupt(e.to_string()))?;
        Ok(Some(lyrics))
    }

    pub fn save(&self, id: &str, lyrics: &Lyrics) -> Result<()> {
        lyrics.validate()?;
        let bytes = serde_json::to_vec(lyrics).map_err(|e| Error::InvalidLyrics(e.to_string()))?;
        let path = self.path(id)?;
        // Okunamayan kayıtta kurtarılabilir düzeltmeler olabilir; üstüne yazılmaz.
        if matches!(self.load(id), Err(Error::CorruptStore { .. })) {
            fs::rename(&path, path.with_extension("json.bak"))?;
        }
        write_atomic(&path, &bytes)
    }
}

/// Yarım dosya bırakmaz: geçici dosyaya yazıp yerine taşır.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or_else(|| std::io::Error::from(ErrorKind::InvalidInput))?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn hash_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::lyrics::{Line, Word, FORMAT_VERSION};

    fn lyrics() -> Lyrics {
        let word = Word { text: "aşk".into(), start_ms: 1, end_ms: 2, confidence: 0.5 };
        Lyrics {
            version: FORMAT_VERSION,
            language: "tr".into(),
            duration_ms: 10,
            edited: true,
            lines: vec![Line { words: vec![word] }],
        }
    }

    #[test]
    fn save_then_load_roundtrips_and_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("yeni")).unwrap();
        let id = "a".repeat(64);
        assert_eq!(store.load(&id).unwrap(), None);
        store.save(&id, &lyrics()).unwrap();
        store.save(&id, &lyrics()).unwrap();
        assert_eq!(store.load(&id).unwrap(), Some(lyrics()));
    }

    #[test]
    fn path_like_ids_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        for id in ["", "../../x", &"g".repeat(64), &"a".repeat(63)] {
            assert!(store.save(id, &lyrics()).is_err());
            assert!(store.load(id).is_err());
        }
    }

    #[test]
    fn corrupt_record_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().into()).unwrap();
        let id = "b".repeat(64);
        fs::write(dir.path().join(format!("{id}.json")), b"{bozuk").unwrap();
        assert!(matches!(store.load(&id), Err(Error::CorruptStore { .. })));

        store.save(&id, &lyrics()).unwrap();
        assert_eq!(store.load(&id).unwrap(), Some(lyrics()));
        assert_eq!(fs::read(dir.path().join(format!("{id}.json.bak"))).unwrap(), b"{bozuk");
    }

    #[test]
    fn hash_matches_known_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("abc");
        fs::write(&path, b"abc").unwrap();
        assert_eq!(hash_file(&path).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
