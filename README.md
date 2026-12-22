# Sözbul

Şarkı dosyasını ver, sözlerini çıkarsın ve şarkı çalarken her kelimeyi
söylendiği anda göstersin. Tanıma bilgisayarında yapılır; şarkıların dışarı
gönderilmez.

![Oynatıcı ekranı](docs/ekran.png)

## Özellikler

- MP3, MP4/M4A (AAC-LC), WAV, FLAC ve OGG Vorbis
- Kelime kelime vurgu; kelimeye tıklayınca şarkı oraya atlar
- Sarma çubuğunda söz olan bölümleri gösteren söz haritası
- Kelimeleri ve zamanlarını düzeltme; düzeltmeler kalıcıdır
- LRC (kelime zamanlı), SRT ve düz metin olarak dışa aktarma
- Vulkan destekli ekran kartıyla hızlanma, yoksa işlemciyle çalışma

İlk kullanımda 574 MB'lık [Whisper large-v3-turbo](https://huggingface.co/ggerganov/whisper.cpp)
modeli bir kez indirilir ve SHA-256 ile doğrulanır. Sonrasında internet
gerekmez.

## İndir

Windows 10/11 (64 bit) kurulumu [Releases](https://github.com/umutlab/sozbul/releases/latest)
sayfasındadır. Kurulum dosyası imzalı olmadığı için Windows uyarı verebilir:
**Ek bilgi → Yine de çalıştır**.

## Ne kadar doğru?

Şarkıda söz tanımak konuşma tanımaktan zordur. Yoğun müzikte, rap'te ve
bağırarak söylenen bölümlerde yanlış kelimeler çıkar. Emin olunamayan kelimeler
düzeltme ekranında altı noktalı gösterilir. Şarkının dilini elle seçmek sonucu
iyileştirir.

Kelime zamanlaması, zamanları bilinen üç sentetik İngilizce konuşma kaydında
(biri müzik eklenmiş, toplam 102 kelime) ölçüldü: hatanın medyanı 26-45 ms,
kelimelerin %90'ında 183 ms'nin altında. Gerçek şarkılarda ölçüm henüz
yapılmadı.

## Kaynaktan derleme

Gerekenler: [Rust](https://rustup.rs) 1.88+, Node.js 20+, CMake, LLVM (libclang)
ve [Vulkan SDK](https://vulkan.lunarg.com). Windows'ta ayrıca Visual Studio C++
derleme araçları, Linux'ta [Tauri bağımlılıkları](https://tauri.app/start/prerequisites/).

```sh
npm install
npm run build
```

**Windows:** Vulkan derlemesi çok uzun yollar ürettiği için kısa bir hedef klasör
gerekir, yoksa `FTK1011` hatası alırsın:

```powershell
$env:CARGO_TARGET_DIR = "C:\szb"
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
npm run build
```

Vulkan olmadan, yalnızca işlemci için: `npm run build -- -- --no-default-features`

Ekran kartı olmadan tanıma belirgin biçimde yavaştır: Ryzen 5 5500'de 20 saniyelik
kayıt 46 saniye sürdü. İşlemcinin AVX2 desteklemesi gerekir.

Şimdiye kadar yalnızca Windows'ta denendi. Kaynaktan derlenen Vulkan'lı sürüm,
ekran kartı sürücüsüyle gelen `vulkan-1.dll` dosyasına ihtiyaç duyar; Releases'teki
kurulum bu dosyayı içerir.

## Geliştirme

```sh
cargo test -p sozbul-core
cargo clippy -p sozbul-core --all-targets -- -D warnings
npm test
```

Mantığın tamamı `crates/sozbul-core` içindedir; `src-tauri` ince bir katman,
`ui` ise çerçevesiz HTML/CSS/JS'tir. Kararların gerekçesi
[tasarım belgesinde](docs/superpowers/specs/2026-12-22-sozbul-design.md),
adımlar [planda](docs/superpowers/plans/2026-12-22-sozbul.md).

Yeni sürüm: `Cargo.toml` içindeki sürümü yükselt, `v<sürüm>` etiketini gönder.
Kurulum GitHub Actions'ta derlenir, denenir ve yayınlanır.

Hata bildirimi ve katkı memnuniyetle karşılanır. Hata bildirirken şarkının
kendisini değil, biçimini ve dilini yaz.

## Lisans

[MIT](LICENSE). Bricolage Grotesque yazı tipi [SIL OFL 1.1](ui/fonts/OFL.txt)
ile lisanslıdır. Çıkardığın sözlerin telif hakkı eser sahiplerine aittir.
