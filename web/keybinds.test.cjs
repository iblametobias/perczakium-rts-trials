const test = require('node:test');
const assert = require('node:assert/strict');
const { KeyMatcher } = require('./keybinds.js');
const bindings = require('../keybinds.json');

test('sequence, mismatch, ordinary click and modifier chord', () => {
  const keys = new KeyMatcher(bindings);
  assert.equal(keys.press(['A']), null);
  assert.equal(keys.press(['RMB']), 'attack_move');
  assert.equal(keys.press(['RMB']), 'order');
  keys.press(['A']);
  assert.equal(keys.press(['LMB']), 'select');
  assert.equal(keys.press(['RMB']), 'order');
  keys.press(['A']);
  assert.equal(keys.press(['RMB', 'shift']), 'attack_move_queue');
  assert.equal(keys.press(['1', 'ctrl']), 'bind_group_1');
});

test('direct action and prefix both match, mismatch starts new prefix', () => {
  const keys = new KeyMatcher({one:[['A']], two:[['A'],['B']], three:[['C'],['D']]});
  assert.equal(keys.press(['A']), 'one');
  assert.equal(keys.pending, 'A');
  assert.equal(keys.press(['C']), null);
  assert.equal(keys.press(['D']), 'three');
  assert.equal(keys.pending, null);
});

test('most specific chord containing the pressed key', () => {
  const keys = new KeyMatcher({one:[['B']], chord:[['A','B']], modified:[['CTRL','B']]});
  assert.deepEqual(keys.eventChord('B', new Set(['A','B']), []), ['A','B']);
  assert.deepEqual(keys.eventChord('B', new Set(['B','C']), []), ['B']);
  assert.deepEqual(keys.eventChord('B', new Set(['A','B']), ['CTRL']), ['B','CTRL']);
});
