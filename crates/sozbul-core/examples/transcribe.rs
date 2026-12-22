//! Komut satırından deneme:
//! `cargo run --release --example transcribe -- <model.bin> <şarkı> [dil] [iptal-ms]`

use sozbul_core::audio::decode_to_16k_mono;
use sozbul_core::export::{render, Format};
use sozbul_core::transcribe::Transcriber;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [model, song, rest @ ..] = args.as_slice() else {
        return Err("kullanım: transcribe <model.bin> <şarkı> [dil] [iptal-ms]".into());
    };
    let language = rest.first().map(String::as_str).filter(|l| *l != "auto");
    let cancel = Arc::new(AtomicBool::new(false));

    let start = Instant::now();
    let samples = decode_to_16k_mono(Path::new(song), &cancel)?;
    eprintln!("çözme: {:?}, {} sn ses", start.elapsed(), samples.len() / 16_000);
    let start = Instant::now();
    let transcriber = Transcriber::load(Path::new(model))?;
    eprintln!("model: {:?}", start.elapsed());

    if let Some(delay) = rest.get(1) {
        let (flag, delay) = (Arc::clone(&cancel), Duration::from_millis(delay.parse()?));
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            flag.store(true, Ordering::Relaxed);
        });
    }
    let start = Instant::now();
    let result = transcriber.run(&samples, language, cancel, |p| eprintln!("%{p}"));
    eprintln!("tanıma: {:?}", start.elapsed());
    let lyrics = result?;
    eprintln!("dil: {}", lyrics.language);
    print!("{}", render(&lyrics, Format::Lrc));
    Ok(())
}
