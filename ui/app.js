import { deleteWord, flatten, formatTime, insertWordAfter, updateWord, wordAt } from "./sync.js";

const { invoke, Channel, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

const LANGUAGES = [
  ["", "Otomatik bul"], ["tr", "Türkçe"], ["en", "İngilizce"], ["de", "Almanca"], ["ar", "Arapça"],
  ["az", "Azerbaycanca"], ["bg", "Bulgarca"], ["zh", "Çince"], ["da", "Danca"], ["id", "Endonezce"],
  ["fa", "Farsça"], ["nl", "Felemenkçe"], ["fr", "Fransızca"], ["hi", "Hintçe"], ["es", "İspanyolca"],
  ["sv", "İsveççe"], ["it", "İtalyanca"], ["ja", "Japonca"], ["kk", "Kazakça"], ["ko", "Korece"],
  ["pl", "Lehçe"], ["pt", "Portekizce"], ["ro", "Rumence"], ["ru", "Rusça"], ["uk", "Ukraynaca"], ["el", "Yunanca"],
];
const PLAY = "M8 5v14l11-7z";
const PAUSE = "M7 5h4v14H7zM13 5h4v14h-4z";
const DOUBTFUL = 0.5;
const NUDGE_MS = 50;

const audio = $("audio");
const calmMotion = matchMedia("(prefers-reduced-motion: reduce)");

let modelReady = false;
let song = null;
let lyrics = null;
let words = [];
let wordNodes = [];
let active = -1;
let editing = false;
let selected = null;
let seeking = false;

// ---------- Görünümler ve bildirimler ----------

function show(view) {
  for (const name of ["welcome", "model", "ready", "working", "player"]) $(`view-${name}`).hidden = name !== view;
  const player = view === "player";
  $("player-actions").hidden = !player;
  $("transport").hidden = !player;
  $("open-other").hidden = view === "welcome" || view === "working";
  for (const button of document.querySelectorAll(".back")) button.hidden = !song?.lyrics;
  if (!player) audio.pause();
}

function notify(message) {
  $("notice-text").textContent = message;
  $("notice").hidden = false;
}

function clearNotice() {
  $("notice").hidden = true;
}

const say = (message) => { $("live").textContent = message; };

/** Hatayı gösterir. Kullanıcının kendi iptali hata değildir. */
function report(error) {
  const message = String(error?.message ?? error);
  if (message === "İşlem iptal edildi.") say(message);
  else notify(message);
}

function showWork(title, detail) {
  $("work-title").textContent = title;
  $("work-detail").textContent = detail;
  $("work-bar").removeAttribute("value");
  $("cancel").disabled = false;
  show("working");
}

// ---------- Akış ----------

function openSong(info) {
  clearNotice();
  song = info;
  setEditing(false);
  $("title").textContent = info.name;
  audio.src = convertFileSrc(info.path);
  if (info.warning) notify(info.warning);
  if (info.lyrics) showLyrics(info.lyrics);
  else show(modelReady ? "ready" : "model");
}

async function pick() {
  try {
    const info = await invoke("pick_song");
    if (info) openSong(info);
  } catch (error) {
    report(error);
  }
}

async function download() {
  clearNotice();
  showWork("Model indiriliyor", "Bağlanılıyor");
  const onProgress = new Channel();
  onProgress.onmessage = ({ done, total }) => {
    $("work-bar").value = (done / total) * 100;
    $("work-detail").textContent = `${Math.round(done / 1e6)} / ${Math.round(total / 1e6)} MB`;
  };
  try {
    await invoke("download_model", { onProgress });
    modelReady = true;
    say("Model indirildi.");
    show(song ? "ready" : "welcome");
  } catch (error) {
    show("model");
    report(error);
  }
}

/** Dialog eklentisi window.confirm'i eşzamansız ve yetki isteyen bir sürümle değiştirir; kullanılmaz. */
function confirmDiscard() {
  const dialog = $("discard");
  dialog.returnValue = "";
  dialog.showModal();
  return new Promise((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "yes"), { once: true });
  });
}

async function analyze() {
  // Silme burada gerçekleştiği için onay da burada, işlemden hemen önce istenir.
  if (song.lyrics?.edited && !(await confirmDiscard())) return show("player");
  clearNotice();
  showWork("Sözler çıkarılıyor", "Şarkı hazırlanıyor");
  const onProgress = new Channel();
  onProgress.onmessage = ({ done }) => {
    $("work-bar").value = done;
    $("work-detail").textContent = `Yüzde ${done} tamamlandı`;
  };
  try {
    showLyrics(await invoke("analyze", { language: $("language").value || null, onProgress }));
    say("Sözler hazır.");
  } catch (error) {
    // Önceki sözler hâlâ geçerliyse onlara dönülür.
    if (song?.lyrics) show("player");
    else show("ready");
    report(error);
  }
}

// ---------- Söz görünümü ----------

function showLyrics(next) {
  lyrics = next;
  song.lyrics = next;
  renderLyrics();
  show("player");
  if (next.lines.length === 0) notify("Bu dosyada söz bulunamadı. Şarkının dilini seçip yeniden çıkarmayı dene.");
}

function renderLyrics() {
  words = flatten(lyrics);
  active = -1;
  wordNodes = [];
  const lines = lyrics.lines.map((line, l) => {
    const row = document.createElement("p");
    row.className = "line";
    line.words.forEach((word, w) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "word";
      button.textContent = word.text;
      button.dataset.line = l;
      button.dataset.word = w;
      button.classList.toggle("doubtful", word.confidence < DOUBTFUL);
      row.append(button, " ");
      wordNodes.push(button);
    });
    return row;
  });
  $("lyrics").replaceChildren(...lines);
  drawMap();
  markSelected();
  paint();
}

/** Sarma çubuğunun arkasında, söz olan bölümleri gösterir. */
function drawMap() {
  const total = lyrics.duration_ms || 1;
  $("map").replaceChildren(...lyrics.lines.map((line) => {
    const mark = document.createElement("i");
    const start = line.words[0].start_ms;
    const end = line.words.at(-1).end_ms;
    mark.style.left = `${(start / total) * 100}%`;
    mark.style.width = `${(Math.max(0, end - start) / total) * 100}%`;
    return mark;
  }));
}

function paint() {
  const now = audio.currentTime * 1000;
  const index = wordAt(words, now);
  if (index !== active) {
    const previousLine = words[active]?.line;
    const line = words[index]?.line;
    wordNodes[active]?.classList.remove("active");
    wordNodes[index]?.classList.add("active");
    const [from, to] = index > active ? [active, index] : [index, active];
    for (let i = Math.max(0, from); i <= to; i++) wordNodes[i]?.classList.toggle("sung", i < index);
    active = index;
    if (line !== previousLine) moveToLine(line);
  }
  if (index >= 0) {
    const { start_ms, end_ms } = words[index];
    const filled = end_ms > start_ms ? Math.min(1, (now - start_ms) / (end_ms - start_ms)) : 1;
    wordNodes[index].style.setProperty("--fill", `${(calmMotion.matches ? 1 : filled) * 100}%`);
  }
  $("time-now").textContent = formatTime(now);
  if (!seeking && audio.duration) {
    $("seek").value = (audio.currentTime / audio.duration) * 1000;
    $("seek").setAttribute("aria-valuetext", formatTime(now));
  }
}

function moveToLine(line) {
  const rows = $("lyrics").children;
  $("lyrics").querySelector(".current")?.classList.remove("current");
  rows[line]?.classList.add("current");
  // Düzeltirken kullanıcının baktığı yer kaymasın.
  if (!editing) rows[line]?.scrollIntoView({ block: "center", behavior: calmMotion.matches ? "auto" : "smooth" });
}

function loop() {
  paint();
  if (!audio.paused) requestAnimationFrame(loop);
}

function seekTo(ms) {
  audio.currentTime = ms / 1000;
  paint();
}

async function togglePlay() {
  if (!audio.paused) return audio.pause();
  try {
    await audio.play();
  } catch (error) {
    // Yeni dosya açılınca yarım kalan oynatma isteği hata sayılmaz.
    if (error.name !== "AbortError") notify("Şarkı çalınamadı. Dosya bozuk olabilir ya da ses biçimi desteklenmiyor.");
  }
}

// ---------- Düzeltme ----------

function setEditing(on) {
  editing = on;
  selected = null;
  document.body.classList.toggle("editing", on);
  $("edit-toggle").setAttribute("aria-pressed", String(on));
  $("edit-toggle").textContent = on ? "Düzeltmeyi bitir" : "Sözleri düzelt";
  $("editor").hidden = !on;
  markSelected();
}

function markSelected() {
  $("lyrics").querySelector(".selected")?.classList.remove("selected");
  const word = selected && lyrics?.lines[selected.line]?.words[selected.word];
  $("editor-fields").hidden = !word;
  $("editor-empty").hidden = Boolean(word);
  if (!word) return;
  const index = words.findIndex((w) => w.line === selected.line && w.word === selected.word);
  wordNodes[index]?.classList.add("selected");
  $("word-text").value = word.text;
  $("word-error").textContent = "";
  $("word-start").textContent = `${(word.start_ms / 1000).toFixed(2).replace(".", ",")} sn`;
}

/** Değişikliği diske yazar; yazılamazsa ekrandaki sözler eski halinde kalır. */
async function commit(next, message, nextSelection = selected) {
  try {
    await invoke("save_lyrics", { id: song.id, lyrics: next });
  } catch (error) {
    report(error);
    return;
  }
  lyrics = { ...next, edited: true };
  song.lyrics = lyrics;
  selected = nextSelection;
  renderLyrics();
  say(message);
}

/** Seçili kelimeyi, kutuya yazılmış ama kaydedilmemiş metinle birlikte günceller. */
function withTypedText(change = {}) {
  const text = $("word-text").value.trim() || undefined;
  return updateWord(lyrics, selected.line, selected.word, { ...change, text });
}

const moveWord = (ms) => commit(withTypedText({ start_ms: ms }), "Zaman kaydedildi.");

const selectedWord = () => lyrics.lines[selected.line].words[selected.word];

// ---------- Olaylar ----------

$("pick").addEventListener("click", pick);
$("open-other").addEventListener("click", pick);
$("download").addEventListener("click", download);
$("analyze").addEventListener("click", analyze);
$("notice-close").addEventListener("click", clearNotice);
$("cancel").addEventListener("click", () => {
  $("cancel").disabled = true;
  $("work-detail").textContent = "İptal ediliyor";
  invoke("cancel_job").catch(report);
});
$("discard-no").addEventListener("click", () => $("discard").close());
$("discard-yes").addEventListener("click", () => $("discard").close("yes"));
$("reanalyze").addEventListener("click", () => {
  setEditing(false);
  $("language").value = "";
  show(modelReady ? "ready" : "model");
});
for (const button of document.querySelectorAll(".back")) button.addEventListener("click", () => show("player"));
$("export").addEventListener("change", async (event) => {
  const format = event.target.value;
  event.target.value = "";
  try {
    if (await invoke("export_lyrics", { format })) say("Dosya kaydedildi.");
  } catch (error) {
    report(error);
  }
});

$("lyrics").addEventListener("click", (event) => {
  const button = event.target.closest(".word");
  if (!button) return;
  const position = { line: Number(button.dataset.line), word: Number(button.dataset.word) };
  if (editing) {
    selected = position;
    markSelected();
    $("word-text").focus();
  } else {
    seekTo(lyrics.lines[position.line].words[position.word].start_ms);
  }
});

$("edit-toggle").addEventListener("click", () => setEditing(!editing));
$("editor").addEventListener("submit", (event) => {
  event.preventDefault();
  if (!selected) return;
  try {
    commit(updateWord(lyrics, selected.line, selected.word, { text: $("word-text").value }), "Kelime kaydedildi.");
  } catch (error) {
    $("word-error").textContent = error.message;
  }
});
$("earlier").addEventListener("click", () => moveWord(selectedWord().start_ms - NUDGE_MS));
$("later").addEventListener("click", () => moveWord(selectedWord().start_ms + NUDGE_MS));
$("set-now").addEventListener("click", () => moveWord(audio.currentTime * 1000));
$("listen").addEventListener("click", () => {
  seekTo(selectedWord().start_ms);
  if (audio.paused) togglePlay();
});
$("add-after").addEventListener("click", () => {
  const next = insertWordAfter(withTypedText(), selected.line, selected.word, "yeni");
  commit(next, "Kelime eklendi.", { line: selected.line, word: selected.word + 1 }).then(() => $("word-text").select());
});
$("remove").addEventListener("click", () => {
  commit(deleteWord(lyrics, selected.line, selected.word), "Kelime silindi.", null);
});

$("play").addEventListener("click", togglePlay);
$("seek").addEventListener("input", (event) => {
  seeking = true;
  if (audio.duration) seekTo((event.target.value / 1000) * audio.duration * 1000);
});
$("seek").addEventListener("change", () => { seeking = false; });
$("volume").addEventListener("input", (event) => { audio.volume = Number(event.target.value); });

audio.addEventListener("play", () => {
  $("play-icon").setAttribute("d", PAUSE);
  $("play").setAttribute("aria-label", "Duraklat");
  loop();
});
// Çalarken kaynak değişirse tarayıcı "pause" değil yalnızca "emptied" gönderir.
for (const type of ["pause", "emptied"]) {
  audio.addEventListener(type, () => {
    $("play-icon").setAttribute("d", PLAY);
    $("play").setAttribute("aria-label", "Çal");
  });
}
audio.addEventListener("seeked", paint);
audio.addEventListener("loadedmetadata", () => { $("time-total").textContent = formatTime(audio.duration * 1000); });
audio.addEventListener("error", () => {
  if (audio.getAttribute("src")) notify("Şarkı çalınamadı. Dosya taşınmış ya da ses biçimi desteklenmiyor olabilir.");
});

document.addEventListener("keydown", (event) => {
  if ($("view-player").hidden || event.ctrlKey || event.altKey || event.metaKey) return;
  // Boşluk ve oklar, odaktaki denetimin kendi işlevini ezmemeli.
  if (event.target.closest("input, select, button:not(.word)")) return;
  if (event.key === " ") {
    event.preventDefault();
    togglePlay();
  } else if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
    event.preventDefault();
    seekTo(Math.max(0, audio.currentTime + (event.key === "ArrowLeft" ? -5 : 5)) * 1000);
  }
});

listen("song-opened", ({ payload }) => openSong(payload));
listen("song-error", ({ payload }) => report(payload));
listen("tauri://drag-enter", () => { $("drop-hint").hidden = false; });
for (const name of ["tauri://drag-leave", "tauri://drag-drop"]) listen(name, () => { $("drop-hint").hidden = true; });

$("language").append(...LANGUAGES.map(([code, name]) => new Option(name, code)));

try {
  const status = await invoke("app_status");
  modelReady = status.modelReady;
  $("model-size").textContent = `${Math.round(status.modelBytes / 1e6)} MB`;
  const info = await invoke("startup_song");
  if (info) openSong(info);
} catch (error) {
  report(error);
}
