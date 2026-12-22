# Sözbul: tasarım

Durum: 2026-12-22 tarihinde onaylandı.

## Amaç
Kullanıcı bir şarkı dosyası verir. Uygulama sözleri cihaz üzerinde çıkarır ve
şarkı çalarken her kelimeyi söylendiği anda vurgular.

## Hedefler
- MP3, MP4/M4A (AAC-LC), WAV, FLAC, OGG Vorbis.
- Model bir kez indirildikten sonra tamamen çevrimdışı çalışma.
- İlerleme, iptal, otomatik veya elle dil seçimi.
- Kelimeye tıklayınca o ana atlama; kelime ve zaman düzeltme; kalıcı kayıt.
- LRC, SRT ve TXT dışa aktarma.
- Vulkan ile GPU, yoksa CPU.

## Kapsam dışı (ilk sürüm)
Vokal ayırma, karaoke videosu üretme, internetten söz arama.

## Olmaması gerekenler
- Ses verisinin cihazdan çıkması.
- Hataların sessizce yutulması.
- Kullanıcı düzeltmelerinin yeniden analizle habersiz silinmesi.

## Yaklaşımlar
1. **Rust + Tauri + whisper.cpp (seçildi):** hızlı, akıcı web arayüzü, tek kurulum.
2. egui: daha sade, fakat akıcı karaoke görünümü zor.
3. Python + WhisperX: zamanlama güçlü, kurulum ağır, Rust değil.

## Yapı
- `crates/sozbul-core`: arayüzden bağımsız mantık (çözme, yeniden örnekleme,
  tanıma, kelime birleştirme, dışa aktarma, önbellek, model indirme).
- `src-tauri`: ince komut katmanı.
- `ui`: çerçevesiz HTML/CSS/JS; çalışma zamanında dış bağlantı yok.

## Kurallar
- Önbellek anahtarı dosya içeriğinin SHA-256 özetidir.
- Model sabit HTTPS adresinden iner ve SHA-256 ile doğrulanır; geçici dosyaya
  yazılıp doğrulanınca yeniden adlandırılır.
- Arayüz yalnızca kullanıcının seçtiği dosyayı okuyabilir.
- Şarkı metni DOM'a yalnızca `textContent` ile yazılır.
