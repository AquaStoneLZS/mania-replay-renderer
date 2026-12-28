import assert from 'node:assert/strict';
import test from 'node:test';
import { quickChoices, replaceTop } from '../../src/js/features/skins/quick.js';

test('quick switching replaces only the top layer and never edits the applied array', () => {
  const current = Object.freeze(['top', 'middle', 'base']);
  assert.deepEqual(replaceTop(current, 'new'), ['new', 'middle', 'base']);
  assert.deepEqual(replaceTop([], 'new'), ['new']);
  assert.deepEqual(replaceTop(['single'], null), []);
});

test('a stable folder resolving to a lower lazer layer is promoted without a duplicate', () => {
  const stack = ['lazer:top', 'lazer:second', 'import:existing', 'lazer:base'];
  assert.deepEqual(replaceTop(stack, 'import:existing'), ['import:existing', 'lazer:second', 'lazer:base']);
});

test('quick choices filter by display name, hide enabled layers and skip stale history', () => {
  const entries = [
    { id: 'a', name: 'Blue' }, { id: 'b', name: 'Blue 2' }, { id: 'c', name: 'Deep blue' },
    { id: 'd', name: 'Orange' }, { id: 'e', name: 'Blue 3' }, { id: 'f', name: 'Blue 4' },
  ];
  const found = quickChoices(entries, ['a', 'b'], ['missing', 'f', 'a', 'c', 'b'], '   BlUe ');
  assert.deepEqual(found.recent, [entries[5], entries[2]]);
  assert.deepEqual(found.others, [entries[4]]);
  assert.deepEqual(quickChoices(entries, [], [], 'none'), { recent: [], others: [] });
});
