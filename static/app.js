// Kanji study app, browser side. All data goes into the DOM as text nodes.
(function () {
  'use strict';

  // ---------------------------------------------------------------- quiz queue

  // One card per (item, part). `state` is plain data so that undo can copy it;
  // the items themselves live outside it, so edits are never rolled back.
  function createQuiz(items, options) {
    const rng = (options && options.rng) || Math.random;
    const size = (options && options.window) || 10;
    const data = new Map(items.map((item) => [item.id, item]));
    let state = {
      pending: items.map((item) => item.id),
      active: {}, // id -> { meaning: {done, wrong}, reading: {done, wrong} }
      queue: [], // [{ id, part }], the first one is on screen
      finished: 0,
      clean: 0,
    };

    const int = (n) => Math.floor(rng() * n);

    // Keep about `size` unfinished items in play, so both parts of an item
    // come up fairly close together.
    function fill() {
      while (Object.keys(state.active).length < size && state.pending.length) {
        const id = state.pending.shift();
        const parts = data.get(id).parts || [];
        if (!parts.length) continue; // nothing to ask
        state.active[id] = {};
        for (const { part } of parts) {
          state.active[id][part] = { done: false, wrong: 0 };
          state.queue.splice(int(state.queue.length + 1), 0, { id, part });
        }
      }
    }

    function current() {
      const card = state.queue[0];
      if (!card) return null;
      const item = data.get(card.id);
      const info = (item.parts || []).find((p) => p.part === card.part);
      return { id: card.id, part: card.part, item, selfGraded: Boolean(info && info.self_graded) };
    }

    // Returns { complete } where `complete` is set when this finished an item.
    function answer(correct) {
      const card = state.queue.shift();
      const parts = state.active[card.id];
      if (!correct) {
        parts[card.part].wrong += 1;
        state.queue.splice(Math.min(state.queue.length, 3 + int(3)), 0, card);
        return { complete: null };
      }
      parts[card.part].done = true;
      if (!Object.values(parts).every((p) => p.done)) return { complete: null };

      const complete = {
        id: card.id,
        meaning_wrong: parts.meaning ? parts.meaning.wrong : 0,
        reading_wrong: parts.reading ? parts.reading.wrong : 0,
      };
      delete state.active[card.id];
      state.finished += 1;
      if (!complete.meaning_wrong && !complete.reading_wrong) state.clean += 1;
      fill();
      return { complete };
    }

    function drop(id) {
      delete state.active[id];
      state.queue = state.queue.filter((card) => card.id !== id);
      fill();
    }

    fill();
    return {
      current,
      answer,
      drop,
      snapshot: () => JSON.parse(JSON.stringify(state)),
      restore: (saved) => {
        state = JSON.parse(JSON.stringify(saved));
      },
      item: (id) => data.get(id),
      // Updates the object in place, so every holder of the item sees it.
      setItem: (item) => {
        if (data.has(item.id)) Object.assign(data.get(item.id), item);
      },
      progress: () => ({
        finished: state.finished,
        clean: state.clean,
        total: items.length,
        cards: state.queue.length,
      }),
    };
  }

  globalThis.KanjiApp = { createQuiz };
  if (typeof document === 'undefined') return;

  const Romaji = window.Romaji;
  // Only in the Android app: a voice, and a way to send request bodies, which
  // its web view doesn't pass on to the app.
  const android = window.KanjiAndroid;

  // ------------------------------------------------------------------- helpers

  function h(tag, props, ...children) {
    const el = document.createElement(tag);
    for (const [key, value] of Object.entries(props || {})) {
      if (value === undefined || value === null || value === false) continue;
      if (key === 'class') el.className = value;
      else if (key.startsWith('on')) el.addEventListener(key.slice(2), value);
      else if (key === 'value' || key === 'checked' || key === 'disabled' || key === 'hidden') el[key] = value;
      else el.setAttribute(key, value === true ? '' : value);
    }
    el.append(...children.flat(Infinity).filter((c) => c !== null && c !== undefined && c !== false));
    return el;
  }

  class ApiError extends Error {
    constructor(status, message) {
      super(message);
      this.status = status;
    }
  }

  const AUTH_MESSAGE =
    'Not signed in. On this device, open the link that "kanji serve --lan" printed (the one with ?key=…), then try again.';

  async function api(method, path, body, limit = 20000) {
    const abort = new AbortController();
    const timer = setTimeout(() => abort.abort(), limit);
    const headers = body === undefined ? {} : { 'Content-Type': 'application/json' };
    if (android && body !== undefined) headers['X-Kanji-Body'] = android.hold(JSON.stringify(body));
    let res;
    let data = null;
    try {
      res = await fetch(path, {
        method,
        credentials: 'same-origin',
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: abort.signal,
      });
      try {
        data = await res.json();
      } catch (error) {
        if (abort.signal.aborted) throw error;
      }
    } catch (error) {
      throw new ApiError(0, 'Network error. Is the app still running?');
    } finally {
      clearTimeout(timer);
    }
    const auth = document.getElementById('auth');
    if (res.status === 401) {
      auth.textContent = AUTH_MESSAGE;
      auth.hidden = false;
      throw new ApiError(401, 'Not signed in.');
    }
    auth.hidden = true;
    if (!res.ok) throw new ApiError(res.status, (data && data.error) || `Request failed (HTTP ${res.status}).`);
    if (data === null) throw new ApiError(res.status, 'The server sent an unreadable reply.');
    return data;
  }

  const KIND_LABEL = { component: 'component', kanji: 'kanji', vocab: 'vocabulary' };
  const STAGE_NAMES = ['lesson', 'spark', 'glow', 'bright', 'brilliant', 'gold'];
  const capital = (s) => s.charAt(0).toUpperCase() + s.slice(1);

  function svg(tag, attrs, ...children) {
    const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
    for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, String(value));
    el.append(...children.flat(Infinity).filter(Boolean));
    return el;
  }

  // A star gets bigger and brighter with its stage. `size` 1 is a full star.
  function starShape(stage, x, y, size = 1) {
    const dot = (r, extra) => svg('circle', { class: extra || 'body', cx: x, cy: y, r: r * size });
    const spark = (r) => {
      const [a, b] = [r * size, r * size * 0.2];
      return svg('path', {
        class: 'body',
        d: `M${x} ${y - a}Q${x + b} ${y - b} ${x + a} ${y}Q${x + b} ${y + b} ${x} ${y + a}Q${x - b} ${y + b} ${x - a} ${y}Q${x - b} ${y - b} ${x} ${y - a}z`,
      });
    };
    const parts = {
      spark: () => [dot(3.2)],
      glow: () => [dot(4.6)],
      bright: () => [spark(8.5)],
      brilliant: () => [dot(7.5, 'halo'), spark(11)],
      gold: () => [dot(8.5, 'halo'), spark(12)],
    }[stage];
    return svg('g', { class: 'mark', 'data-stage': stage }, parts ? parts() : dot(2.8, 'ring'));
  }

  // Pass `label` only when no text next to the star says the same.
  function star(stage, { label, extra } = {}) {
    const attrs = label ? { role: 'img', 'aria-label': label, title: label } : { 'aria-hidden': 'true' };
    return h('span', { class: `star ${extra || ''}`, ...attrs }, svg('svg', { viewBox: '-12 -12 24 24' }, starShape(stage, 0, 0)));
  }

  // The figure of a level, one star per kanji. A line is lit once both its
  // stars glow, so the picture appears as the kanji stick.
  // `named` maps a star's index to the kanji written next to it.
  function figure(name, stages, { small, label, named } = {}) {
    const { points, lines } = Stars.lay(name, stages.length);
    const groups = stages.map((s) => (s === null ? 'none' : stageName(s)));
    const lit = (i) => stages[i] !== null && stages[i] >= 5;
    const line = (cls, [a, b]) => svg('line', { class: cls, x1: points[a][0], y1: points[a][1], x2: points[b][0], y2: points[b][1] });
    const el = svg(
      'svg',
      { class: `figure ${small ? 'mini' : ''}`, viewBox: small ? '-4 -4 108 108' : '-8 -10 116 120', ...(label ? { role: 'img', 'aria-label': label } : { 'aria-hidden': 'true' }) },
      small ? null : lines.map((l) => line('guide', l)),
      lines.filter(([a, b]) => lit(a) && lit(b)).map((l) => line(stages[l[0]] === 9 && stages[l[1]] === 9 ? 'lit gold' : 'lit', l)),
      points.map(([x, y], i) =>
        small ? svg('circle', { class: 'mark dot', 'data-stage': groups[i], cx: x, cy: y, r: lit(i) ? 2.6 : 1.5 }) : starShape(groups[i], x, y, 0.42),
      ),
    );
    if (named) {
      const middle = points.reduce((sum, p) => sum + p[0], 0) / points.length;
      for (const [i, text] of named) nameStar(el, points[i], text, middle);
    }
    return el;
  }

  // Writes a kanji beside its star, on the outer side of the figure.
  function nameStar(el, [x, y], text, middle) {
    const cx = x + (x < middle ? -11 : 11);
    const cy = Math.max(-3, Math.min(103, y));
    const words = svg('text', { x: cx, y: cy + 3.3, 'text-anchor': 'middle', lang: 'ja' });
    words.textContent = text;
    const chip = svg('g', { class: 'chip' }, svg('rect', { x: cx - 6.5, y: cy - 6.5, width: 13, height: 13, rx: 4 }), words);
    el.append(chip);
    return chip;
  }

  const kanjiStage = (x) => (x.stage === null ? 'not started' : stageName(x.stage));

  // A level's figure where touching a star shows its kanji. Everything here
  // is also on the level's page as a list, which the keyboard can reach.
  function sky(level) {
    const { status, kanji } = level;
    const resting = 'Tap a star to see its kanji.';
    const caption = h('p', { class: 'sky-caption', 'aria-live': 'polite' }, resting);
    const el = figure(status.name, kanji.map((x) => x.stage), { label: `${status.name}: ${status.known} of ${status.total} kanji glowing` });
    const { points } = Stars.lay(status.name, kanji.length);
    let chip = null;
    let shown = -1;
    const pick = (e) => {
      const at = new DOMPoint(e.clientX, e.clientY).matrixTransform(el.getScreenCTM().inverse());
      let best = -1;
      let near = 14;
      points.forEach(([x, y], i) => {
        const d = Math.hypot(x - at.x, y - at.y);
        if (d < near) [best, near] = [i, d];
      });
      if (best < 0 || best === shown) return;
      shown = best;
      if (chip) chip.remove();
      const x = kanji[best];
      chip = nameStar(el, points[best], x.characters, 50);
      const text = [h('b', { lang: 'ja' }, x.characters), ` ${x.meaning || ''}, ${kanjiStage(x)}`];
      caption.replaceChildren(x.id === null ? h('span', null, text) : h('a', { href: `#/items/${x.id}` }, text));
    };
    el.addEventListener('click', pick);
    el.addEventListener('pointermove', (e) => {
      if (e.pointerType === 'mouse') pick(e);
    });
    return h('div', { class: 'sky' }, el, caption);
  }

  // A seal for badges: one kanji in a square.
  const seal = (text) => h('span', { class: 'seal', lang: 'ja', 'aria-hidden': 'true' }, text);

  function stageName(stage) {
    if (stage <= 0) return 'lesson';
    if (stage <= 4) return 'spark';
    if (stage <= 6) return 'glow';
    if (stage === 7) return 'bright';
    if (stage === 8) return 'brilliant';
    return 'gold';
  }

  function fmtTime(t) {
    if (t === null || t === undefined) return '—';
    return new Date(t * 1000).toLocaleString(undefined, {
      weekday: 'short',
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
    });
  }

  const fmtHour = (t) => new Date(t * 1000).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
  const fmtNext = (t) => (t === null || t === undefined ? '—' : t * 1000 <= Date.now() ? 'now' : fmtTime(t));

  function plainName(item) {
    if (item.characters) return item.characters;
    return `component #${item.wk_subject_id ?? item.id}, no text form`;
  }

  // The item as large Japanese text, or the placeholder for image-only ones.
  function characters(item, withRuby) {
    if (!item.characters) return h('span', { class: 'glyph placeholder' }, plainName(item));
    const long = [...item.characters].length > 5 ? ' long' : '';
    const el = h('span', { class: `glyph${long}`, lang: 'ja' });
    if (withRuby && item.kind === 'vocab') el.append(...rubyNodes(item.ruby, item.characters, item.reading));
    else el.textContent = item.characters;
    return el;
  }

  // The item on manuscript squares, one character in each. Long text and
  // items without characters fall back to plain text.
  function squares(item, withRuby) {
    const all = [...(item.characters || '')];
    if (!all.length || all.length > 7) return characters(item, withRuby);
    const aligned = withRuby && item.kind === 'vocab';
    let pieces = [{ text: item.characters }];
    if (aligned && item.ruby && item.ruby.length) pieces = item.ruby;
    else if (aligned && item.reading !== item.characters) pieces = [{ text: item.characters, ruby: item.reading }];
    const el = h(
      'div',
      { class: 'squares', lang: 'ja', role: 'img', 'aria-label': withRuby && item.reading ? `${item.characters}, ${item.reading}` : item.characters },
      pieces.map((p) =>
        h('span', { class: 'piece' }, p.ruby ? h('span', { class: 'above' }, p.ruby) : null, h('span', { class: 'cells' }, [...p.text].map((c) => h('span', null, c)))),
      ),
    );
    el.style.setProperty('--n', String(all.length));
    return el;
  }

  function rubyNodes(ruby, word, reading) {
    let pieces = ruby;
    if (!pieces || !pieces.length) {
      pieces = [{ text: word, ruby: reading && reading !== word ? reading : null }];
    }
    return pieces.map((p) => (p.ruby ? h('ruby', null, p.text, h('rt', null, p.ruby)) : document.createTextNode(p.text)));
  }

  const jaList = (values) => h('span', { lang: 'ja' }, (values || []).join('、') || '—');
  const enList = (values) => (values || []).join(', ') || '—';

  // A definition list that leaves out empty rows.
  function facts(rows) {
    return h(
      'dl',
      { class: 'facts' },
      rows.filter(([, v]) => v !== null && v !== undefined && v !== '').map(([k, v]) => [h('dt', null, k), h('dd', null, v)]),
    );
  }

  function partList(list) {
    if (!list || !list.length) return null;
    return h(
      'ul',
      { class: 'parts' },
      list.map((c) => h('li', null, h('b', { lang: 'ja' }, c.characters || '?'), (c.meanings || []).length ? ` ${enList(c.meanings)}` : null)),
    );
  }

  // Each reading with how it is said; tap one to hear it.
  function readingGuide(values) {
    if (!(values || []).length) return null;
    const one = (reading) => {
      const label = [h('span', { lang: 'ja' }, reading.replace('.', '・')), h('span', { class: 'said' }, Romaji.toRomaji(reading))];
      if (!canSpeak) return h('li', null, label);
      return h('li', null, keepFocus(h('button', { type: 'button', title: 'Listen', onclick: () => speak(reading) }, label)));
    };
    return h('ul', { class: 'guide' }, values.map(one));
  }

  // On'yomi and kun'yomi for a kanji, otherwise the plain readings.
  function readingRows(item) {
    if (item.kind === 'component') return [];
    if (!(item.on || []).length && !(item.kun || []).length) return [['Readings', readingGuide(item.readings)]];
    return [
      ["On'yomi", readingGuide(item.on)],
      ["Kun'yomi", readingGuide(item.kun)],
    ];
  }

  // First line: the hook, "**shoe mats** (しゅうまつ) = **weekend**". Then the story.
  function mnemonic(text) {
    const bold = (line) => line.split('**').map((part, i) => (i % 2 ? h('strong', null, part) : part));
    // A kanji has two: its parts, then its sound.
    const line = (text) => h('p', { class: text.includes(' = **') ? 'hook' : null }, bold(text));
    return h('div', { class: 'mnemonic' }, text.split('\n').map(line));
  }

  function exampleList(sentences) {
    if (!sentences.length) return null;
    const line = ({ ja, en }) => {
      const say = ja.map((p) => p.ruby || p.text).join('');
      return h(
        'li',
        null,
        h('p', { lang: 'ja' }, rubyNodes(ja)),
        h('p', { class: 'muted' }, en, ' ', canSpeak ? keepFocus(h('button', { type: 'button', class: 'listen', onclick: () => speak(say) }, 'Listen')) : null),
      );
    };
    return h('ul', { class: 'examples' }, sentences.map(line));
  }

  function writtenRows(item) {
    const text = item.written;
    if (!text) return [];
    return [
      ['Mnemonic', mnemonic(text.mnemonic)],
      [`Examples (${item.jlpt})`, exampleList(text.sentences)],
    ];
  }

  // The lines of a kanji mnemonic (see `mnemonic` in src/llm.rs), taken apart.
  // Null when the text has another shape.
  function kanjiSteps(text) {
    const lines = text.split('\n');
    const at = lines.findIndex((x) => x.startsWith('**'));
    const hook = at < 0 ? null : lines[at].match(/^\*\*(.+?)\*\* \((.+?)\) = \*\*(.+)\*\*$/);
    if (!hook) return null;
    const [, sound, reading, meaning] = hook;
    const after = lines.slice(at + 1);
    if (at === 0) return { sound, reading, meaning, parts: [], looks: after[0] || '', story: after.slice(1).join(' ') };
    const parts = lines[0].split(' = **')[0].split(' + ').map((x) => x.match(/^(.+) \((.+)\)$/));
    if (parts.includes(null)) return null;
    return { sound, reading, meaning, parts: parts.map((x) => ({ name: x[1], shape: x[2] })), looks: lines.slice(1, at).join(' '), story: after.join(' ') };
  }

  // An everyday idiom with this kanji, for the kanji that have one.
  function idiomFold(item) {
    const i = item.idiom;
    if (!i) return null;
    return h(
      'details',
      { class: 'more' },
      h('summary', null, `Idiom (${i.jlpt}): `, h('span', { lang: 'ja' }, i.ruby.map((p) => p.text).join(''))),
      h('p', { class: 'idiom' }, h('span', { lang: 'ja' }, rubyNodes(i.ruby)), ' ', canSpeak ? keepFocus(h('button', { type: 'button', class: 'listen', onclick: () => speak(i.reading) }, 'Listen')) : null),
      h('p', null, h('strong', null, i.meaning)),
      h('p', { class: 'muted small' }, `Word for word: ${i.literal}`),
      i.lore ? h('p', { class: 'lore' }, h('span', { class: 'muted small' }, i.history ? 'Lore: ' : 'Picture it: '), i.lore) : null,
      exampleList([{ ja: i.ja, en: i.en }]),
    );
  }

  // One story by a Kanji Koohii member, with its author (the licence asks for
  // that). Closed, so it never crowds the card.
  function koohiiFold(item) {
    const s = item.koohii;
    if (!s) return null;
    const text = s.text.split('**').map((part, i) => (i % 2 ? h('strong', null, part) : part));
    return h('details', { class: 'more' }, h('summary', null, 'Top Kanji Koohii story'), h('div', { class: 'story' }, h('p', null, text), h('p', { class: 'muted small' }, `${s.author}, Kanji Koohii`)));
  }

  // The mnemonic as three seconds of drawing: the parts appear, become the
  // kanji, and act out the sentence. Plays when it comes into view; tap to
  // play it again. `drawn` comes from src/scene.rs, which checks its shapes.
  function scene(kanji, parts, meaning, drawn) {
    const draw = (inner) => {
      const doc = new DOMParser().parseFromString(`<svg xmlns="http://www.w3.org/2000/svg">${inner}</svg>`, 'image/svg+xml');
      return doc.querySelector('parsererror') ? [] : [...doc.documentElement.childNodes].map((n) => document.importNode(n, true));
    };
    const g = (name, inner, vars = {}) => {
      const el = document.createElementNS('http://www.w3.org/2000/svg', 'g');
      el.setAttribute('class', name);
      for (const [k, x] of Object.entries(vars)) el.style.setProperty(`--${k}`, x);
      el.append(...(typeof inner === 'string' ? draw(inner) : inner));
      return el;
    };
    const n = parts.length;
    const step = Math.min(0.4, 1 / n);
    const width = 200 / n;
    const tile = Math.min(46, width - 6);
    const size = Math.min(41, 160 / [...kanji].length);
    const wide = size * [...kanji].length + 15;
    const text = (x, size, shape) => `<text x="${x}" y="${31 + size * 0.36}" font-size="${size}" text-anchor="middle" fill="#1c1a47">${shape}</text>`;
    const place = (p, art = Art.art(p.art)) => `<g transform="translate(${p.x} ${p.y}) rotate(${p.turn || 0}) scale(${p.size / 100}) translate(-50 -50)">${art}</g>`;
    // A piece without a drawing shows its own scene as a little card.
    const card = (own) => `<rect x="2" y="17" width="96" height="66" rx="8" fill="#1c1a47"/><g transform="translate(6 23.6) scale(.44)">${own.back}${own.put.map((p, i) => place(p, Art.art(own.parts[i][1], own.parts[i][0]))).join('')}${(own.more || []).map((p) => place(p)).join('')}${own.front}</g>`;
    const cards = (drawn && drawn.cards) || {};
    // Without that either, the piece itself stands there, so no spot is empty.
    const plain = (shape) => `<text x="50" y="${50 + 29 / Math.sqrt([...shape].length)}" font-size="${80 / [...shape].length}" text-anchor="middle" fill="#c9b8ff">${shape}</text>`;
    const art = parts.map((p) => Art.art(p.shape, p.name) || (cards[p.shape] ? card(cards[p.shape]) : p.shape === kanji ? '' : plain(p.shape)));
    // The name of a piece, under its picture; a long one on two lines.
    const label = (name) => {
      const at = name.indexOf(' ', name.length / 2 - 2);
      const lines = name.length * 6 > width && at > 0 ? [name.slice(0, at), name.slice(at + 1)] : [name];
      const size = Math.min(11, (width - 4) / (0.58 * Math.max(...lines.map((x) => x.length))));
      return lines.map((x, i) => `<text y="${163 + i * 12}" font-size="${size}" text-anchor="middle" fill="#fff3d2">${x}</text>`).join('');
    };
    const put = drawn ? drawn.put.map((p, i) => (cards[parts[i].shape] ? { ...p, size: 0 } : p)) : parts.map((_, i) => ({ x: 100 + (i - (n - 1) / 2) * Math.min(46, 170 / n), y: 60, size: Math.min(64, 190 / n), turn: 0 }));
    const move = (p, i, art) => {
      const from = Math.min(cards[parts[i].shape] ? 94 : 56, width - 6);
      const vars = { x0: `${width * (i + 0.5)}px`, y0: '122px', s0: from / 100, x1: `${p.x}px`, y1: `${p.y + 62}px`, s1: p.size / 100, a1: `${p.turn || 0}deg`, d: `${i * step}s` };
      return g('sc-move', [g('sc-pop', `<g transform="translate(-50 -50)">${art}</g>`, vars)], vars);
    };
    const stage = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    stage.setAttribute('viewBox', '0 0 200 182');
    stage.setAttribute('aria-hidden', 'true');
    stage.append(
      g('sc-late', drawn ? [g('sc-down', drawn.back)] : []),
      ...parts.map((p, i) => move(put[i], i, art[i])),
      g('sc-late sc-last', drawn ? [g('sc-down', (drawn.more || []).map((p) => place(p)).join('') + drawn.front)] : []),
      ...parts.map((p, i) => g('sc-tile', [g('sc-pop', `<rect x="${-tile / 2}" y="${31 - tile / 2}" width="${tile}" height="${tile}" rx="${tile / 6}" fill="#fff3d2"/>${text(0, Math.min(tile * 0.72, (tile * 0.9) / [...p.shape].length), p.shape)}`, { d: `${i * step}s` })], { x0: `${width * (i + 0.5)}px` })),
      ...(n > 1 ? parts.map((p, i) => g('sc-name', [g('sc-pop', label(p.name), { d: `${i * step}s` })], { x0: `${width * (i + 0.5)}px` })) : []),
      g('sc-whole', `<rect x="${100 - wide / 2}" y="3" width="${wide}" height="56" rx="9" fill="#fff3d2"/>${text(100, size, kanji)}`),
    );
    const words = parts.map((p, i) => {
      const same = p.shape === kanji;
      const el = h('span', { class: 'sc-word' }, i ? h('span', { class: 'plus' }, ' + ') : null, same ? '' : `${p.name}\u00a0`, h('span', { class: 'muted', lang: 'ja' }, p.shape));
      el.style.setProperty('--d', `${i * step}s`);
      return el;
    });
    const button = h('button', { type: 'button', class: 'scene', title: 'Play again' }, stage, h('span', { class: 'sc-line' }, words, h('span', { class: 'sc-word sc-mean' }, ' = ', h('strong', null, meaning))));
    // A kanji that is one picture has no pieces to show first.
    if (!art.some(Boolean)) button.style.setProperty('--skip', '1s');
    button.addEventListener('click', () => {
      button.classList.remove('play');
      void button.offsetWidth; // starts the animation over
      button.classList.add('play');
    });
    new IntersectionObserver((seen, watch) => {
      if (!seen.some((x) => x.isIntersecting)) return;
      watch.disconnect();
      button.classList.add('play');
    }, { threshold: 0.4 }).observe(button);
    return button;
  }

  // A kanji in the order it is remembered: what it means, how its parts make
  // that, how it sounds. Everything to look up is folded away below.
  function kanjiStudy(item) {
    const steps = item.kind === 'kanji' && item.written ? kanjiSteps(item.written.mnemonic) : null;
    if (!steps) return null;
    const others = (item.meanings || []).filter((x) => x.toLowerCase() !== steps.meaning.toLowerCase());
    const step = (name, ...content) => h('section', null, h('h2', null, name), content);
    const fold = (name, content) => (content ? h('details', { class: 'more' }, h('summary', null, name), content) : null);
    return h(
      'div',
      { class: 'study' },
      h('p', { class: 'means' }, steps.meaning),
      others.length ? h('p', { class: 'muted' }, `also ${enList(others)}`) : null,
      step('See it', scene(item.characters, steps.parts.length ? steps.parts : [{ name: steps.meaning, shape: item.characters }], steps.meaning, item.scene), h('p', null, steps.looks)),
      step('Hear it', h('div', { class: 'build' }, readingGuide([steps.reading]), h('span', null, 'sounds like ', h('strong', null, steps.sound))), h('p', null, steps.story)),
      h(
        'div',
        { class: 'folds' },
        idiomFold(item),
        fold('All readings', facts(readingRows(item))),
        fold(`Example sentences (${item.jlpt})`, exampleList(item.written.sentences)),
        fold('Your words with it', partList(item.words)),
        // The parts above already say this.
        steps.parts.length ? null : fold('Components', partList(item.components)),
        koohiiFold(item),
      ),
      item.context ? facts([['Context', h('span', { lang: 'ja' }, item.context)]]) : null,
    );
  }

  // A word the same way: its kanji and how they make the meaning, then the
  // sound. Words in kana have nothing to build and keep the plain list.
  function wordStudy(item) {
    const lines = item.kind === 'vocab' && item.written ? item.written.mnemonic.split('\n') : [];
    const [first, meaning] = (lines[0] || '').replace(/\*\*$/, '').split(' = **');
    if (!meaning) return null;
    const built = first.includes(' + ');
    const at = lines.findIndex((x) => x.startsWith('**'));
    const hook = at < 0 ? null : lines[at].match(/^\*\*(.+?)\*\* \((.+?)\) = /);
    let parts;
    let picture;
    if (built) {
      parts = first.split(' + ').map((x) => x.match(/^(.+) \((.+)\)$/));
      if (parts.includes(null)) return null;
      parts = parts.map((x) => ({ name: x[1], shape: x[2] }));
      const drawn = item.scene;
      picture = [drawn ? scene(item.characters, parts.map((p, i) => ({ name: p.name, shape: drawn.shapes[i] })), meaning, drawn) : null, h('p', null, lines[1])];
    } else {
      // The kanji's own parts and picture.
      const steps = item.kanji.length === 1 && item.kanji_mnemonic ? kanjiSteps(item.kanji_mnemonic) : null;
      if (!steps) return null;
      parts = steps.parts.length ? steps.parts : [{ name: item.kanji[0].meanings[0] || '', shape: item.kanji[0].characters }];
      picture = [scene(item.kanji[0].characters, parts, steps.meaning, item.scene), h('p', null, steps.looks)];
    }
    const others = (item.meanings || []).filter((x) => x.toLowerCase() !== meaning.toLowerCase());
    const step = (name, ...content) => h('section', null, h('h2', null, name), content);
    const fold = (name, content) => (content ? h('details', { class: 'more' }, h('summary', null, name), content) : null);
    const chips = parts.map((p, i) => [
      i ? h('span', { class: 'plus' }, '+') : null,
      h('span', { class: 'part' }, h('b', { lang: 'ja', class: p.shape.length > 2 ? 'long' : null }, p.shape), p.name),
    ]);
    const story = hook ? lines.slice(at + 1).join(' ') : '';
    return h(
      'div',
      { class: 'study' },
      h('p', { class: 'means' }, meaning),
      others.length ? h('p', { class: 'muted' }, `also ${enList(others)}`) : null,
      step('See it', built && !item.scene ? h('div', { class: 'build' }, chips) : null, picture),
      step('Hear it', h('div', { class: 'build' }, readingGuide(item.readings), hook ? h('span', null, 'sounds like ', h('strong', null, hook[1])) : null), story ? h('p', null, story) : null),
      h(
        'div',
        { class: 'folds' },
        insideFolds(item),
        fold(`Example sentences (${item.jlpt})`, exampleList(item.written.sentences)),
        built ? fold('Kanji', partList(item.kanji)) : null,
      ),
      item.context ? facts([['Context', h('span', { lang: 'ja' }, item.context)]]) : null,
    );
  }

  // The kanji of a word that are made of simpler ones: tap one to see it built.
  function insideFolds(item) {
    return (item.inside || []).map((k) => {
      const steps = kanjiSteps(k.mnemonic);
      if (!steps || steps.parts.length < 2) return null;
      return h(
        'details',
        { class: 'more' },
        h('summary', null, h('b', { lang: 'ja' }, k.characters), ` ${steps.meaning} = `, h('span', { class: 'muted' }, steps.parts.map((p) => p.name).join(' + '))),
        scene(k.characters, steps.parts, steps.meaning, k.scene),
        h('p', null, steps.looks),
      );
    });
  }

  const studyOf = (item) => kanjiStudy(item) || wordStudy(item);

  // Ask Claude for a mnemonic and an example. Takes about 10 to 20 seconds.
  const writeText = (item) => api('POST', `/api/items/${item.id}/write`, {}, 180000);

  function itemFacts(item) {
    const study = studyOf(item);
    if (study) return study;
    return h('div', null, facts([
      ['Meanings', enList(item.meanings)],
      ...readingRows(item),
      ...writtenRows(item),
      ['Components', partList(item.components)],
      ['Kanji', partList(item.kanji)],
      ['Your words with it', partList(item.words)],
      ['Context', item.context ? h('span', { lang: 'ja' }, item.context) : null],
    ]), koohiiFold(item));
  }

  // ------------------------------------------------------------ sound and cheer

  const deviceVoice = 'speechSynthesis' in window && typeof SpeechSynthesisUtterance === 'function';
  const canSpeak = android || deviceVoice || 'AudioContext' in window;
  const autoplay = {
    get: () => localStorage.getItem('autoplay') !== 'off',
    set: (on) => localStorage.setItem('autoplay', on ? 'on' : 'off'),
  };

  let sound = null;
  let playing = null;
  let turn = 0;

  // Plays the clip made by Kokoro; without one, the device's own voice reads.
  // Nothing leaves this app.
  async function speak(text) {
    if (!text) return;
    const mine = ++turn;
    if (playing) playing.stop();
    playing = null;
    if (deviceVoice) speechSynthesis.cancel();
    try {
      // Heard on an iPhone set to silent too, like any language app.
      if (navigator.audioSession) navigator.audioSession.type = 'playback';
      sound = sound || new AudioContext();
      // Asked for right in the tap: later the browser would refuse.
      const awake = sound.state === 'running' ? null : sound.resume();
      const say = Romaji.hiragana(text).replace(/[.\-\s・〜～]/g, '');
      const res = await fetch(`/api/clip?say=${encodeURIComponent(say)}`);
      if (!res.ok) throw new Error('no clip');
      const clip = await sound.decodeAudioData(await res.arrayBuffer());
      await awake;
      if (mine !== turn) return;
      playing = sound.createBufferSource();
      playing.buffer = clip;
      playing.connect(sound.destination);
      playing.start();
    } catch {
      if (mine === turn) speakWithDevice(text.replace(/[.\-]/g, ''));
    }
  }

  function speakWithDevice(text) {
    if (android) return android.speak(text);
    if (!deviceVoice) return;
    const words = new SpeechSynthesisUtterance(text);
    words.lang = 'ja-JP';
    words.rate = 0.9;
    const voice = speechSynthesis.getVoices().find((x) => x.lang.replace('_', '-').startsWith('ja'));
    if (voice) words.voice = voice;
    speechSynthesis.cancel();
    speechSynthesis.speak(words);
  }

  const spoken = (item) => (item.kind === 'vocab' ? item.reading || item.characters : '');

  function speakButton(item) {
    if (!canSpeak || !spoken(item)) return null;
    return keepFocus(h('button', { type: 'button', onclick: () => speak(spoken(item)) }, 'Listen'));
  }

  function confetti() {
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const box = h('div', { class: 'confetti', 'aria-hidden': 'true' });
    for (let i = 0; i < 60; i++) {
      const bit = h('i');
      bit.style.left = `${Math.random() * 100}%`;
      bit.style.background = ['#ffd566', '#ffb7c9', '#fff3d2', '#a79fe0'][i % 4];
      bit.style.animationDelay = `${Math.random() * 0.5}s`;
      bit.style.animationDuration = `${1.6 + Math.random() * 1.4}s`;
      box.append(bit);
    }
    document.body.append(box);
    setTimeout(() => box.remove(), 3800);
  }

  function barFill(have, goal) {
    const fill = h('span', { class: 'meter-fill' });
    fill.style.width = `${goal ? Math.min(100, (have / goal) * 100) : 0}%`;
    return fill;
  }

  // A labelled progress bar.
  function meter(label, have, goal, note) {
    return h(
      'div',
      { class: 'meter' },
      h('div', { class: 'meter-text' }, h('span', null, label), h('b', null, note || `${have} of ${goal}`)),
      h(
        'div',
        { class: 'meter-track', role: 'progressbar', 'aria-label': label, 'aria-valuemin': '0', 'aria-valuemax': String(goal), 'aria-valuenow': String(Math.min(have, goal)) },
        barFill(have, goal),
      ),
    );
  }

  const goalMeter = (xp, goal) => meter(xp >= goal ? 'Daily goal reached' : 'Daily goal', xp, goal, `${xp} of ${goal} XP`);
  const streakText = (n) => (n === 0 ? 'No streak yet. A review or lesson starts one.' : `${n} ${n === 1 ? 'day' : 'days'} in a row. One missed day is forgiven.`);

  // Keeps the keyboard open on phones: tapping a button must not blur the input.
  function keepFocus(button, isComposing) {
    button.addEventListener('mousedown', (e) => {
      if (!(isComposing && isComposing())) e.preventDefault();
    });
    return button;
  }

  // -------------------------------------------------------------- unsaved work

  // Writes that must not be lost: review results, finished lessons, notes.
  // They stay here, with a Retry button, until the server takes them.
  const jobs = new Set();

  function createJob(label, run) {
    const job = { label, run, status: 'idle', error: '', result: null, inline: false, listeners: new Set() };
    const notify = () => {
      job.listeners.forEach((fn) => fn());
      renderBanner();
    };
    job.send = async () => {
      if (job.status === 'sending') return;
      job.status = 'sending';
      jobs.add(job);
      notify();
      try {
        job.result = await job.run();
        job.status = 'done';
        job.error = '';
        jobs.delete(job);
      } catch (error) {
        job.error = error.message;
        // 404 and 409 will never succeed on a retry.
        job.status = error.status === 404 || error.status === 409 ? 'gone' : 'failed';
        if (job.status === 'gone') jobs.delete(job);
      }
      notify();
    };
    return job;
  }

  function renderBanner() {
    const banner = document.getElementById('unsaved');
    const failed = [...jobs].filter((job) => !job.inline && job.error);
    banner.hidden = !failed.length;
    banner.replaceChildren(
      ...failed.map((job) =>
        h(
          'p',
          null,
          `Not saved yet: ${job.label}. ${job.error} `,
          h('button', { type: 'button', disabled: job.status === 'sending', onclick: () => job.send() }, 'Retry'),
        ),
      ),
    );
  }

  // -------------------------------------------------------------------- router

  let view = null;

  const SCREENS = {
    '': homeScreen,
    lessons: lessonsScreen,
    reviews: reviewsScreen,
    levels: levelsScreen,
    progress: progressScreen,
    items: itemsScreen,
    add: addScreen,
    settings: settingsScreen,
  };

  function route() {
    if (view) {
      view.alive = false;
      view.cleanups.forEach((fn) => fn());
    }
    const [name = '', arg] = location.hash.replace(/^#\/?/, '').split('/');
    const root = h('div', { class: 'screen' });
    view = { alive: true, root, cleanups: [], onKey: null, dirty: null };
    document.body.classList.remove('in-session');
    document.getElementById('main').replaceChildren(root);
    const section = name === 'add' || name === 'kanji' ? 'items' : name;
    for (const link of document.querySelectorAll('nav a')) {
      if (link.getAttribute('href') === `#/${section}`) link.setAttribute('aria-current', 'page');
      else link.removeAttribute('aria-current');
    }
    window.scrollTo(0, 0);
    const screen = name === 'items' && arg ? (v) => editScreen(v, arg) : name === 'levels' && arg ? (v) => levelScreen(v, arg) : name === 'kanji' && arg ? (v) => previewScreen(v, arg) : SCREENS[name] || homeScreen;
    screen(view);
  }

  // Shows "Loading", then the result of `load`; errors get a Retry button.
  async function loadInto(v, load, render) {
    v.root.replaceChildren(h('p', { class: 'muted' }, 'Loading…'));
    let data;
    try {
      data = await load();
    } catch (error) {
      if (!v.alive) return;
      v.root.replaceChildren(
        h('p', { class: 'error', role: 'alert' }, error.message),
        h('button', { type: 'button', onclick: () => loadInto(v, load, render) }, 'Retry'),
      );
      return;
    }
    if (!v.alive) return;
    v.root.replaceChildren();
    render(data);
  }

  // ---------------------------------------------------------------------- home

  function homeScreen(v) {
    v.root.classList.add('wide-page');
    loadInto(
      v,
      async () => {
        const s = await api('GET', '/api/summary');
        const level = s.level ? await api('GET', `/api/levels/${s.level.status.level}`) : null;
        return { s, level };
      },
      ({ s, level }) => {
        const go = (href, next, label, sub) => h('a', { class: `go ${next ? 'next' : ''}`, href }, h('b', null, label), h('span', { class: 'small' }, sub));
        const left = s.lessons_left_today;
        const round = s.session_size ? Math.min(s.session_size, s.due_today) : s.due_today;
        const reviewSub = s.due
          ? !s.due_today
            ? 'the rest can wait'
            : s.due === round
              ? 'all that is due'
              : `${s.due_today} left today`
          : s.next_review_at
            ? `next ${fmtNext(s.next_review_at)}`
            : 'nothing scheduled';

        const status = level && level.status;
        const missing = status ? status.needed - status.known : 0;
        const stages = level ? level.kanji.map((k) => k.stage) : [];
        const toLearn = stages.filter((x) => x === 0).length;
        const learning = stages.filter((x) => x > 0 && x < 5).length;
        const path = [toLearn ? `${toLearn} to learn` : null, learning ? `${learning} on the way` : null].filter(Boolean).join(', ');
        const lessonSub = !s.lessons ? 'open a level for more' : left <= 0 ? 'daily goal reached, pick more' : toLearn ? `${toLearn} kanji for ${status.name} first` : `${s.lessons} waiting`;
        const group = level && level.group;
        const jlpt = level && level.tier;
        v.root.append(
          h(
            'div',
            { class: 'hero' },
            h(
              'div',
              { class: 'hero-title' },
              status ? h('a', { class: 'lead', href: `#/levels/${status.level}` }, `${jlpt}, level ${level.place} of ${group.levels}`) : null,
              h('h1', null, status ? [status.name, ' ', h('span', { lang: 'ja' }, status.name_ja)] : 'Every constellation is complete'),
              status && status.theme ? h('p', { class: 'theme' }, status.theme) : null,
              status ? h('p', { class: 'muted' }, `${missing} more glowing kanji to complete it${path ? `: ${path}` : ''}`) : null,
              status ? h('a', { class: 'small', href: '#/levels' }, 'Switch constellation') : null,
            ),
            level ? sky(level) : null,
            h(
              'div',
              { class: 'hero-side' },
              h(
                'div',
                { class: 'go-row' },
                go('#/reviews', s.due_today > 0, s.due_today ? `Review ${round}` : s.due ? 'Done for today' : 'No reviews', reviewSub),
                go('#/lessons', !s.due && s.lessons > 0 && left > 0, s.lessons ? 'Learn new' : 'No lessons', lessonSub),
              ),
              level
                ? h('div', { class: 'jlpt' }, meter(`${jlpt} kanji`, ...group.kanji), meter(`${jlpt} words`, ...group.words), h('p', { class: 'muted small' }, 'Glowing or brighter'))
                : null,
            ),
          ),
        );

        if (s.dictionaries && s.dictionaries.words === 0) {
          v.root.append(
            h('p', { class: 'notice' }, 'No dictionaries yet. Run ', h('code', null, 'kanji import-dict'), ' in a terminal.'),
          );
        }
        const k = s.kinds || {};
        // Nothing studied yet.
        if (s.wk_level === null && s.stages && STAGE_NAMES.slice(1).every((name) => !s.stages[name])) {
          v.root.append(h('p', { class: 'notice' }, 'Coming from WaniKani? ', h('a', { href: '#/settings' }, 'Import your progress'), ' before you start.'));
        }
        v.root.append(
          h(
            'section',
            null,
            h('h2', null, 'Your stars'),
            h(
              'ul',
              { class: 'stars' },
              STAGE_NAMES.map((name) =>
                h('li', null, star(name), h('span', null, h('b', null, String((s.stages && s.stages[name]) || 0)), h('span', { class: 'small' }, capital(name)))),
              ),
            ),
            h('p', { class: 'muted small' }, `${k.kanji || 0} kanji, ${k.vocab || 0} words and ${k.component || 0} components`),
          ),
          h(
            'div',
            { class: 'halves' },
            h('section', null, h('h2', null, 'Today'), goalMeter(s.xp_today, s.daily_goal), h('p', { class: 'muted' }, streakText(s.streak))),
            forecast(s.forecast || []),
          ),
        );
      },
    );
  }

  // Single series: reviews that become due in each of the next 24 hours.
  function forecast(buckets) {
    const max = Math.max(1, ...buckets.map((b) => b.count));
    const added = buckets.reduce((sum, b) => sum + b.count, 0);
    if (!added) return h('section', null, h('h2', null, 'Coming up'), h('p', { class: 'muted' }, 'No new reviews in the next 24 hours.'));
    const describe = (b) => `${fmtHour(b.at)}: +${b.count}, ${b.total} due in total`;
    const resting = `${added} more in the next 24 hours`;
    const caption = h('p', { class: 'muted small chart-caption' }, resting);
    let labelled = false;

    const chart = h(
      'div',
      { class: 'chart', role: 'img', 'aria-label': `Review forecast. ${resting}.` },
      buckets.map((b, i) => {
        const bar = h('span', { class: `bar ${!b.count ? 'none' : b.count === max ? 'most' : ''}` });
        bar.style.height = `${(b.count / max) * 78}%`; // room for the number on top
        const slot = h('span', { class: 'slot' }, bar);
        if (b.count === max && !labelled) {
          labelled = true;
          const value = h('span', { class: 'bar-value' }, String(b.count));
          value.style.bottom = bar.style.height;
          slot.append(value);
        }
        const show = () => (caption.textContent = describe(b));
        slot.addEventListener('pointerenter', show);
        slot.addEventListener('click', show);
        return h('span', { class: 'column' }, slot, h('span', { class: 'tick' }, i % 6 === 0 ? fmtHour(b.at) : ''));
      }),
    );
    chart.addEventListener('pointerleave', (e) => {
      if (e.pointerType === 'mouse') caption.textContent = resting;
    });

    const rows = buckets.filter((b) => b.count);
    return h(
      'section',
      null,
      h('h2', null, 'Coming up'),
      chart,
      caption,
      rows.length
        ? h(
            'details',
            { class: 'small' },
            h('summary', null, 'As a table'),
            h(
              'table',
              null,
              h('tr', null, h('th', null, 'Time'), h('th', null, 'New'), h('th', null, 'Total due')),
              rows.map((b) => h('tr', null, h('td', null, fmtTime(b.at)), h('td', null, String(b.count)), h('td', null, String(b.total)))),
            ),
          )
        : null,
    );
  }

  // -------------------------------------------------------------------- levels

  let skyShown = null; // the JLPT sky last looked at

  function levelsScreen(v) {
    v.root.classList.add('wide-page');
    loadInto(
      v,
      () => api('GET', '/api/levels'),
      (data) => {
        const names = [...new Set(data.tiers.map((t) => t.name))];
        const home = data.tiers.find((t) => t.levels.some((l) => l.status.level === data.current));
        const body = h('div');
        const tabs = names.map((name) => h('button', { type: 'button', onclick: () => open(name) }, name));

        function open(name) {
          skyShown = name;
          tabs.forEach((tab, i) => tab.setAttribute('aria-pressed', String(names[i] === name)));
          const tiers = data.tiers.filter((t) => t.name === name && t.levels.length);
          const all = tiers.flatMap((t) => t.levels);
          const done = all.filter((l) => l.status.passed).length;
          body.replaceChildren(
            h('div', { class: 'row spread sky-head' }, h('h1', null, `${name} sky`), h('span', { class: 'muted' }, `${done} of ${all.length} complete`)),
            ...tiers.flatMap((t) => [t.about ? h('h2', null, t.about) : '', h('ul', { class: 'sky-map' }, t.levels.map(place))]),
          );
        }

        function place({ status: l, stages }) {
          const now = l.level === data.current;
          const note = l.passed ? 'Complete' : l.started || l.open ? `${l.known} of ${l.total}` : '';
          return h(
            'li',
            null,
            h(
              'a',
              {
                class: `${note ? 'begun' : ''} ${now ? 'current' : ''}`,
                href: `#/levels/${l.level}`,
                'aria-label': `Level ${l.level}, ${l.name}${l.theme ? `, ${l.theme}` : ''}, ${l.known} of ${l.total} kanji glowing${l.passed ? ', complete' : ''}${now ? ', current level' : ''}`,
              },
              figure(l.name, stages, { small: true }),
              h('span', { class: 'sky-name' }, l.name, ' ', h('span', { lang: 'ja' }, l.name_ja)),
              l.theme ? h('span', { class: 'small' }, l.theme) : null,
              h('span', { class: 'small muted' }, note),
            ),
          );
        }

        open(names.includes(skyShown) ? skyShown : home ? home.name : names[0]);
        v.root.append(
          h('div', { class: 'sky-tabs', role: 'group', 'aria-label': 'JLPT level' }, tabs),
          body,
          h('p', { class: 'muted small' }, 'A constellation is complete when 90% of its kanji glow. To switch, open any constellation and choose "Study this one now". JLPT groups are estimates, because no official list exists.'),
        );
      },
    );
  }

  function levelScreen(v, number, message) {
    v.root.classList.add('wide-page');
    loadInto(
      v,
      () => api('GET', `/api/levels/${encodeURIComponent(number)}`),
      (d) => {
        const s = d.status;
        const tile = (kind) => (x) => {
          const stage = x.stage === null ? 'none' : stageName(x.stage);
          const inside = [
            star(stage),
            h('b', { lang: 'ja' }, x.characters),
            x.reading ? h('span', { class: 'small', lang: 'ja' }, x.reading) : null,
            h('span', { class: 'small' }, x.meaning || ''),
          ];
          const label = { class: `tile ${kind}`, 'data-stage': stage, title: stage === 'none' ? 'Not started' : capital(stage) };
          return h('li', null, x.id === null ? h('span', label, inside) : h('a', { ...label, href: `#/items/${x.id}` }, inside));
        };
        const status = h('p', { class: 'muted small', role: 'status' }, message || '');
        const missing = s.total - s.started;
        let action = null;
        if (!s.open) {
          action = h('button', { type: 'button', class: 'wide' }, missing ? `Open level: add ${missing} kanji to lessons` : 'Open level: add its words');
          action.addEventListener('click', async () => {
            action.disabled = true;
            status.textContent = 'Opening…';
            try {
              const added = await api('POST', `/api/levels/${s.level}/open`, {});
              if (v.alive) levelScreen(v, number, `Added ${added.kanji} kanji and ${added.words} words to your lessons. More words open as kanji start to glow.`);
            } catch (error) {
              status.textContent = error.message;
              action.disabled = false;
            }
          });
        }
        let choose = null;
        if (d.current) choose = h('p', { class: 'muted' }, 'You are studying this constellation now.');
        else if (!s.passed) {
          choose = h('button', { type: 'button', class: 'primary wide' }, 'Study this one now');
          choose.addEventListener('click', async () => {
            choose.disabled = true;
            try {
              await api('POST', `/api/levels/${s.level}/switch`, {});
              if (v.alive) levelScreen(v, number, `${s.name} comes first in lessons and reviews until it is complete.`);
            } catch (error) {
              status.textContent = error.message;
              choose.disabled = false;
            }
          });
        }
        v.root.append(
          h(
            'div',
            { class: 'row spread' },
            h('a', { class: 'button', href: '#/levels' }, 'All levels'),
            h('span', { class: 'pair' }, s.level > 1 ? h('a', { class: 'button', href: `#/levels/${s.level - 1}` }, 'Previous') : null, s.level < d.of ? h('a', { class: 'button', href: `#/levels/${s.level + 1}` }, 'Next') : null),
          ),
          h(
            'div',
            { class: 'level-hero bleed' },
            sky(d),
            h(
              'div',
              null,
              h('span', { class: 'muted' }, `${d.tier}, level ${d.place} of ${d.group.levels}`),
              h('h1', null, s.name, ' ', h('span', { lang: 'ja' }, s.name_ja)),
              s.theme ? h('p', { class: 'theme' }, s.theme) : null,
              meter(s.passed ? 'Complete' : 'Glowing kanji', s.known, s.needed, s.passed ? `${s.known} of ${s.total} glowing` : `${s.known} of ${s.needed} to complete it`),
            ),
          ),
          choose || '',
          action || '',
          status,
          h('ul', { class: 'legend' }, STAGE_NAMES.map((n) => h('li', null, star(n), capital(n)))),
          h('h2', null, `Kanji (${d.kanji.length})`),
          h('ul', { class: 'tiles' }, d.kanji.map(tile('kanji'))),
          h('h2', null, `Words (${d.words.length})`),
          h('ul', { class: 'tiles words' }, d.words.map(tile('vocab'))),
        );
      },
    );
  }

  // ------------------------------------------------------------------ progress

  function progressScreen(v) {
    v.root.classList.add('wide-page');
    loadInto(
      v,
      () => api('GET', '/api/progress'),
      (d) => {
        const g = d.game;
        const stat = (value, label) => h('li', null, h('b', null, String(value)), h('span', { class: 'small' }, label));
        const heat = h('div', { class: 'heat', role: 'img', 'aria-label': `Activity in the last 12 weeks: ${g.days.filter(Boolean).length} active days` });
        for (let i = 0; i < g.first_weekday; i++) heat.append(h('i', { class: 'blank' }));
        const today = new Date();
        g.days.forEach((n, i) => {
          const day = new Date(today.getFullYear(), today.getMonth(), today.getDate() - (g.days.length - 1 - i));
          const heatLevel = n === 0 ? 0 : n < 10 ? 1 : n < 25 ? 2 : n < 50 ? 3 : 4;
          heat.append(h('i', { 'data-heat': String(heatLevel), title: `${day.toLocaleDateString()}: ${n}` }));
        });
        const order = [...d.badges].sort((a, b) => (b.have >= b.goal) - (a.have >= a.goal) || b.have / b.goal - a.have / a.goal);
        v.root.append(
          h('h1', null, 'Progress'),
          h('ul', { class: 'figures' }, stat(g.xp_total.toLocaleString(), 'total XP'), stat(g.streak, 'day streak'), stat(g.best_streak, 'best streak'), stat(g.reviews, 'reviews here')),
          h(
            'div',
            { class: 'halves' },
            h('section', null, h('h2', null, 'Today'), goalMeter(g.xp_today, d.daily_goal), h('p', { class: 'muted' }, streakText(g.streak))),
            h('section', null, h('h2', null, 'Last 12 weeks'), heat),
          ),
          h('h2', null, `Badges (${d.badges.filter((b) => b.have >= b.goal).length} of ${d.badges.length})`),
          h(
            'ul',
            { class: 'badges' },
            order.map((b) => {
              const got = b.have >= b.goal;
              return h(
                'li',
                { class: got ? 'got' : 'todo' },
                seal(b.icon),
                h(
                  'div',
                  null,
                  h('b', null, b.name),
                  h('span', { class: 'small' }, got ? `Earned: ${b.about}` : `${b.about} (${b.have} of ${b.goal})`),
                  got ? null : h('span', { class: 'meter-track', 'aria-hidden': 'true' }, barFill(b.have, b.goal)),
                ),
              );
            }),
          ),
          h('h2', null, 'Trouble spots'),
        );
        if (!d.trouble.length) {
          v.root.append(h('p', { class: 'muted' }, 'Nothing keeps going wrong.'));
          return;
        }
        v.root.append(
          h('p', { class: 'muted small' }, 'Items you miss most. Practice does not change their review times.'),
          h('ul', { class: 'tiles' }, d.trouble.map((i) => h('li', null, h('a', { class: 'tile', 'data-stage': i.stage_name, title: capital(i.stage_name), href: `#/items/${i.id}` }, star(i.stage_name), h('b', { lang: 'ja' }, plainName(i)), h('span', { class: 'small' }, i.meanings[0] || ''))))),
          h('button', { type: 'button', class: 'primary wide', onclick: () => mountQuiz(v, d.trouble, 'practice') }, `Practice these ${d.trouble.length}`),
        );
      },
    );
  }

  // ---------------------------------------------------------------------- quiz

  // Exit, progress bar and count, above the card.
  function quizTop(fill, count) {
    const exit = h('a', { class: 'exit', href: '#/', 'aria-label': 'Exit' });
    exit.innerHTML = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 5l14 14M19 5L5 19"/></svg>';
    return h('div', { class: 'quiz-top' }, exit, h('div', { class: 'meter-track', 'aria-hidden': 'true' }, fill), count);
  }

  // Used by reviews ("review"), the lesson quiz ("lesson") and ungraded
  // practice ("practice").
  function mountQuiz(v, items, mode) {
    v.root.classList.remove('wide-page');
    const quiz = createQuiz(items);
    const typer = Romaji.createTyper();
    const made = []; // jobs started here, moved to the banner when we leave

    let phase = 'ask'; // ask | checking | revealed | result | done
    let card = null; // the card on screen
    let last = null; // the latest answer, for undo
    let finish = null; // lesson mode: the "finish" job
    let busy = false; // a request is in flight
    let composing = false;
    let touched = false; // typed on this card
    let lockedValue = '';
    let combo = 0; // right answers in a row
    let bestCombo = 0;

    const progress = h('span', { class: 'progress' });
    const undoButton = keepFocus(
      h('button', { type: 'button', title: 'Ctrl+Z or ⌘Z', onclick: () => undo() }, 'Undo last answer'),
    );
    const roundFill = h('span', { class: 'meter-fill' });
    const face = h('div', { class: 'card' });
    const panel = h('div', { class: 'panel bleed first' }, quizTop(roundFill, progress), face);
    const band = h('div', { class: 'band', id: 'prompt' });
    const input = h('input', {
      type: 'text',
      id: 'answer',
      'aria-labelledby': 'prompt',
      autocomplete: 'off',
      autocapitalize: 'none',
      autocorrect: 'off',
      spellcheck: 'false',
      enterkeyhint: 'go',
    });
    const submitButton = keepFocus(h('button', { type: 'submit', class: 'primary' }, 'Check'), () => composing);
    const form = h('form', { class: 'answer', novalidate: true }, input, submitButton);
    const self = h('div', { class: 'selfgrade', tabindex: '-1' });
    const status = h('p', { class: 'status', role: 'status' });
    const feedback = h('div', { class: 'feedback' });
    const finished = h('div', { class: 'finished', hidden: true });
    const tools = h('div', { class: 'tools' }, undoButton);
    const quizArea = h('div', { class: 'quiz' }, band, form, self, status, feedback, tools);

    document.body.classList.add('in-session');
    v.root.replaceChildren(h('h1', { class: 'visually-hidden' }, mode === 'review' ? 'Reviews' : mode === 'lesson' ? 'Lesson quiz' : 'Practice'), panel, quizArea, finished);
    v.cleanups.push(() => {
      made.forEach((job) => (job.inline = false));
      renderBanner();
    });

    const convert = () => {
      if (!card || card.part !== 'reading') return;
      const result = typer.update(input.value, input.selectionStart);
      if (result.value !== input.value) {
        input.value = result.value;
        input.setSelectionRange(result.caret, result.caret);
      }
    };
    input.addEventListener('compositionstart', () => (composing = true));
    input.addEventListener('compositionend', () => {
      composing = false;
      if (phase === 'ask') convert();
    });
    input.addEventListener('input', (e) => {
      if (phase !== 'ask') {
        input.value = lockedValue;
        return;
      }
      touched = true;
      if (form.dataset.verdict) {
        delete form.dataset.verdict;
        status.textContent = '';
      }
      if (!composing && !e.isComposing) convert();
    });
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      submit();
    });

    function canUndo() {
      if (!last || busy || phase === 'checking' || finish) return false;
      return !last.job || last.job.status === 'done';
    }

    function saving() {
      return Boolean(last && last.job && last.job.status === 'sending');
    }

    function updateControls() {
      const p = quiz.progress();
      progress.textContent = `${p.finished} of ${p.total}`;
      roundFill.style.width = `${p.total ? (p.finished / p.total) * 100 : 0}%`;
      undoButton.disabled = !canUndo();
      undoButton.hidden = !last;
      const waiting = busy || phase === 'checking' || (phase === 'result' && saving());
      submitButton.disabled = waiting;
      submitButton.textContent = phase === 'result' ? 'Next' : 'Check';
      for (const button of v.root.querySelectorAll('button[data-action]')) button.disabled = waiting;
    }

    function actionButton(label, onclick, extra) {
      return h('button', { type: 'button', 'data-action': true, onclick, ...extra }, label);
    }

    function show(area) {
      panel.hidden = area !== 'quiz';
      quizArea.hidden = area !== 'quiz';
      finished.hidden = area !== 'finished';
    }

    function renderCard(message) {
      // Whatever is still unsaved from the previous card moves to the banner.
      made.forEach((job) => (job.inline = false));
      renderBanner();
      card = quiz.current();
      if (!card) {
        renderFinished();
        return;
      }
      show('quiz');
      document.body.classList.add('in-session'); // again, after undo from the end screen
      phase = 'ask';
      touched = false;
      composing = false;
      typer.reset();
      const reading = card.part === 'reading';
      face.replaceChildren(squares(card.item, false), h('span', { class: 'kind' }, capital(KIND_LABEL[card.item.kind])));
      panel.dataset.kind = card.item.kind;
      quizArea.dataset.part = card.part;
      // The other half is only a visual cue, so screen readers skip it.
      const half = (label, on) => (on ? h('strong', null, label) : h('span', { 'aria-hidden': 'true' }, label));
      band.replaceChildren(half('Meaning', !reading), card.item.parts.some((p) => p.part === 'reading') ? half('Reading', reading) : '');
      input.value = '';
      lockedValue = '';
      input.lang = reading ? 'ja' : 'en';
      input.placeholder = reading ? 'Reading, type romaji' : 'Meaning in English';
      delete form.dataset.verdict;
      form.hidden = card.selfGraded;
      self.replaceChildren();
      feedback.replaceChildren();
      tools.replaceChildren(undoButton);
      status.textContent = message || '';
      window.scrollTo(0, 0);
      if (card.selfGraded) {
        const reveal = actionButton('Reveal', () => revealCard(), { class: 'primary' });
        self.append(reveal);
        updateControls();
        reveal.focus();
      } else {
        updateControls();
        input.focus();
      }
    }

    function shake(message) {
      status.textContent = message;
      form.dataset.verdict = 'close';
      input.classList.remove('shake');
      void input.offsetWidth; // restart the animation
      input.classList.add('shake');
      input.focus();
    }

    async function submit() {
      if (composing) return;
      if (phase === 'result') {
        next();
        return;
      }
      if (phase !== 'ask' || busy || card.selfGraded) return;
      let value = input.value;
      if (card.part === 'reading') value = Romaji.toHiragana(value, { final: true });
      value = value.trim();
      if (!value) return;
      if (card.part === 'reading' && /[a-z]/i.test(value)) {
        // Unfinished romaji is a typing slip, not a wrong answer.
        shake('Finish the kana, some letters are left');
        return;
      }
      input.value = value;
      typer.reset();
      lockedValue = value;
      phase = 'checking';
      busy = true;
      delete form.dataset.verdict;
      status.textContent = 'Checking…';
      updateControls();

      let reply;
      try {
        reply = await api('POST', '/api/answer', { id: card.id, part: card.part, answer: value });
      } catch (error) {
        if (!v.alive) return;
        busy = false;
        if (error.status === 404) {
          quiz.drop(card.id);
          last = null;
          renderCard('That item no longer exists, so it was skipped.');
          return;
        }
        phase = 'ask';
        status.textContent = `Couldn't check: ${error.message} Press Enter to try again.`;
        updateControls();
        return;
      }
      if (!v.alive) return;
      busy = false;
      if (reply.verdict === 'close') {
        phase = 'ask';
        shake('Close. Check your spelling');
        updateControls();
        return;
      }
      applyAnswer(reply.verdict === 'correct', { typed: value, accepted: reply.accepted || [] });
    }

    function applyAnswer(correct, info) {
      const snapshot = quiz.snapshot();
      const answered = card;
      const { complete } = quiz.answer(correct);
      last = { snapshot, card: answered, correct, job: null, combo, bestCombo, ...info };
      combo = correct ? combo + 1 : 0;
      bestCombo = Math.max(bestCombo, combo);
      if (answered.part === 'reading' && autoplay.get()) speak(spoken(answered.item));
      phase = 'result';

      if (complete && mode === 'review') {
        const job = createJob(`review result for ${plainName(answered.item)}`, () => api('POST', '/api/grade', complete));
        job.itemId = complete.id;
        job.item = answered.item;
        last.job = track(job);
      }
      if (mode === 'lesson' && !quiz.current()) {
        const ids = items.map((item) => item.id);
        finish = track(createJob(`finished lesson (${ids.length} items)`, () => api('POST', '/api/lessons/finish', { ids })));
      }

      renderResult();
      if (last.job) last.job.send();
      else if (finish) finish.send();
    }

    function track(job) {
      job.inline = true;
      made.push(job);
      job.listeners.add(() => {
        if (!v.alive) return;
        // The feedback of the last card stays in the hidden quiz area.
        const slot = (phase === 'done' ? finished : feedback).querySelector('.save-line');
        const current = (last && last.job === job) || finish === job;
        if (slot && current && (phase === 'result' || phase === 'done')) fillSaveLine(slot, job);
        updateControls();
      });
      return job;
    }

    function fillSaveLine(slot, job) {
      slot.className = `save-line ${job.status}`;
      if (job.status === 'failed') {
        slot.replaceChildren(
          `Couldn't save the ${job === finish ? 'finished lesson' : 'result'}: ${job.error} `,
          h('button', { type: 'button', onclick: () => job.send() }, 'Retry'),
        );
      } else if (job.status === 'gone') {
        slot.replaceChildren(`Not changed (it may already be saved): ${job.error}`);
      } else if (job.status !== 'done') {
        slot.replaceChildren('Saving…');
      } else if (job === finish) {
        slot.replaceChildren(`Lesson complete. ${job.result.finished} items moved to reviews.`);
      } else {
        const g = job.result;
        const up = g.to_stage > g.from_stage;
        const moved = stageName(g.from_stage) !== g.stage_name;
        const title = up ? (moved ? `Now ${g.stage_name}` : `Up a step, still ${g.stage_name}`) : moved ? `Back to ${g.stage_name}` : `Stays ${g.stage_name}`;
        const when = g.to_stage >= 9 ? 'No more reviews' : `Next review ${fmtNext(g.available_at)}`;
        slot.classList.add(up ? 'up' : 'down');
        slot.replaceChildren(
          star(g.stage_name, { extra: job.shown ? '' : 'press' }),
          h('span', null, h('strong', null, title), when, h('span', { class: 'block' }, `+${g.xp} XP${combo >= 3 ? `, ${combo} right in a row` : ''}`)),
        );
        job.shown = true;
        const news = [];
        if (g.unlocked.length) {
          news.push(h('p', { class: 'unlock' }, 'New words in lessons: ', h('span', { lang: 'ja' }, g.unlocked.join('、'))));
        }
        if (g.level_passed) {
          news.push(
            h('p', { class: 'level-up' }, `Constellation complete: ${g.level_passed.name}. `, h('a', { href: `#/levels/${g.level_passed.level + 1}` }, 'See the next level')),
          );
          if (!job.cheered) confetti();
          job.cheered = true;
        }
        const old = slot.nextElementSibling;
        if (old && old.matches('.news')) old.remove();
        if (news.length) slot.after(h('div', { class: 'news' }, news));
      }
    }

    function renderResult() {
      const { card: answered, correct } = last;
      const item = answered.item;
      const reading = answered.part === 'reading';
      const verdict = correct ? 'Correct' : answered.selfGraded ? 'Missed. It will come back.' : 'Not quite. It will come back.';
      status.textContent = verdict;
      form.dataset.verdict = correct ? 'correct' : 'wrong';

      const nodes = [];
      if (last.added) nodes.push(h('p', { class: 'muted small' }, 'Added as a synonym.'));
      if (!answered.selfGraded) {
        const list = reading ? jaList(last.accepted) : enList(last.accepted);
        nodes.push(h('p', { class: correct ? 'muted small' : 'accepted' }, 'Accepted: ', list));
        if (!correct) {
          nodes.push(
            facts([
              ['Mnemonic', item.mnemonic],
              ['Note', item.note],
            ]),
          );
          if (!reading) {
            nodes.push(actionButton('Add my answer as a synonym', () => addSynonym()));
          }
        }
      }
      // Closed at first: it gives away the half that may still come.
      nodes.push(h('details', { class: 'more' }, h('summary', null, 'Readings, mnemonic, examples'), itemFacts(item)));
      const job = last.job || finish;
      const slot = h('div', { class: 'save-line' });
      if (job) nodes.unshift(slot);
      feedback.replaceChildren(...nodes);
      if (job) fillSaveLine(slot, job);
      tools.replaceChildren(speakButton(item) || '', undoButton);

      if (answered.selfGraded) {
        const nextButton = actionButton('Next', () => next(), { class: 'primary' });
        self.querySelector('.choices').replaceChildren(nextButton);
        updateControls();
        nextButton.focus();
        // A button that is disabled while saving cannot take the focus.
        if (nextButton.disabled) self.focus();
      } else {
        updateControls();
        input.focus();
      }
    }

    function next() {
      if (phase !== 'result' || busy || saving()) return;
      renderCard();
    }

    function revealCard() {
      if (phase !== 'ask' || busy || !card.selfGraded) return;
      phase = 'revealed';
      const item = card.item;
      self.replaceChildren(
        facts([
          ['Meanings', enList(item.meanings)],
          ['Readings', item.kind === 'component' ? null : jaList(item.readings)],
          ['Note', item.note],
          ['Mnemonic', item.mnemonic],
        ]),
      );
      if (item.kind === 'component' && !(item.meanings || []).length) self.append(nameForm(item));
      self.append(
        h(
          'div',
          { class: 'choices' },
          actionButton('Knew it (Y)', () => selfAnswer(true), { class: 'primary' }),
          actionButton("Didn't (N)", () => selfAnswer(false)),
        ),
      );
      updateControls();
      self.focus();
    }

    function selfAnswer(knew) {
      if (phase !== 'revealed' || busy) return;
      applyAnswer(knew, { typed: '', accepted: [] });
    }

    function nameForm(item) {
      const field = h('input', { type: 'text', autocomplete: 'off', id: 'name-field' });
      const note = h('span', { class: 'muted small', role: 'status' });
      const button = h('button', { type: 'submit' }, 'Save name');
      const el = h(
        'form',
        { class: 'name-form' },
        h('label', { for: 'name-field' }, 'Give this component a name (your own words)'),
        h('div', { class: 'row' }, field, button),
        note,
      );
      el.addEventListener('submit', async (e) => {
        e.preventDefault();
        const name = field.value.trim();
        if (!name || button.disabled) return;
        button.disabled = true;
        note.textContent = 'Saving…';
        try {
          quiz.setItem(await api('PATCH', `/api/items/${item.id}`, { meanings: [name] }));
          note.textContent = `Saved: ${name}`;
          field.disabled = true;
          if (v.alive) self.focus();
        } catch (error) {
          note.textContent = error.message;
          button.disabled = false;
        }
      });
      return el;
    }

    async function addSynonym() {
      if (busy || phase !== 'result' || !last || last.correct) return;
      const answer = last;
      busy = true;
      updateControls();
      let item;
      try {
        item = await api('POST', `/api/items/${answer.card.id}/synonym`, { meaning: answer.typed });
      } catch (error) {
        busy = false;
        if (!v.alive) return;
        status.textContent = `Couldn't add the synonym: ${error.message}`;
        updateControls();
        return;
      }
      busy = false;
      quiz.setItem(item);
      if (!v.alive) return;
      quiz.restore(answer.snapshot);
      combo = answer.combo;
      bestCombo = answer.bestCombo;
      card = answer.card;
      applyAnswer(true, { typed: answer.typed, accepted: item.meanings || [], added: true });
    }

    async function undo() {
      if (!canUndo()) return;
      const answer = last;
      if (answer.job) {
        busy = true;
        updateControls();
        try {
          const reply = await api('POST', '/api/undo', { log_id: answer.job.result.log_id });
          quiz.setItem(reply.item);
        } catch (error) {
          busy = false;
          if (!v.alive) return;
          status.textContent = `Couldn't undo: ${error.message}`;
          updateControls();
          return;
        }
        busy = false;
        if (!v.alive) return;
      }
      quiz.restore(answer.snapshot);
      combo = answer.combo;
      bestCombo = answer.bestCombo;
      if (answer.job) made.splice(made.indexOf(answer.job), 1);
      last = null;
      renderCard('Undone. Answer it again.');
    }

    function renderFinished() {
      phase = 'done';
      const p = quiz.progress();
      const slot = h('div', { class: 'save-line' });
      if (finish) {
        finish.inline = true;
        fillSaveLine(slot, finish);
        renderBanner();
      }
      const labels = { review: 'Another round', lesson: 'More lessons', practice: 'Back to progress' };
      if (mode === 'lesson') {
        const learned = new Set(items.map((x) => x.id));
        lessonsPicked = lessonsPicked.filter((id) => !learned.has(id));
        if (lessonsPicked.length) labels.lesson = `Next round, ${lessonsPicked.length} left`;
      }
      const onward = () => {
        nextRound = mode === 'lesson' && lessonsPicked.length > 0;
        route();
      };
      const again = h('button', { type: 'button', class: 'primary', onclick: onward }, labels[mode]);
      const xp = made.reduce((sum, job) => sum + ((job.result && job.result.xp) || 0), 0) + (mode === 'lesson' ? 5 * p.total : 0);
      const today = h('div', { class: 'after' });
      const perfect = p.finished > 0 && p.clean === p.finished;
      const name = { review: 'Round', lesson: 'Lesson', practice: 'Practice' }[mode];
      const title = perfect && mode === 'review' ? 'Perfect round' : `${name} done`;
      const gains = made.map((job) => job.result && job.item && { ...job.result, item: job.item }).filter((g) => g && g.to_stage > g.from_stage && stageName(g.from_stage) !== g.stage_name);
      const art = h('div', { class: 'finish-art' }, star(perfect ? 'gold' : 'brilliant', { extra: 'press' }));
      finished.replaceChildren(
        h(
          'div',
          { class: 'finish-hero bleed first' },
          art,
          h('h2', null, mode === 'practice' ? title : `${title}, ${xp} XP`),
          h('p', null, `${p.clean} of ${p.finished} without a mistake. Best run: ${bestCombo}.`),
        ),
        finish ? slot : '',
        today,
        gains.length
          ? h(
              'section',
              null,
              h('h2', null, 'Brighter stars'),
              h(
                'ul',
                { class: 'gains' },
                gains.map((g) =>
                  h('li', null, h('b', { lang: 'ja' }, plainName(g.item)), h('span', null, enList((g.item.meanings || []).slice(0, 2))), star(g.stage_name, { label: capital(g.stage_name) })),
                ),
              ),
            )
          : '',
        h('div', { class: 'row' }, again, h('a', { class: 'button', href: '#/' }, 'Home')),
      );
      if (mode !== 'practice') {
        confetti();
        // Only decoration: without it the screen is still complete.
        api('GET', '/api/summary').then(
          (s) =>
            today.replaceChildren(
              h('h2', null, 'Today'),
              goalMeter(s.xp_today, s.daily_goal),
              h('p', { class: 'muted' }, `${streakText(s.streak)} ${s.due_today ? `${s.due_today} reviews left today.` : s.due ? 'Your reviews for today are done.' : 'No reviews left for now.'}`),
            ),
          () => {},
        );
        showGains(art, gains);
      }
      show('finished');
      document.body.classList.remove('in-session');
      updateControls();
      again.focus({ preventScroll: true });
      window.scrollTo(0, 0);
    }

    // Swaps the star of the finish screen for the constellation this round
    // worked on, with the kanji that got brighter. Only decoration as well.
    async function showGains(art, gains) {
      try {
        const passed = made.map((job) => job.result && job.result.level_passed).find(Boolean);
        const number = passed ? passed.level : ((await api('GET', '/api/summary')).level || { status: {} }).status.level;
        if (!number) return;
        const level = await api('GET', `/api/levels/${number}`);
        const ids = new Set(gains.map((g) => g.item.id));
        const named = level.kanji.map((x, i) => [i, x]).filter(([, x]) => ids.has(x.id)).slice(0, 4);
        if (!v.alive || (!named.length && !passed)) return;
        art.replaceChildren(
          figure(level.status.name, level.kanji.map((x) => x.stage), { named: new Map(named.map(([i, x]) => [i, x.characters])) }),
          h('span', null, level.status.name, ' ', h('span', { lang: 'ja' }, level.status.name_ja)),
        );
      } catch (error) {
        // The star stays.
      }
    }

    v.onKey = (e) => {
      const target = e.target;
      const inField = target.matches('input, textarea, select');
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'z') {
        // With typed text in the box, leave the browser's own undo alone.
        if (inField && target !== input) return;
        if (phase === 'ask' && touched) return;
        if (!canUndo()) return;
        e.preventDefault();
        undo();
        return;
      }
      if (e.ctrlKey || e.metaKey || e.altKey || (inField && target !== input)) return;
      if (phase === 'revealed' && (e.key === 'y' || e.key === 'n')) {
        e.preventDefault();
        selfAnswer(e.key === 'y');
      } else if (e.key === 'Enter' && phase === 'result' && !target.matches('input, button, a')) {
        e.preventDefault();
        next();
      }
    };

    renderCard();
  }

  function reviewsScreen(v, more) {
    loadInto(
      v,
      () => api('GET', more === true ? '/api/reviews?more=true' : '/api/reviews'),
      (data) => {
        // Items whose result is still waiting to be saved are not asked again.
        const unsaved = new Set([...jobs].map((job) => job.itemId));
        const items = data.items.filter((item) => !unsaved.has(item.id));
        if (!items.length && data.total > unsaved.size) {
          v.root.append(
            h('h1', null, 'Done for today'),
            h('p', null, 'The other reviews wait for the next days. Waiting costs you nothing.'),
            h(
              'div',
              { class: 'row' },
              h('a', { class: 'button', href: '#/' }, 'Home'),
              h('button', { type: 'button', onclick: () => (v.root.replaceChildren(), reviewsScreen(v, true)) }, 'One more round'),
            ),
          );
          return;
        }
        if (!items.length) {
          v.root.append(h('h1', null, 'Reviews'), h('p', null, 'Nothing is due right now.'), h('p', null, h('a', { href: '#/' }, 'Home')));
          return;
        }
        mountQuiz(v, items, 'review');
      },
    );
  }

  // ------------------------------------------------------------------- lessons

  // Lessons picked but not learned yet; they come in rounds of a few.
  let lessonsPicked = [];
  let nextRound = false; // set by the button after a round

  // Learn the next few of the picked ones.
  function lessonRound(v, size) {
    const ids = lessonsPicked.slice(0, size);
    loadInto(
      v,
      () => api('GET', `/api/lessons?ids=${ids.join(',')}`),
      ({ items }) => {
        if (items.length) {
          studyBatch(v, items);
          return;
        }
        lessonsPicked = lessonsPicked.slice(size); // learned on another device meanwhile
        lessonsScreen(v);
      },
    );
  }

  function lessonsScreen(v) {
    const going = nextRound;
    nextRound = false;
    loadInto(
      v,
      () => api('GET', '/api/lessons/waiting'),
      (data) => {
        if (!data.waiting) {
          v.root.append(h('h1', null, 'Lessons'), h('p', null, 'No lessons waiting.'), h('p', null, h('a', { href: '#/add' }, 'Add a word')));
          return;
        }
        const waiting = new Set(data.groups.flatMap((g) => g.items.map((x) => x.id)));
        lessonsPicked = lessonsPicked.filter((id) => waiting.has(id));
        if (going && lessonsPicked.length) lessonRound(v, data.batch_size);
        else lessonPicker(v, data);
      },
    );
  }

  // What to learn now. The next batch is picked already, so Start is enough.
  function lessonPicker(v, data) {
    const picked = new Set(lessonsPicked.length ? lessonsPicked : data.next);
    const order = data.groups.flatMap((g) => g.items.map((x) => x.id));
    const alls = []; // [button, ids] to pick a whole constellation
    const tiles = new Map(); // id -> button
    const status = h('p', { class: 'muted small', role: 'status' });
    const start = h('button', { type: 'button', class: 'primary' });
    const clear = h('button', { type: 'button' }, 'Clear');

    function update(message) {
      const n = picked.size;
      for (const [id, tile] of tiles) tile.setAttribute('aria-pressed', String(picked.has(id)));
      start.textContent = n ? `Start ${n} ${n === 1 ? 'lesson' : 'lessons'}` : 'Pick something to learn';
      start.disabled = !n;
      clear.disabled = !n;
      for (const [button, ids] of alls) button.setAttribute('aria-pressed', String(ids.every((id) => picked.has(id))));
      const rounds = n > data.batch_size ? ` You learn them ${data.batch_size} at a time.` : '';
      const over = n - data.left_today;
      status.textContent = message || `${n} picked.${rounds}${over > 0 ? ` ${over} more than your daily goal; their reviews start in 4 hours.` : ''}`;
    }

    function toggle(id) {
      if (!picked.delete(id)) picked.add(id);
      update();
    }

    // Picks all of them, or none if all are picked already.
    function pickAll(label, name, items) {
      const ids = items.map((x) => x.id);
      const button = h('button', { type: 'button', class: 'pick-all', 'aria-label': `Pick ${name}` }, label);
      button.addEventListener('click', () => {
        const drop = ids.every((id) => picked.has(id));
        for (const id of ids) {
          if (drop) picked.delete(id);
          else picked.add(id);
        }
        update();
      });
      alls.push([button, ids]);
      return button;
    }

    function tile(x) {
      const button = h(
        'button',
        { type: 'button', class: 'tile pick', onclick: () => toggle(x.id) },
        h('b', { lang: 'ja' }, x.characters || '?'),
        x.kind === 'vocab' && x.reading && x.reading !== x.characters ? h('span', { class: 'small', lang: 'ja' }, x.reading) : null,
        h('span', { class: 'small' }, x.meaning || ''),
      );
      tiles.set(x.id, button);
      return h('li', null, button);
    }

    function group(g, i) {
      const words = g.items.filter((x) => x.kind === 'vocab');
      const signs = g.items.filter((x) => x.kind !== 'vocab');
      const count = [signs.length ? `${signs.length} kanji` : null, words.length ? `${words.length} ${words.length === 1 ? 'word' : 'words'}` : null].filter(Boolean).join(', ');
      const name = g.name || 'the others';
      const list = h(
        'details',
        { class: 'more', open: i === 0 || g.items.some((x) => picked.has(x.id)) },
        h('summary', null, h('b', null, g.name || 'Other'), ' ', g.name_ja ? h('span', { lang: 'ja' }, g.name_ja) : null, h('span', { class: 'muted small' }, ` ${count}${g.current ? ', your current one' : ''}`)),
        signs.length ? h('ul', { class: 'tiles' }, signs.map(tile)) : null,
        words.length ? h('ul', { class: 'tiles words' }, words.map(tile)) : null,
      );
      const both = signs.length && words.length;
      return h('div', { class: 'pick-group' }, h('div', { class: 'pick-alls' }, both ? pickAll('Kanji', `the kanji of ${name}`, signs) : null, pickAll('All', `all of ${name}`, g.items)), list);
    }

    clear.addEventListener('click', () => {
      picked.clear();
      update();
    });
    start.addEventListener('click', () => {
      lessonsPicked = order.filter((id) => picked.has(id));
      lessonRound(v, data.batch_size);
    });
    v.root.replaceChildren(h('h1', null, 'Pick your lessons'), h('div', { class: 'picker-bar' }, h('div', { class: 'row' }, start, clear), status), h('div', { class: 'picker' }, data.groups.map(group)));
    update();
  }

  function studyBatch(v, items) {
    const fields = new Map(); // "id:field" -> saver
    let commits = []; // for the textareas now on screen
    const asked = {}; // item id -> Claude's text on its way
    let index = 0;

    function saver(item, field) {
      const key = `${item.id}:${field}`;
      if (!fields.has(key)) {
        const s = { saved: item[field] || '', draft: item[field] || '' };
        s.job = createJob(`${field} for ${plainName(item)}`, async () => {
          while (s.draft !== s.saved) {
            const sent = s.draft;
            await api('PATCH', `/api/items/${item.id}`, { [field]: sent });
            s.saved = sent;
          }
        });
        fields.set(key, s);
      }
      return fields.get(key);
    }

    function noteField(item, field, label) {
      const s = saver(item, field);
      const state = h('span', { class: 'muted small', role: 'status' });
      const area = h('textarea', { rows: '3', value: s.draft, id: `f-${field}` });
      const update = () => {
        state.textContent =
          s.job.status === 'sending' ? 'Saving…' : s.job.status === 'done' ? 'Saved' : s.job.error ? `Not saved: ${s.job.error}` : '';
      };
      s.job.listeners.clear();
      s.job.listeners.add(update);
      update();
      const commit = () => {
        s.draft = area.value;
        item[field] = s.draft;
        if (s.draft !== s.saved) s.job.send();
      };
      area.addEventListener('blur', commit);
      commits.push({ commit, dirty: () => area.value !== s.saved });
      return h('div', { class: 'field' }, h('label', { for: `f-${field}` }, label), area, state);
    }

    const flush = () => commits.forEach((c) => c.commit());
    v.cleanups.push(flush);
    v.dirty = () => commits.some((c) => c.dirty());

    document.body.classList.add('in-session');

    function slide() {
      flush();
      commits = [];
      const item = items[index];
      const end = index === items.length - 1;
      const written = h('div', null, itemFacts(item));
      if (!item.written && item.characters) {
        const note = h('p', { class: 'muted small', role: 'status' }, 'Claude is writing a mnemonic and examples…');
        written.append(note);
        asked[item.id] = asked[item.id] || writeText(item);
        asked[item.id].then(
          (full) => {
            item.written = full.written;
            item.scene = full.scene;
            written.replaceChildren(itemFacts(item));
          },
          (error) => (note.textContent = `No mnemonic yet: ${error.message}`),
        );
      }
      const back = h('button', { type: 'button', disabled: index === 0, onclick: () => go(-1) }, 'Back');
      const forward = h('button', { type: 'button', class: 'primary', onclick: () => go(1) }, end ? 'Start quiz' : 'Next');
      v.root.replaceChildren(
        h('h1', { class: 'visually-hidden' }, 'Lessons'),
        h(
          'div',
          { class: 'panel bleed first', 'data-kind': item.kind },
          quizTop(barFill(index + 1, items.length), h('span', { class: 'progress' }, `${index + 1} of ${items.length}`)),
          h('div', { class: 'card' }, squares(item, true), h('span', { class: 'kind' }, capital(KIND_LABEL[item.kind]))),
        ),
        h('div', { class: 'tools' }, speakButton(item) || ''),
        written,
        noteField(item, 'mnemonic', 'My mnemonic'),
        noteField(item, 'note', 'My note'),
        h('div', { class: 'row spread' }, back, forward),
      );
      window.scrollTo(0, 0);
      forward.focus({ preventScroll: true });
    }

    function go(step) {
      if (index + step >= items.length) {
        flush();
        commits = [];
        v.dirty = null;
        mountQuiz(v, items, 'lesson');
        return;
      }
      index = Math.max(0, index + step);
      slide();
    }

    v.onKey = (e) => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.target.matches('input, textarea, select')) return;
      if (e.key === 'ArrowRight' && index < items.length - 1) go(1);
      else if (e.key === 'ArrowLeft' && index > 0) go(-1);
    };

    slide();
  }

  // --------------------------------------------------------------------- items

  const itemFilter = { q: '', kind: '', stage: '', jlpt: '' };

  function itemsScreen(v) {
    let shown = 0;
    let request = 0;
    let timer = null;

    const search = h('input', {
      type: 'search',
      value: itemFilter.q,
      placeholder: 'Characters, reading or meaning',
      'aria-label': 'Search items',
      autocomplete: 'off',
      autocapitalize: 'none',
      autocorrect: 'off',
      spellcheck: 'false',
    });
    const select = (label, key, options) => {
      const el = h(
        'select',
        { 'aria-label': label },
        h('option', { value: '' }, `All ${label.toLowerCase()}s`),
        options.map(([value, text]) => h('option', { value }, text)),
      );
      el.value = itemFilter[key];
      el.addEventListener('change', () => {
        itemFilter[key] = el.value;
        load(true);
      });
      return el;
    };
    const count = h('p', { class: 'muted small', role: 'status' });
    const list = h('ul', { class: 'items' });
    const more = h('button', { type: 'button', hidden: true, onclick: () => load(false) }, 'Load more');

    v.root.append(
      h('div', { class: 'row spread' }, h('h1', null, 'Library'), h('a', { class: 'button primary', href: '#/add' }, 'Add a word')),
      search,
      h(
        'div',
        { class: 'row' },
        select('Kind', 'kind', Object.entries(KIND_LABEL)),
        select('Stage', 'stage', [...STAGE_NAMES.map((s) => [s, capital(s)]), ['unopened', 'Not opened yet']]),
        select('JLPT level', 'jlpt', ['N5', 'N4', 'N3', 'N2', 'N1'].map((n) => [n, n])),
      ),
      count,
      list,
      more,
    );

    const changed = () => {
      itemFilter.q = search.value;
      clearTimeout(timer);
      timer = setTimeout(() => load(true), 250);
    };
    search.addEventListener('input', (e) => {
      if (!e.isComposing) changed();
    });
    search.addEventListener('compositionend', changed);
    v.cleanups.push(() => clearTimeout(timer));

    async function load(reset) {
      const mine = ++request;
      const offset = reset ? 0 : shown;
      const params = new URLSearchParams({ q: itemFilter.q.trim(), offset: String(offset), limit: '50' });
      if (itemFilter.kind) params.set('kind', itemFilter.kind);
      if (itemFilter.stage) params.set('stage', itemFilter.stage);
      if (itemFilter.jlpt) params.set('jlpt', itemFilter.jlpt);
      more.disabled = true;
      let data;
      try {
        data = await api('GET', `/api/items?${params}`);
      } catch (error) {
        if (mine !== request || !v.alive) return;
        count.textContent = error.message;
        more.disabled = false;
        more.hidden = false;
        more.textContent = 'Retry';
        return;
      }
      if (mine !== request || !v.alive) return;
      if (reset) {
        list.replaceChildren();
        shown = 0;
      }
      list.append(...data.items.map(itemRow), ...data.unopened.map(unopenedRow));
      const got = data.items.length + data.unopened.length;
      shown += got;
      const own = data.total === 1 ? '1 item' : `${data.total} items`;
      const waiting = `${data.unopened_total} kanji not opened yet`;
      count.textContent = !data.unopened_total ? own : data.total ? `${own}, ${waiting}` : waiting;
      more.disabled = false;
      more.textContent = 'Load more';
      more.hidden = shown >= data.total + data.unopened_total || !got;
    }

    load(true);
  }

  function itemRow(item) {
    return h(
      'li',
      null,
      h(
        'a',
        { href: `#/items/${item.id}` },
        characters(item, false),
        h(
          'span',
          { class: 'summary' },
          item.kind === 'vocab' && item.reading ? h('span', { lang: 'ja', class: 'small' }, item.reading) : null,
          h('span', null, (item.meanings || []).length ? enList(item.meanings.slice(0, 3)) : 'No name yet'),
          h('span', { class: 'muted small' }, capital(KIND_LABEL[item.kind])),
        ),
        star(item.stage_name, { label: capital(item.stage_name) }),
      ),
    );
  }

  // A kanji of a constellation that isn't open yet.
  function unopenedRow(k) {
    return h(
      'li',
      { class: 'unopened' },
      h(
        'a',
        { href: `#/kanji/${encodeURIComponent(k.characters)}` },
        characters(k, false),
        h('span', { class: 'summary' }, h('span', null, enList(k.meanings.slice(0, 3))), h('span', { class: 'small' }, `${k.jlpt}, ${k.constellation}, not opened yet`)),
      ),
    );
  }

  // Its card before it is a lesson: only to look at.
  function previewScreen(v, arg) {
    const kanji = decodeURIComponent(arg);
    loadInto(
      v,
      () => api('GET', `/api/kanji/${encodeURIComponent(kanji)}`),
      ({ item, id, level, constellation, theme }) => {
        if (id !== null) {
          location.replace(`#/items/${id}`);
          return;
        }
        const status = h('p', { role: 'status' });
        const add = h('button', { type: 'button', class: 'primary' }, 'Add to my lessons');
        add.addEventListener('click', async () => {
          add.disabled = true;
          try {
            const reply = await api('POST', '/api/add-kanji', { kanji: [kanji], components: true });
            const own = reply.items.find((i) => i.kind === 'kanji');
            if (v.alive) location.replace(`#/items/${own.id}`);
          } catch (error) {
            status.textContent = error.message;
            add.disabled = false;
          }
        });
        v.root.append(
          h('p', null, h('a', { class: 'button', href: '#/items' }, 'Back to library')),
          h('div', { class: 'card bleed', 'data-kind': 'kanji' }, squares(item, true), h('span', { class: 'kind' }, 'Kanji')),
          h('p', { class: 'muted' }, `Not opened yet. ${item.jlpt}, in the constellation ${constellation} (${theme}).`),
          h('div', { class: 'row' }, add, h('a', { class: 'button', href: `#/levels/${level}` }, `See ${constellation}`)),
          status,
          itemFacts(item),
          item.scene ? '' : h('p', { class: 'muted' }, item.written ? 'No animation yet.' : 'No story or animation yet.'),
        );
      },
    );
  }

  // ---------------------------------------------------------------------- edit

  const lines = (text) =>
    text
      .split('\n')
      .map((s) => s.trim())
      .filter(Boolean);

  function editScreen(v, id) {
    loadInto(
      v,
      () => api('GET', `/api/items/${encodeURIComponent(id)}`),
      (item) => renderEditor(v, item),
    );
  }

  function renderEditor(v, item, message) {
    const inputs = {};
    const field = (key, label, rows, lang, value) => {
      const attrs = { id: `e-${key}`, lang, value, spellcheck: lang === 'ja' ? 'false' : undefined };
      const el = rows
        ? h('textarea', { ...attrs, rows: String(rows) })
        : h('input', { ...attrs, type: 'text', autocomplete: 'off', autocapitalize: 'none', autocorrect: 'off' });
      inputs[key] = { el, was: value };
      return h('div', { class: 'field' }, h('label', { for: `e-${key}` }, label), el);
    };

    function changes() {
      const patch = {};
      for (const [key, { el, was }] of Object.entries(inputs)) {
        if (el.value === was) continue;
        if (key === 'meanings' || key === 'readings') patch[key] = lines(el.value);
        else patch[key] = key === 'characters' ? el.value.trim() : el.value;
      }
      return patch;
    }

    const status = h('span', { class: 'muted small', role: 'status' }, message || '');
    const save = h('button', { type: 'submit', class: 'primary' }, 'Save changes');
    const form = h(
      'form',
      null,
      field('characters', item.characters ? 'Characters' : 'Characters (none yet, fill in if you like)', 0, 'ja', item.characters || ''),
      field('meanings', 'Meanings, one per line', 3, 'en', (item.meanings || []).join('\n')),
      field('readings', 'Readings, one per line', 3, 'ja', (item.readings || []).join('\n')),
      field('mnemonic', 'My mnemonic', 3, undefined, item.mnemonic || ''),
      field('note', 'My note', 3, undefined, item.note || ''),
      field('context', 'Example sentence', 2, 'ja', item.context || ''),
      h('div', { class: 'row' }, save, status),
    );
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const patch = changes();
      if (save.disabled) return;
      if (!Object.keys(patch).length) {
        status.textContent = 'No changes.';
        return;
      }
      save.disabled = true;
      status.textContent = 'Saving…';
      try {
        const updated = await api('PATCH', `/api/items/${item.id}`, patch);
        if (v.alive) renderEditor(v, updated, 'Saved.');
      } catch (error) {
        status.textContent = error.message;
        save.disabled = false;
      }
    });
    v.dirty = () => Object.keys(changes()).length > 0;

    const danger = h('div', { class: 'danger' });
    const askDelete = () => {
      const problem = h('span', { class: 'error', role: 'alert' });
      const cancel = h('button', { type: 'button', onclick: () => resting().focus() }, 'Cancel');
      const confirm = h('button', { type: 'button', class: 'destructive' }, 'Yes, delete it');
      confirm.addEventListener('click', async () => {
        confirm.disabled = true;
        cancel.disabled = true;
        try {
          await api('DELETE', `/api/items/${item.id}`);
          if (v.alive) location.hash = '#/items';
        } catch (error) {
          problem.textContent = error.message;
          confirm.disabled = false;
          cancel.disabled = false;
        }
      });
      danger.replaceChildren(h('p', null, 'Delete this item and its history? This cannot be undone.'), h('div', { class: 'row' }, confirm, cancel), problem);
      cancel.focus();
    };
    function resting() {
      const button = h('button', { type: 'button', class: 'destructive', onclick: askDelete }, 'Delete item');
      danger.replaceChildren(button);
      return button;
    }
    resting();

    const rewriteNote = h('span', { class: 'muted small', role: 'status' });
    const rewriteButton = h('button', { type: 'button' }, item.written ? 'Write a new mnemonic and examples' : 'Write a mnemonic and examples');
    const rewrite = item.characters ? h('div', { class: 'row' }, rewriteButton, rewriteNote) : '';
    rewriteButton.addEventListener('click', async () => {
      rewriteButton.disabled = true;
      rewriteNote.textContent = 'Claude is writing, about 15 seconds…';
      try {
        const updated = await writeText(item);
        if (!v.alive) return;
        if (v.dirty()) {
          rewriteNote.textContent = 'Written. Save your changes to see it.';
          return;
        }
        renderEditor(v, updated);
      } catch (error) {
        rewriteNote.textContent = error.message;
        rewriteButton.disabled = false;
      }
    });

    const study = studyOf({ ...item, context: '' }); // the context is in the form
    const right = (ok, bad) => `${ok || 0} right, ${bad || 0} wrong`;
    v.root.replaceChildren(
      h('p', null, h('a', { class: 'button', href: '#/items' }, 'Back to library')),
      h('h1', { class: 'visually-hidden' }, 'Edit item'),
      h('div', { class: 'card bleed', 'data-kind': item.kind }, squares(item, true), h('span', { class: 'kind' }, capital(KIND_LABEL[item.kind]))),
      h('div', { class: 'tools' }, speakButton(item) || ''),
      study || '',
      facts([
        ['Stage', `${capital(item.stage_name)} (${item.stage})`],
        ['Next review', item.stage > 0 && item.stage < 9 ? fmtNext(item.available_at) : null],
        ['Meaning answers', right(item.meaning_correct, item.meaning_incorrect)],
        ['Reading answers', item.kind === 'component' ? null : right(item.reading_correct, item.reading_incorrect)],
        ['Source', item.source],
        ...(study
          ? []
          : [
              ...readingRows(item),
              ...writtenRows(item),
              ['Components', partList(item.components)],
              ['Kanji', partList(item.kanji)],
              ['Your words with it', partList(item.words)],
            ]),
      ]),
      rewrite,
      form,
      danger,
    );
  }

  // ----------------------------------------------------------------------- add

  const addState = { q: '', entries: null };

  function addScreen(v) {
    let request = 0;
    let timer = null;
    const search = h('input', {
      type: 'search',
      value: addState.q,
      placeholder: 'Japanese or English',
      'aria-label': 'Search the dictionary',
      autocomplete: 'off',
      autocapitalize: 'none',
      autocorrect: 'off',
      spellcheck: 'false',
      enterkeyhint: 'search',
    });
    const form = h('form', { class: 'row' }, search, h('button', { type: 'submit', class: 'primary' }, 'Search'));
    const status = h('p', { class: 'muted small', role: 'status' });
    const results = h('ul', { class: 'entries' });
    v.root.append(h('h1', null, 'Add a word'), form, status, results);

    async function run() {
      clearTimeout(timer);
      const q = search.value.trim();
      const mine = ++request;
      addState.q = search.value;
      if (!q) {
        addState.entries = null;
        results.replaceChildren();
        status.textContent = '';
        return;
      }
      status.textContent = 'Searching…';
      let data;
      try {
        data = await api('GET', `/api/dict/search?q=${encodeURIComponent(q)}`);
      } catch (error) {
        if (mine === request && v.alive) status.textContent = error.message;
        return;
      }
      if (mine !== request || !v.alive) return;
      addState.entries = data.entries;
      render();
    }

    function render() {
      const entries = addState.entries;
      if (!entries) return;
      status.textContent = entries.length ? '' : 'No entries found.';
      results.replaceChildren(...entries.map(entryRow));
    }

    const later = () => {
      clearTimeout(timer);
      timer = setTimeout(run, 400);
    };
    search.addEventListener('input', (e) => {
      if (!e.isComposing) later();
    });
    search.addEventListener('compositionend', later);
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      run();
    });
    v.cleanups.push(() => clearTimeout(timer));

    render();
  }

  function entryRow(entry) {
    const panel = h('div', { class: 'entry-panel', hidden: true });
    const toggle = h(
      'button',
      { type: 'button', class: 'entry', 'aria-expanded': 'false' },
      h('span', { class: 'glyph', lang: 'ja' }, rubyNodes(entry.ruby, entry.word, entry.reading)),
      h(
        'span',
        { class: 'summary' },
        h(
          'span',
          null,
          (entry.senses || [])
            .slice(0, 2)
            .map((s) => (s.gloss || []).join(', '))
            .join('; '),
        ),
        h('span', { class: 'muted small' }, [entry.common ? 'common' : null, entry.item_id ? 'already added' : null].filter(Boolean).join(' · ')),
      ),
    );
    toggle.addEventListener('click', () => {
      panel.hidden = !panel.hidden;
      toggle.setAttribute('aria-expanded', String(!panel.hidden));
      if (!panel.hidden && !panel.firstChild) fillEntry(panel, entry);
    });
    return h('li', null, toggle, panel);
  }

  function fillEntry(panel, entry) {
    const choice = (label, name, values, preferred) => {
      const all = values && values.length ? values : [preferred];
      const chosen = all.includes(preferred) ? preferred : all[0];
      if (all.length === 1) return { node: null, value: () => chosen };
      const radios = all.map((value) => h('input', { type: 'radio', name: `${name}-${entry.seq}`, value, checked: value === chosen }));
      return {
        node: h(
          'fieldset',
          null,
          h('legend', null, label),
          all.map((value, i) => h('label', { class: 'choice' }, radios[i], h('span', { lang: 'ja' }, value))),
        ),
        value: () => radios.find((r) => r.checked).value,
      };
    };
    const word = choice('Written form', 'form', entry.forms, entry.word);
    const reading = choice('Reading', 'reading', entry.readings, entry.reading);
    const context = h('textarea', { rows: '2', lang: 'ja', id: `context-${entry.seq}` });
    const button = h('button', { type: 'button', class: 'primary' }, 'Add to my items');
    const status = h('p', { class: 'muted small', role: 'status' });
    const after = h('div');
    const senses = h(
      'ol',
      { class: 'senses' },
      (entry.senses || []).map((s) =>
        h(
          'li',
          null,
          (s.gloss || []).join('; '),
          h('span', { class: 'muted small' }, ` ${[...(s.pos || []), ...(s.misc || [])].join(', ')}`),
        ),
      ),
    );

    button.addEventListener('click', async () => {
      button.disabled = true;
      status.textContent = 'Adding…';
      let reply;
      try {
        reply = await api('POST', '/api/add', {
          seq: entry.seq,
          word: word.value(),
          reading: reading.value(),
          context: context.value.trim(),
        });
      } catch (error) {
        status.textContent = error.message;
        button.disabled = false;
        return;
      }
      button.disabled = false;
      entry.item_id = reply.item.id;
      status.replaceChildren(
        reply.created ? 'Added. ' : 'Already in your items. ',
        h('a', { href: `#/items/${reply.item.id}` }, 'Open it'),
      );
      after.replaceChildren(...kanjiOffer(entry, reply.kanji || []));
    });

    panel.append(
      senses,
      ...[word.node, reading.node].filter(Boolean),
      h('div', { class: 'field' }, h('label', { for: `context-${entry.seq}` }, 'Example sentence (optional)'), context),
      button,
      status,
      after,
    );
    if (entry.item_id) {
      status.replaceChildren('Already in your items. ', h('a', { href: `#/items/${entry.item_id}` }, 'Open it'));
    }
  }

  function kanjiOffer(entry, kanji) {
    if (!kanji.length) return [];
    const boxes = kanji.map((k) => h('input', { type: 'checkbox', value: k.characters, checked: !k.have }));
    const parts = h('input', { type: 'checkbox', checked: true });
    const button = h('button', { type: 'button' }, 'Add selected kanji');
    const status = h('p', { class: 'muted small', role: 'status' });
    const selected = () => boxes.filter((b) => b.checked).map((b) => b.value);
    const refresh = () => (button.disabled = !selected().length);
    boxes.forEach((b) => b.addEventListener('change', refresh));
    refresh();

    button.addEventListener('click', async () => {
      button.disabled = true;
      status.textContent = 'Adding…';
      try {
        const reply = await api('POST', '/api/add-kanji', { kanji: selected(), components: parts.checked });
        status.textContent = `Added ${reply.created} to lessons, ${reply.existing} already there.`;
      } catch (error) {
        status.textContent = error.message;
      }
      refresh();
    });

    return [
      h(
        'fieldset',
        null,
        h('legend', null, 'Its kanji'),
        kanji.map((k, i) =>
          h(
            'label',
            { class: 'choice' },
            boxes[i],
            h(
              'span',
              null,
              h('b', { lang: 'ja' }, k.characters),
              ` ${enList((k.meanings || []).slice(0, 3))}`,
              k.have ? h('span', { class: 'muted small' }, ' (you have it)') : null,
              (k.components || []).length
                ? h(
                    'span',
                    { class: 'muted small block' },
                    'Components: ',
                    h('span', { lang: 'ja' }, k.components.map((c) => (c.have ? `${c.characters} ✓` : c.characters)).join('  ')),
                  )
                : null,
            ),
          ),
        ),
        h('label', { class: 'choice' }, parts, h('span', null, 'Also add components')),
      ),
      button,
      status,
    ];
  }

  // ------------------------------------------------------------------ settings

  // Only in the Mac and iPhone apps, which set window.kanjiSync.
  function syncPanel(v) {
    const native = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.native;
    if (!native) return '';
    const phone = matchMedia('(pointer: coarse)').matches;
    const status = h('p', { role: 'status' }, window.kanjiSync || '');
    const update = () => (status.textContent = window.kanjiSync || '');
    window.addEventListener('kanji-sync-status', update);
    v.cleanups.push(() => window.removeEventListener('kanji-sync-status', update));
    return h(
      'section',
      null,
      h('h2', null, 'Sync'),
      status,
      h(
        'div',
        { class: 'row' },
        phone ? h('button', { type: 'button', onclick: () => native.postMessage('sync') }, 'Sync now') : null,
        h('button', { type: 'button', onclick: () => native.postMessage('pair') }, phone ? 'Pair with a Mac' : 'Pair an iPhone'),
      ),
    );
  }

  // Reads the user's own progress from their account; the token is not saved.
  function wanikaniPanel(v) {
    const token = h('input', { id: 'wk-token', type: 'password', autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false', required: true });
    const start = h('button', { type: 'submit', class: 'primary' }, 'Import');
    const status = h('p', { role: 'status' });
    let timer = 0;
    v.cleanups.push(() => clearTimeout(timer));

    function show(state) {
      start.disabled = state.running;
      status.classList.toggle('error', Boolean(state.error));
      if (state.running) {
        status.textContent = `Reading ${state.step || 'your account'}… This takes a minute or two.`;
        timer = setTimeout(check, 1000);
      } else if (state.error) {
        status.textContent = state.error;
      } else if (state.done) {
        const { level, items, kept, due } = state.done;
        const parts = [`Imported ${items} items${level ? ` from level ${level}` : ''}.`, `${due} reviews are due now.`];
        if (kept) parts.push(`${kept} kept the progress you made here.`);
        status.textContent = parts.join(' ');
      }
    }
    async function check() {
      try {
        const state = await api('GET', '/api/import-wanikani');
        if (v.alive) show(state);
      } catch (error) {
        if (v.alive) show({ running: false, error: error.message });
      }
    }

    const form = h(
      'form',
      null,
      h('div', { class: 'field' }, h('label', { for: 'wk-token' }, 'WaniKani API token'), token),
      h('div', { class: 'row' }, start),
      status,
    );
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      if (start.disabled) return;
      start.disabled = true;
      try {
        await api('POST', '/api/import-wanikani', { token: token.value.trim() });
        token.value = '';
        if (v.alive) show({ running: true });
      } catch (error) {
        if (v.alive) show({ running: false, error: error.message });
      }
    });
    check();
    return h(
      'section',
      null,
      h('h2', null, 'Import from WaniKani'),
      h('p', { class: 'muted' }, 'Brings over the stage and next review time of every item, with your own notes and synonyms. Importing again is safe: anything you have reviewed here keeps its progress.'),
      h(
        'p',
        { class: 'muted' },
        'Make a token on ',
        h('a', { href: 'https://www.wanikani.com/settings/personal_access_tokens', target: '_blank', rel: 'noopener noreferrer' }, 'WaniKani’s API tokens page'),
        ' with every permission box empty. It is sent only to WaniKani and never saved.',
      ),
      form,
    );
  }

  function settingsScreen(v) {
    loadInto(
      v,
      () => api('GET', '/api/settings'),
      (settings) => {
        const number = (id, value, min, max) =>
          h('input', { id, type: 'number', inputmode: 'numeric', min, max, step: '1', required: true, value: String(value) });
        const batch = number('batch', settings.lesson_batch, '1', '50');
        const limit = number('limit', settings.daily_lesson_limit, '0', '1000');
        const reviews = number('reviews', settings.daily_review_limit, '0', '1000');
        const size = number('size', settings.session_size, '0', '1000');
        const goal = number('goal', settings.daily_goal, '10', '5000');
        const sound = h('input', { type: 'checkbox', checked: autoplay.get(), onchange: () => autoplay.set(sound.checked) });
        const status = h('span', { class: 'muted small', role: 'status' });
        const save = h('button', { type: 'submit', class: 'primary' }, 'Save');
        const form = h(
          'form',
          null,
          h('div', { class: 'field' }, h('label', { for: 'batch' }, 'Lessons per batch (1 to 50)'), batch),
          h('div', { class: 'field' }, h('label', { for: 'limit' }, 'Daily lesson goal (0 means none)'), limit),
          h('div', { class: 'field' }, h('label', { for: 'reviews' }, 'Reviews per day (0 means no limit)'), reviews),
          h('div', { class: 'field' }, h('label', { for: 'size' }, 'Reviews per round (0 means all that are due)'), size),
          h('div', { class: 'field' }, h('label', { for: 'goal' }, 'Daily goal in XP (a clean review is 10)'), goal),
          canSpeak ? h('label', { class: 'choice' }, sound, h('span', null, 'Say words aloud after reading answers (this device, saved at once)')) : null,
          h('div', { class: 'row' }, save, status),
        );
        form.addEventListener('submit', async (e) => {
          e.preventDefault();
          if (save.disabled) return;
          save.disabled = true;
          status.textContent = 'Saving…';
          try {
            const saved = await api('PUT', '/api/settings', {
              lesson_batch: Number(batch.value),
              daily_lesson_limit: Number(limit.value),
              daily_review_limit: Number(reviews.value),
              session_size: Number(size.value),
              daily_goal: Number(goal.value),
            });
            batch.value = saved.lesson_batch;
            limit.value = saved.daily_lesson_limit;
            reviews.value = saved.daily_review_limit;
            size.value = saved.session_size;
            goal.value = saved.daily_goal;
            status.textContent = 'Saved.';
          } catch (error) {
            status.textContent = error.message;
          }
          save.disabled = false;
        });
        // The browser's own validation reports out-of-range numbers.
        v.root.append(h('h1', null, 'Settings'), form, wanikaniPanel(v), syncPanel(v));
      },
    );
  }

  // --------------------------------------------------------------------- start

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      // Enter that only confirms an IME conversion must not submit anything.
      // Safari reports it after compositionend, with keyCode 229.
      if (e.isComposing || e.keyCode === 229 || e.repeat) {
        if (!e.target.matches('textarea')) e.preventDefault();
        return;
      }
    }
    if (view && view.onKey) view.onKey(e);
  });
  window.addEventListener('beforeunload', (e) => {
    if (jobs.size || (view && view.dirty && view.dirty())) {
      e.preventDefault();
      e.returnValue = '';
    }
  });
  window.addEventListener('hashchange', route);
  // The other device sent something new. Never pull a screen away from someone
  // who is in a round or typing.
  window.addEventListener('kanji-synced', () => {
    const typing = document.activeElement && document.activeElement.matches('input, textarea, select');
    if (typing || document.body.classList.contains('in-session') || jobs.size || (view && view.dirty && view.dirty())) return;
    const at = window.scrollY;
    route();
    setTimeout(() => window.scrollTo(0, at), 150);
  });
  route();
})();
