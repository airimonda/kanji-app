// Run with: node --test tests/romaji.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const context = { window: {} };
vm.runInNewContext(
  readFileSync(new URL('../static/romaji.js', import.meta.url), 'utf8'),
  context,
);
const { toHiragana, toRomaji, createTyper } = context.window.Romaji;

const done = (s) => toHiragana(s, { final: true });
const live = (s) => toHiragana(s, { final: false });

// Type one key at a time at the end of the box, as the app does.
function type(keys) {
  const typer = createTyper();
  let value = '';
  for (const key of keys) {
    value = typer.update(value + key, value.length + 1).value;
  }
  return value;
}

function check(cases) {
  for (const [input, want] of cases) {
    assert.equal(done(input), want, `whole: ${input}`);
    assert.equal(done(type(input)), want, `typed: ${input}`);
  }
}

test('plain syllables', () => {
  check([
    ['aiueo', 'あいうえお'],
    ['taberu', 'たべる'],
    ['nihongo', 'にほんご'],
    ['shinbun', 'しんぶん'],
    ['wo', 'を'],
  ]);
});

test('n handling', () => {
  check([
    ['n', 'ん'],
    ['nn', 'ん'],
    ['san', 'さん'],
    ['sann', 'さん'],
    ["kin'en", 'きんえん'],
    ['kin\u2019en', 'きんえん'],
    ['kinen', 'きねん'],
    ['konna', 'こんな'],
    ['onnna', 'おんな'],
    ['onna', 'おんな'],
    ['sennsei', 'せんせい'],
    ['sensei', 'せんせい'],
    ['kannji', 'かんじ'],
    ['konnyaku', 'こんにゃく'],
    ["shin'ya", 'しんや'],
    ['nya', 'にゃ'],
    ['nnnn', 'んん'],
    ["nn'", 'ん'],
  ]);
});

test('a trailing n waits while typing', () => {
  assert.equal(live('san'), 'さn');
  assert.equal(type('san'), 'さn');
  assert.equal(type('sann'), 'さん');
  assert.equal(type('sanna'), 'さんな');
  assert.equal(type('sannk'), 'さんk');
});

test('double consonants', () => {
  check([
    ['gakkou', 'がっこう'],
    ['kitte', 'きって'],
    ['zasshi', 'ざっし'],
    ['matcha', 'まっちゃ'],
    ['maccha', 'まっちゃ'],
    ['ippai', 'いっぱい'],
    ['sakka-', 'さっかー'],
  ]);
});

test('contracted and alternative spellings', () => {
  check([
    ['kyasyashashushosha', 'きゃしゃしゃしゅしょしゃ'],
    ['chatyajajyazya', 'ちゃちゃじゃじゃじゃ'],
    ['shisichiti', 'ししちち'],
    ['tsutufuhu', 'つつふふ'],
    ['jizidizudu', 'じじぢずづ'],
    ['fafifefo', 'ふぁふぃふぇふぉ'],
    ['vavivuvevo', 'ゔぁゔぃゔゔぇゔぉ'],
    ['pa-thi-', 'ぱーてぃー'],
    ['ryokou', 'りょこう'],
  ]);
});

test('small kana', () => {
  check([
    ['xaxixuxexo', 'ぁぃぅぇぉ'],
    ['lalilu', 'ぁぃぅ'],
    ['xyaxyuxyo', 'ゃゅょ'],
    ['xtuxtsultu', 'っっっ'],
  ]);
});

test('kana passes through and case is ignored', () => {
  check([
    ['たべる', 'たべる'],
    ['タベル', 'タベル'],
    ['ラーメン', 'ラーメン'],
    ['たべru', 'たべる'],
    ['TABERU', 'たべる'],
    ['ＴａＢｅ', 'たべ'],
    ['', ''],
  ]);
});

test('editing in the middle keeps an n pending', () => {
  const typer = createTyper();
  // "さ|け": type n then a between them.
  let r = typer.update('さnけ', 2);
  assert.equal(r.value, 'さnけ');
  r = typer.update('さnaけ', 3);
  assert.equal(r.value, 'さなけ');
  assert.equal(r.caret, 2);
});

test('nn memory is dropped after reset or an unrelated edit', () => {
  const typer = createTyper();
  typer.update('nn', 2);
  typer.reset();
  assert.equal(typer.update('んa', 2).value, 'んあ');

  const other = createTyper();
  other.update('nn', 2);
  other.update('', 0); // backspace
  assert.equal(other.update('a', 1).value, 'あ');
});

function agrees(s) {
  const typed = type(s);
  assert.equal(typed, live(s), `live: ${JSON.stringify(s)}`);
  assert.equal(done(typed), done(s), `final: ${JSON.stringify(s)}`);
}

test('typing agrees with converting at once: all short strings', () => {
  const alphabet = [..."naiuytschkx'-"];
  const walk = (prefix, depth) => {
    if (prefix) agrees(prefix);
    if (depth === 0) return;
    for (const c of alphabet) walk(prefix + c, depth - 1);
  };
  walk('', 5);
});

test('typing agrees with converting at once: random long strings', () => {
  const alphabet = [..."aiueonnnnyyttsschkgzjdhfbpmrwvxlcq'- .かん"];
  let seed = 12345;
  const rand = (n) => {
    seed = (seed * 48271) % 2147483647;
    return seed % n;
  };
  for (let i = 0; i < 100000; i++) {
    let s = '';
    const length = 4 + rand(12);
    for (let j = 0; j < length; j++) s += alphabet[rand(alphabet.length)];
    agrees(s);
  }
});

test('readings are written as they are said', () => {
  const cases = {
    ショク: 'shoku', シュウ: 'shū', こう: 'kō', おおきい: 'ōkii', 'おも.う': 'omo·u', 'た.べる': 'ta·beru',
    がっこう: 'gakkō', まっちゃ: 'matcha', きゃく: 'kyaku', じゅう: 'jū', ちゅうい: 'chūi', しんよう: "shin'yō",
    せんえん: "sen'en", さんぽ: 'sanpo', コーヒー: 'kōhī', ふぁん: 'fan', えいが: 'eiga', りょく: 'ryoku', いっしょ: 'issho',
  };
  for (const [kana, said] of Object.entries(cases)) assert.equal(toRomaji(kana), said, kana);
});
