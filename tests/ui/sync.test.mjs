import assert from "node:assert/strict";
import test from "node:test";
import { deleteWord, flatten, formatTime, insertWordAfter, shiftBounds, updateWord, wordAt } from "../../ui/sync.js";

const word = (text, start_ms, end_ms) => ({ text, start_ms, end_ms, confidence: 0.9 });
const lyrics = () => ({
  version: 1,
  language: "tr",
  duration_ms: 5000,
  edited: false,
  lines: [{ words: [word("bir", 100, 400), word("iki", 500, 900)] }, { words: [word("üç", 2000, 2500)] }],
});

test("wordAt son başlayan kelimeyi bulur", () => {
  const words = flatten(lyrics());
  assert.equal(wordAt(words, 0), -1);
  assert.equal(wordAt(words, 100), 0);
  assert.equal(wordAt(words, 450), 0);
  assert.equal(wordAt(words, 500), 1);
  assert.equal(wordAt(words, 9999), 2);
  assert.equal(wordAt([], 10), -1);
});

test("düzeltme özgün veriyi değiştirmez", () => {
  const original = lyrics();
  const changed = updateWord(original, 0, 1, { text: "  yeni  ", start_ms: 550 });
  assert.equal(changed.lines[0].words[1].text, "yeni");
  assert.equal(changed.lines[0].words[1].start_ms, 550);
  assert.deepEqual(original, lyrics());
});

test("zaman komşu kelimelerin dışına çıkamaz", () => {
  assert.deepEqual(shiftBounds(lyrics(), 0, 1), { min: 100, max: 2000 });
  assert.deepEqual(shiftBounds(lyrics(), 1, 0), { min: 500, max: 5000 });
  assert.equal(updateWord(lyrics(), 0, 1, { start_ms: 0 }).lines[0].words[1].start_ms, 100);
  const late = updateWord(lyrics(), 0, 1, { start_ms: 9000 }).lines[0].words[1];
  assert.equal(late.start_ms, 2000);
  assert.ok(late.end_ms >= late.start_ms);
});

test("boş metin reddedilir", () => {
  assert.throws(() => updateWord(lyrics(), 0, 0, { text: "   " }));
});

test("satırın son kelimesi silinince satır da gider", () => {
  assert.equal(deleteWord(lyrics(), 1, 0).lines.length, 1);
  assert.equal(deleteWord(lyrics(), 0, 0).lines[0].words[0].text, "iki");
});

test("eklenen kelime iki kelimenin arasına girer", () => {
  const words = insertWordAfter(lyrics(), 0, 0, "ara").lines[0].words;
  assert.deepEqual(words.map((w) => w.text), ["bir", "ara", "iki"]);
  assert.ok(words[1].start_ms >= 100 && words[1].start_ms <= 500);
  assert.ok(words[1].end_ms >= words[1].start_ms);
});

test("süre biçimi", () => {
  assert.equal(formatTime(0), "0:00");
  assert.equal(formatTime(61_900), "1:01");
  assert.equal(formatTime(3_661_000), "61:01");
  assert.equal(formatTime(NaN), "0:00");
});
