// Romaji to hiragana, for live conversion while typing.
// Plain browser script: defines window.Romaji (globalThis outside a browser).
(function (root) {
  'use strict';

  // Every key ends in a vowel (or is "-"), so no key is a prefix of another.
  // That keeps typing one character at a time in step with converting at once.
  const TABLE = Object.create(null);
  const VOWELS = 'aiueo';

  function row(prefix, kana) {
    kana.split(' ').forEach((k, i) => {
      if (k !== '_') TABLE[prefix + VOWELS[i]] = k;
    });
  }

  row('', 'あ い う え お');
  row('k', 'か き く け こ');
  row('g', 'が ぎ ぐ げ ご');
  row('s', 'さ し す せ そ');
  row('z', 'ざ じ ず ぜ ぞ');
  row('t', 'た ち つ て と');
  row('d', 'だ ぢ づ で ど');
  row('n', 'な に ぬ ね の');
  row('h', 'は ひ ふ へ ほ');
  row('b', 'ば び ぶ べ ぼ');
  row('p', 'ぱ ぴ ぷ ぺ ぽ');
  row('m', 'ま み む め も');
  row('r', 'ら り る れ ろ');
  row('y', 'や い ゆ いぇ よ');
  row('w', 'わ うぃ う うぇ を');

  // Contracted sounds: an i-row kana plus a small kana.
  const YOON = {
    ky: 'き', gy: 'ぎ', ny: 'に', hy: 'ひ', by: 'び', py: 'ぴ', my: 'み', ry: 'り',
    sy: 'し', zy: 'じ', jy: 'じ', ty: 'ち', cy: 'ち', dy: 'ぢ', fy: 'ふ', vy: 'ゔ',
  };
  for (const [prefix, base] of Object.entries(YOON)) {
    row(prefix, ['ゃ', 'ぃ', 'ゅ', 'ぇ', 'ょ'].map((s) => base + s).join(' '));
  }
  row('sh', 'しゃ し しゅ しぇ しょ');
  row('ch', 'ちゃ ち ちゅ ちぇ ちょ');
  row('j', 'じゃ じ じゅ じぇ じょ');
  row('ts', 'つぁ つぃ つ つぇ つぉ');
  row('f', 'ふぁ ふぃ ふ ふぇ ふぉ');
  row('v', 'ゔぁ ゔぃ ゔ ゔぇ ゔぉ');
  row('th', 'てゃ てぃ てゅ てぇ てょ');
  row('dh', 'でゃ でぃ でゅ でぇ でょ');
  row('wh', 'うぁ うぃ う うぇ うぉ');
  TABLE.twu = 'とぅ';
  TABLE.dwu = 'どぅ';

  // Small kana with an x or l prefix.
  for (const p of ['x', 'l']) {
    row(p, 'ぁ ぃ ぅ ぇ ぉ');
    TABLE[p + 'ya'] = 'ゃ';
    TABLE[p + 'yu'] = 'ゅ';
    TABLE[p + 'yo'] = 'ょ';
    TABLE[p + 'tu'] = 'っ';
    TABLE[p + 'tsu'] = 'っ';
    TABLE[p + 'wa'] = 'ゎ';
    TABLE[p + 'ka'] = 'ゕ';
    TABLE[p + 'ke'] = 'ゖ';
  }
  TABLE['-'] = 'ー';

  const DOUBLING = 'bcdfghjklmpqrstvwxyz'; // every consonant except n

  // All replacements are one character for one character, so caret positions
  // survive normalisation.
  function normalize(text) {
    return String(text)
      .replace(/[Ａ-Ｚａ-ｚ]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0))
      .replace(/[A-Z]/g, (c) => c.toLowerCase())
      .replace(/[\u2018\u2019\uff07]/g, "'") // phones type curly apostrophes
      .replace(/[\u2010-\u2015\u2212\uff0d]/g, '-');
  }

  function convert(text, final) {
    const s = normalize(text);
    let out = '';
    let i = 0;
    let endsNN = false; // the text ended in "nn", taken as a single ん

    while (i < s.length) {
      const c = s[i];
      const next = s[i + 1];

      if (c === 'n') {
        if (next === undefined) {
          out += final ? 'ん' : 'n';
          i += 1;
          continue;
        }
        if (next === "'") {
          out += 'ん';
          i += 2;
          continue;
        }
        if (next === 'n') {
          const after = s[i + 2];
          out += 'ん';
          // "nna" is ん + な (IME habit); otherwise "nn" is just ん.
          if (after !== undefined && 'aiueoy'.includes(after)) {
            i += 1;
          } else {
            i += 2;
            endsNN = i === s.length;
          }
          continue;
        }
        // "nyy..." turns the second letter into っ, so the n stands alone.
        if (!'aiueoy'.includes(next) || (next === 'y' && s[i + 2] === 'y')) {
          out += 'ん';
          i += 1;
          continue;
        }
      }

      if ((c === next && DOUBLING.includes(c)) || s.startsWith('tch', i)) {
        out += 'っ';
        i += 1;
        continue;
      }

      let matched = false;
      for (let len = 4; len >= 1; len--) {
        const kana = TABLE[s.slice(i, i + len)];
        if (kana !== undefined) {
          out += kana;
          i += len;
          matched = true;
          break;
        }
      }
      if (matched) continue;

      // An apostrophe after ん only separates it from what follows.
      if (!(c === "'" && out.endsWith('ん'))) out += c;
      i += 1;
    }
    return { out, endsNN };
  }

  function toHiragana(text, options) {
    return convert(text, Boolean(options && options.final)).out;
  }

  const TO_ROMAJI = {};
  row2('', 'あいうえお'); row2('k', 'かきくけこ'); row2('g', 'がぎぐげご'); row2('s', 'さしすせそ');
  row2('z', 'ざじずぜぞ'); row2('t', 'たちつてと'); row2('d', 'だぢづでど'); row2('n', 'なにぬねの');
  row2('h', 'はひふへほ'); row2('b', 'ばびぶべぼ'); row2('p', 'ぱぴぷぺぽ'); row2('m', 'まみむめも');
  row2('r', 'らりるれろ');
  Object.assign(TO_ROMAJI, {
    し: 'shi', じ: 'ji', ち: 'chi', つ: 'tsu', ぢ: 'ji', づ: 'zu', ふ: 'fu', ゔ: 'vu',
    や: 'ya', ゆ: 'yu', よ: 'yo', わ: 'wa', ゐ: 'i', ゑ: 'e', を: 'o',
  });
  function row2(consonant, kana) {
    [...kana].forEach((k, i) => (TO_ROMAJI[k] = consonant + VOWELS[i]));
  }
  const SMALL = { ゃ: 'ya', ゅ: 'yu', ょ: 'yo', ぁ: 'a', ぃ: 'i', ぅ: 'u', ぇ: 'e', ぉ: 'o' };
  const LONG = { a: 'ā', i: 'ī', u: 'ū', e: 'ē', o: 'ō' };

  const hiragana = (text) => text.replace(/[ァ-ヶ]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0x60));

  // How a reading is said, in Hepburn: ショク is shoku, こう is kō. A dot
  // ("おも.う") keeps its two sides apart, so that isn't a long o.
  function toRomaji(kana) {
    return hiragana(kana).split(/[.・]/).map(piece).join('·');
  }

  function piece(kana) {
    let out = '';
    let doubled = false;
    for (const [i, c] of [...kana].entries()) {
      const end = out.slice(-1);
      if (c === 'っ') {
        doubled = true;
      } else if (c === 'ー') {
        out = out.slice(0, -1) + (LONG[end] || end);
      } else if (c === 'ん') {
        out += 'aiueoy'.includes((TO_ROMAJI[kana[i + 1]] || '-')[0]) ? "n'" : 'n';
      } else if (SMALL[c] && end) {
        // きゃ kya, しゃ sha, ふぁ fa
        const stem = out.slice(0, -1);
        out = stem + (/(sh|ch|j|f|v|t|d)$/.test(stem) ? SMALL[c].slice(-1) : SMALL[c]);
      } else if (c === 'う' && (end === 'o' || end === 'u')) {
        out = out.slice(0, -1) + LONG[end];
      } else if (c === 'お' && end === 'o') {
        out = out.slice(0, -1) + LONG.o;
      } else {
        const sound = TO_ROMAJI[c] || SMALL[c] || c;
        out += (doubled ? (sound.startsWith('ch') ? 't' : sound[0]) : '') + sound;
        doubled = false;
      }
    }
    return out;
  }

  // State for one input box. "nn" shows ん at once, but if a vowel or y comes
  // next, the second n has to join it ("konna" gives こんな), which a
  // stateless conversion of the box's text cannot know.
  function createTyper() {
    let pending = null; // { value, at }: ん from "nn" ends at index `at`

    function update(value, caret) {
      const v = normalize(value);
      const pos = caret === undefined || caret === null ? v.length : caret;
      let head = v.slice(0, pos);
      const tail = v.slice(pos);

      if (
        pending &&
        pos === pending.at + 1 &&
        v.length === pending.value.length + 1 &&
        v.slice(0, pending.at) === pending.value.slice(0, pending.at) &&
        tail === pending.value.slice(pending.at) &&
        'aiueoy'.includes(v[pending.at])
      ) {
        head = head.slice(0, pending.at) + 'n' + v[pending.at];
      }

      // Only the text up to the caret is converted, so an n typed in the
      // middle of a word still waits for its vowel.
      const result = convert(head, false);
      const next = result.out + tail;
      pending = result.endsNN ? { value: next, at: result.out.length } : null;
      return { value: next, caret: result.out.length };
    }

    function reset() {
      pending = null;
    }

    return { update, reset };
  }

  root.Romaji = { toHiragana, toRomaji, hiragana, createTyper };
})(typeof window !== 'undefined' ? window : globalThis);
