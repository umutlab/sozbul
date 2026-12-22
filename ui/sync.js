// Söz verisi üzerinde saf fonksiyonlar. DOM'a dokunmaz; tests/ui altında sınanır.

const NEW_WORD_MS = 300;

export function flatten(lyrics) {
  return lyrics.lines.flatMap((line, l) => line.words.map((word, w) => ({ ...word, line: l, word: w })));
}

/** `ms` anında ya da öncesinde başlayan son kelimenin sırası, yoksa -1. */
export function wordAt(words, ms) {
  let low = 0;
  let high = words.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (words[middle].start_ms <= ms) low = middle + 1;
    else high = middle;
  }
  return low - 1;
}

/** Kelimenin sıra bozulmadan başlayabileceği aralık. */
export function shiftBounds(lyrics, line, word) {
  const words = flatten(lyrics);
  const index = words.findIndex((w) => w.line === line && w.word === word);
  return {
    min: words[index - 1]?.start_ms ?? 0,
    max: words[index + 1]?.start_ms ?? Math.max(lyrics.duration_ms, words[index].start_ms),
  };
}

export function updateWord(lyrics, line, word, change) {
  const next = structuredClone(lyrics);
  const target = next.lines[line].words[word];
  if (change.text !== undefined) {
    const text = change.text.trim();
    if (!text) throw new Error("Kelime boş olamaz.");
    target.text = text;
  }
  if (change.start_ms !== undefined) {
    const { min, max } = shiftBounds(lyrics, line, word);
    const length = target.end_ms - target.start_ms;
    target.start_ms = Math.round(Math.min(max, Math.max(min, change.start_ms)));
    target.end_ms = target.start_ms + length;
  }
  // Elle bakılan kelime artık şüpheli değildir.
  target.confidence = 1;
  return next;
}

export function deleteWord(lyrics, line, word) {
  const next = structuredClone(lyrics);
  next.lines[line].words.splice(word, 1);
  if (next.lines[line].words.length === 0) next.lines.splice(line, 1);
  return next;
}

export function insertWordAfter(lyrics, line, word, text) {
  const next = structuredClone(lyrics);
  const { start_ms, end_ms } = lyrics.lines[line].words[word];
  const start = Math.min(end_ms, shiftBounds(lyrics, line, word).max);
  next.lines[line].words.splice(word + 1, 0, {
    text,
    start_ms: Math.max(start, start_ms),
    end_ms: Math.max(start, start_ms) + NEW_WORD_MS,
    confidence: 1,
  });
  return next;
}

export function formatTime(ms) {
  const seconds = Number.isFinite(ms) ? Math.max(0, Math.floor(ms / 1000)) : 0;
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}
