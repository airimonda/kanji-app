// Writes every drawn scene as an animated SVG that needs nothing else, with a
// metadata.jsonl beside them. The player is the one in static/app.js (`scene`).
//   node export/export_scenes.mjs DATABASE OUT
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import { createRequire } from 'node:module';

const Art = createRequire(import.meta.url)('../static/art.js');
const [, , database, out] = process.argv;
const query = `SELECT c.kanji, c.looks, c.data, s.mnemonic FROM scene c JOIN study_text s
  ON s.characters = c.kanji AND s.kind IN ('kanji', 'vocab') AND instr(s.mnemonic, c.looks) > 0
  GROUP BY c.kanji ORDER BY length(c.kanji) > 1, c.kanji`;
const rows = JSON.parse(execFileSync('sqlite3', ['-readonly', '-json', database, query], { maxBuffer: 1e9 }));

// What a word shows for each piece, as `pieces` in src/scene.rs.
function pieces(word, n) {
  const list = [];
  let run = false;
  for (const c of word) {
    const joins = /[ァ-ヺー0-9０-９]/.test(c);
    if (c === '々') list.push(list.at(-1));
    else if (joins && run) list[list.length - 1] += c;
    else if (joins || /\p{Script=Han}/u.test(c)) list.push(c);
    run = joins;
  }
  return list.length === n ? list : null;
}

function read(row) {
  const lines = row.mnemonic.split('\n');
  const word = [...row.kanji].length > 1;
  const single = lines[0].startsWith('**');
  const meaning = word ? lines[0].split(' = **')[1].replace(/\*\*$/, '') : lines.find((x) => x.startsWith('**')).match(/= \*\*(.+)\*\*$/)[1];
  const parts = single ? [[meaning, row.kanji]] : lines[0].split(' = **')[0].split(' + ').map((x) => x.match(/^(.+) \((.+)\)$/).slice(1));
  const shapes = (word && pieces(row.kanji, parts.length)) || parts.map((p) => p[1]);
  return { text: row.kanji, meaning, sentence: row.looks, single, parts: parts.map((p, i) => ({ name: p[0], shape: shapes[i] })), scene: JSON.parse(row.data) };
}

const esc = (s) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
const place = (p, art = Art.art(p.art)) => `<g transform="translate(${p.x} ${p.y}) rotate(${p.turn || 0}) scale(${p.size / 100}) translate(-50 -50)">${art}</g>`;
const all = new Map(rows.map((r) => [r.kanji, read(r)]));
const card = ({ parts, scene: s }) => `<rect x="2" y="17" width="96" height="66" rx="8" fill="#1c1a47"/><g transform="translate(6 23.6) scale(.44)">${s.back || ''}${s.put.map((p, i) => place(p, Art.art(parts[i].shape, parts[i].name))).join('')}${(s.more || []).map((p) => place(p)).join('')}${s.front || ''}</g>`;

function draw({ text, meaning, single, parts, scene: s }) {
  const n = parts.length;
  const step = Math.min(0.4, 1 / n);
  const width = 200 / n;
  const tile = Math.min(46, width - 6);
  const size = Math.min(41, 160 / [...text].length);
  const wide = size * [...text].length + 15;
  const own = parts.map((p) => (!Art.art(p.shape, p.name) && p.shape !== text && all.get(p.shape)) || null);
  const plain = (shape) => `<text x="50" y="${50 + 29 / Math.sqrt([...shape].length)}" font-size="${80 / [...shape].length}" text-anchor="middle" fill="#c9b8ff">${esc(shape)}</text>`;
  const art = parts.map((p, i) => Art.art(p.shape, p.name) || (own[i] ? card(own[i]) : p.shape === text ? '' : plain(p.shape)));
  const at = (x) => `${+(x - (art.some(Boolean) ? 0 : 1)).toFixed(3)}s`;
  const label = (name) => {
    const cut = name.indexOf(' ', name.length / 2 - 2);
    const lines = name.length * 6 > width && cut > 0 ? [name.slice(0, cut), name.slice(cut + 1)] : [name];
    const size = Math.min(11, (width - 4) / (0.58 * Math.max(...lines.map((x) => x.length))));
    return lines.map((x, i) => `<text y="${163 + i * 12}" font-size="${size.toFixed(2)}" text-anchor="middle" fill="#fff3d2">${esc(x)}</text>`).join('');
  };
  const glyph = (size, shape, x = 0) => `<text x="${x}" y="${31 + size * 0.36}" font-size="${size}" text-anchor="middle" fill="#1c1a47">${esc(shape)}</text>`;
  const g = (name, inner, style = '') => `<g class="${name}"${style && ` style="${style}"`}>${inner}</g>`;
  const down = (inner) => `<g transform="translate(0 62)">${inner}</g>`;
  const moved = parts.map((_, i) => {
    const p = s.put[i];
    const to = own[i] ? 0 : p.size;
    const from = Math.min(own[i] ? 94 : 56, width - 6) / 100;
    return g('move', g('pop', `<g transform="translate(-50 -50)">${art[i]}</g>`, `--d:${i * step}s`), `--x0:${width * (i + 0.5)}px;--s0:${from};--x1:${p.x}px;--y1:${p.y + 62}px;--s1:${to / 100};--a1:${p.turn || 0}deg`);
  });
  const tiles = parts.map((p, i) => g('tile', g('pop', `<rect x="${-tile / 2}" y="${31 - tile / 2}" width="${tile}" height="${tile}" rx="${tile / 6}" fill="#fff3d2"/>${glyph(Math.min(tile * 0.72, (tile * 0.9) / [...p.shape].length), p.shape)}`, `--d:${i * step}s`), `--x0:${width * (i + 0.5)}px`));
  const names = n > 1 ? parts.map((p, i) => g('name', g('pop', label(p.name), `--d:${i * step}s`), `--x0:${width * (i + 0.5)}px`)) : [];
  const said = single ? `${text} = ` : parts.map((p) => `${p.name} ${p.shape}`).join(' + ') + ' = ';
  const long = [...(said + meaning)].reduce((a, c) => a + (c > '\u2e80' ? 1 : 0.56), 0);
  const line = `<text x="100" y="199" font-size="${Math.min(11, 190 / long).toFixed(2)}" text-anchor="middle" fill="#fff3d2">${esc(said)}<tspan class="mean" fill="#ffd566" font-weight="700">${esc(meaning)}</tspan></text>`;
  const css = `text{font-family:"Hiragino Maru Gothic ProN","Hiragino Sans","Noto Sans JP","Yu Gothic",sans-serif;font-weight:600}
.pop{animation:pop .3s var(--d) cubic-bezier(.3,1.6,.6,1) backwards}
.move{transform:translate(var(--x1),var(--y1)) rotate(var(--a1)) scale(var(--s1));animation:move .4s ${at(1.35)} ease-in-out backwards}
.tile{opacity:0;transform:translate(100px,0);animation:tile .3s ${at(1.35)} ease-in both}
.whole{transform-origin:100px 31px;animation:pop .3s ${at(1.62)} cubic-bezier(.3,1.6,.6,1) backwards}
.late{animation:fade .25s ${at(1.6)} backwards}
.last{transform-origin:100px 122px;animation:pop .35s ${at(1.95)} cubic-bezier(.3,1.5,.6,1) backwards}
.mean{animation:fade .2s ${at(2.2)} backwards}
.name{opacity:0;transform:translate(var(--x0),0);animation:name .15s ${at(1.35)} both}
@keyframes name{from{opacity:1}to{opacity:0}}
@keyframes pop{from{opacity:0;transform:scale(.2)}}
@keyframes fade{from{opacity:0}}
@keyframes move{from{transform:translate(var(--x0),122px) rotate(0deg) scale(var(--s0))}}
@keyframes tile{from{opacity:1;transform:translate(var(--x0),0)}99%{opacity:1}to{opacity:0;transform:translate(100px,0)}}`;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 208"><title>${esc(`${text}: ${meaning}`)}</title><style>${css}</style><rect width="200" height="208" rx="10" fill="#2a2259"/>${g('late', down(s.back || ''))}${moved.join('')}${g('last', down((s.more || []).map((p) => place(p)).join('') + (s.front || '')))}${tiles.join('')}${names.join('')}${g('whole', `<rect x="${100 - wide / 2}" y="3" width="${wide}" height="56" rx="9" fill="#fff3d2"/>${glyph(size, text, 100)}`)}${line}</svg>\n`;
}

fs.mkdirSync(`${out}/svg`, { recursive: true });
fs.mkdirSync(`${out}/parts`, { recursive: true });
const name = (s) => [...s].map((c) => c.codePointAt(0).toString(16)).join('-');
const lines = [...all.values()].map((x) => {
  const id = name(x.text);
  fs.writeFileSync(`${out}/svg/${id}.svg`, draw(x));
  return JSON.stringify({ file_name: `gif/${id}.gif`, svg: `svg/${id}.svg`, text: x.text, kind: [...x.text].length > 1 ? 'word' : 'kanji', meaning: x.meaning, sentence: x.sentence, parts: x.single ? [] : x.parts, scene: JSON.stringify(x.scene) });
});
fs.writeFileSync(`${out}/metadata.jsonl`, lines.join('\n') + '\n');
for (const shape of Art.shapes) fs.writeFileSync(`${out}/parts/${name(shape)}.svg`, `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><title>${esc(shape)}</title>${Art.art(shape)}</svg>\n`);
console.log(`${lines.length} scenes, ${Art.shapes.length} parts`);
