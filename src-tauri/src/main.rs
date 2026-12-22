#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Arayüz ile çekirdek arasındaki ince katman. Arayüz hiçbir komuta dosya yolu
//! göndermez: dosya her zaman Rust tarafında (iletişim kutusu, sürükleme veya
//! komut satırı) seçilir.

use serde::Serialize;
use sozbul_core::audio::{self, decode_to_16k_mono};
use sozbul_core::export::{render, Format};
use sozbul_core::lyrics::Lyrics;
use sozbul_core::model::MODEL;
use sozbul_core::store::{hash_file, Store};
use sozbul_core::transcribe::Transcriber;
use sozbul_core::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tauri::ipc::Channel;
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, State, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, FileDialogBuilder};

type CommandResult<T> = Result<T, String>;

const BUSY: &str = "Devam eden bir işlem var. Önce onu iptal et.";

struct AppState {
    store: Store,
    models: PathBuf,
    song: Mutex<Option<Song>>,
    job: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Clone)]
struct Song {
    id: String,
    path: PathBuf,
}

/// Aynı anda tek uzun iş. Bırakılınca (hata ve panikte de) yer açılır.
struct Job<'a> {
    state: &'a AppState,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        *lock(&self.state.job) = None;
    }
}

impl AppState {
    fn begin(&self) -> CommandResult<Job<'_>> {
        let mut slot = lock(&self.job);
        if slot.is_some() {
            return Err(BUSY.into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *slot = Some(Arc::clone(&cancel));
        Ok(Job { state: self, cancel })
    }

    fn current_song(&self) -> CommandResult<Song> {
        lock(&self.song).clone().ok_or_else(|| "Önce bir şarkı aç.".into())
    }
}

/// Korunan veriler tek atamayla değiştiği için panik sonrası da tutarlıdır.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    model_ready: bool,
    model_bytes: u64,
}

#[derive(Clone, Serialize)]
struct SongInfo {
    id: String,
    name: String,
    path: String,
    lyrics: Option<Lyrics>,
    warning: Option<String>,
}

#[derive(Clone, Serialize)]
struct Progress {
    done: u64,
    total: u64,
}

/// Uzun işleri arayüz iş parçacığının dışında çalıştırır.
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&AppHandle) -> CommandResult<T> + Send + 'static,
) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(move || work(&app)).await.map_err(|e| format!("Beklenmeyen hata: {e}"))?
}

/// Pencereye bağlı açılır; yoksa ana pencerenin arkasında kaybolabilir.
fn file_dialog(app: &AppHandle) -> FileDialogBuilder<tauri::Wry> {
    let dialog = app.dialog().file();
    match app.get_webview_window("main") {
        Some(window) => dialog.set_parent(&window),
        None => dialog,
    }
}

fn open_song(app: &AppHandle, path: &Path) -> CommandResult<SongInfo> {
    let state = app.state::<AppState>();
    let _job = state.begin()?;
    if !path.is_file() || !audio::is_supported_extension(path) {
        return Err(text(Error::UnsupportedAudio("dosya türü tanınmıyor".into())));
    }
    let id = hash_file(path).map_err(text)?;
    let (lyrics, warning) = match state.store.load(&id) {
        Ok(lyrics) => (lyrics, None),
        Err(e) => (None, Some(text(e))),
    };
    app.asset_protocol_scope().allow_file(path).map_err(text)?;
    let info = SongInfo {
        id: id.clone(),
        name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        path: path.to_str().ok_or("Dosya adında okunamayan karakterler var.")?.to_owned(),
        lyrics,
        warning,
    };
    *lock(&state.song) = Some(Song { id, path: path.to_owned() });
    Ok(info)
}

#[tauri::command]
fn app_status(state: State<'_, AppState>) -> Status {
    Status { model_ready: MODEL.is_ready(&state.models), model_bytes: MODEL.size }
}

#[tauri::command]
fn cancel_job(state: State<'_, AppState>) {
    if let Some(cancel) = lock(&state.job).as_ref() {
        cancel.store(true, Ordering::Relaxed);
    }
}

/// "Birlikte aç" veya komut satırıyla verilen şarkı.
#[tauri::command]
async fn startup_song(app: AppHandle) -> CommandResult<Option<SongInfo>> {
    blocking(app, |app| std::env::args_os().nth(1).map(|path| open_song(app, Path::new(&path))).transpose()).await
}

#[tauri::command]
async fn pick_song(app: AppHandle) -> CommandResult<Option<SongInfo>> {
    blocking(app, |app| {
        let picked = file_dialog(app).add_filter("Şarkı", audio::EXTENSIONS).blocking_pick_file();
        let Some(file) = picked else { return Ok(None) };
        open_song(app, &file.into_path().map_err(text)?).map(Some)
    })
    .await
}

#[tauri::command]
async fn download_model(app: AppHandle, on_progress: Channel<Progress>) -> CommandResult<()> {
    blocking(app, move |app| {
        let state = app.state::<AppState>();
        let job = state.begin()?;
        MODEL
            .download(&state.models, &job.cancel, |done, total| {
                // Pencere kapandıysa gönderim düşer; indirme bundan etkilenmez.
                let _ = on_progress.send(Progress { done, total });
            })
            .map_err(text)
    })
    .await
}

#[tauri::command]
async fn analyze(app: AppHandle, language: Option<String>, on_progress: Channel<Progress>) -> CommandResult<Lyrics> {
    blocking(app, move |app| {
        let state = app.state::<AppState>();
        let job = state.begin()?;
        let song = state.current_song()?;
        let samples = decode_to_16k_mono(&song.path, &job.cancel).map_err(text)?;
        let transcriber = Transcriber::load(&MODEL.path(&state.models)).map_err(text)?;
        let lyrics = transcriber
            .run(&samples, language.as_deref(), Arc::clone(&job.cancel), move |percent| {
                let _ = on_progress.send(Progress { done: percent.clamp(0, 100) as u64, total: 100 });
            })
            .map_err(text)?;
        state.store.save(&song.id, &lyrics).map_err(text)?;
        Ok(lyrics)
    })
    .await
}

#[tauri::command]
fn save_lyrics(state: State<'_, AppState>, id: String, mut lyrics: Lyrics) -> CommandResult<()> {
    if state.current_song()?.id != id {
        return Err("Açık şarkı değişti; düzeltme kaydedilmedi.".into());
    }
    lyrics.edited = true;
    state.store.save(&id, &lyrics).map_err(text)
}

/// Kullanıcı kaydetmekten vazgeçerse `false` döner.
#[tauri::command]
async fn export_lyrics(app: AppHandle, format: Format) -> CommandResult<bool> {
    blocking(app, move |app| {
        let state = app.state::<AppState>();
        let song = state.current_song()?;
        let lyrics = state.store.load(&song.id).map_err(text)?.ok_or("Bu şarkının kayıtlı sözü yok.")?;
        let stem = song.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let extension = format.extension();
        let target = file_dialog(app)
            .set_file_name(format!("{stem}.{extension}"))
            .add_filter(extension.to_uppercase(), &[extension])
            .blocking_save_file();
        let Some(target) = target else { return Ok(false) };
        std::fs::write(target.into_path().map_err(text)?, render(&lyrics, format)).map_err(|e| text(Error::Io(e)))?;
        Ok(true)
    })
    .await
}

fn handle_drop(app: AppHandle, path: PathBuf) {
    tauri::async_runtime::spawn_blocking(move || {
        let _ = match open_song(&app, &path) {
            Ok(song) => app.emit("song-opened", song),
            Err(message) => app.emit("song-error", message),
        };
    });
}

fn start(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data = app.path().app_local_data_dir()?;
    app.manage(AppState {
        store: Store::new(data.join("lyrics"))?,
        models: data.join("models"),
        song: Mutex::new(None),
        job: Mutex::new(None),
    });
    WebviewWindowBuilder::from_config(app.handle(), &app.config().app.windows[0])?.build()?;
    Ok(())
}

/// Konsol olmadığı için hata pencereyle gösterilir; yoksa uygulama sessizce kapanırdı.
fn fail_to_start(error: &dyn std::error::Error) -> ! {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Sözbul açılamadı")
        .set_description(format!("Birkaç saniye bekleyip yeniden dene.\n\nAyrıntı: {error}"))
        .show();
    std::process::exit(1)
}

fn main() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            start(app).unwrap_or_else(|error| fail_to_start(error.as_ref()));
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                if let Some(path) = paths.first() {
                    handle_drop(window.app_handle().clone(), path.clone());
                }
            }
            WindowEvent::CloseRequested { .. } => cancel_job(window.state()),
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            app_status,
            cancel_job,
            startup_song,
            pick_song,
            download_model,
            analyze,
            save_lyrics,
            export_lyrics
        ])
        .run(tauri::generate_context!());
    if let Err(error) = result {
        fail_to_start(&error);
    }
}
