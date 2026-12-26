// Run with: node --test tests/stars.test.mjs
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
(0, eval)(read('../static/stars.js'));
const { names, lay } = globalThis.Stars;

test('every level has its drawing, in the same order', () => {
  const table = read('../src/course.rs').match(/const FIGURES[\s\S]*?\n\];/)[0];
  const course = [...table.matchAll(/^ {4}\("(\w+)", "(.+)"\),$/gm)];
  assert.deepEqual(course.map((m) => m[1]), names);
  assert.equal(new Set(course.map((m) => m[2])).size, 72);
});

test('a figure has one star per kanji, far enough apart to tap', () => {
  for (const name of names) {
    for (let count = 25; count <= 31; count++) {
      const { points, lines } = lay(name, count);
      assert.equal(points.length, count, name);
      assert.ok(lines.flat().every((i) => i < count), name);
      for (const [i, [x, y]] of points.entries()) {
        assert.ok(x >= 0 && x <= 100 && y >= 0 && y <= 100, name);
        for (const [a, b] of points.slice(0, i)) {
          const gap = Math.hypot(x - a, y - b);
          assert.ok(gap >= 4, `${name} with ${count}: ${gap} between ${a},${b} and ${x},${y}`);
        }
      }
    }
  }
});

test('a very small level still draws', () => {
  assert.equal(lay('Cat', 1).points.length, 1);
  assert.equal(lay('Cat', 1).lines.length, 0);
});
