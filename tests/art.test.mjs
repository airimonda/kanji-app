import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';

const { art, shapes } = createRequire(import.meta.url)('../static/art.js');

test('every drawing is made of closed plain shapes', () => {
  for (const shape of shapes) {
    const svg = art(shape);
    assert.ok(svg, shape);
    assert.doesNotMatch(svg, /undefined|NaN|<(?!\/?(g|path|circle|ellipse|rect)[ >])/, shape);
    assert.equal((svg.match(/<g /g) || []).length, (svg.match(/<\/g>/g) || []).length, shape);
  }
});

test('a shape with another name shows another picture', () => {
  for (const [shape, name] of [['乙', 'the latter'], ['ヨ', 'snout'], ['阝', 'village'], ['尸', 'remains'], ['艮', 'stopping'], ['爿', 'left-side kata']]) {
    assert.ok(art(shape, name), name);
    assert.notEqual(art(shape, name), art(shape), name);
  }
});

test('variants use the drawing of the same part, others have none', () => {
  assert.equal(art('灬'), art('火'));
  assert.equal(art('Q'), '');
});
