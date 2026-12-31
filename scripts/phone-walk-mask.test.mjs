import assert from 'node:assert/strict';
import { test } from 'node:test';
import { forms, mask } from './phone-walk-mask.mjs';

const key = 'G2QQ-G698-QDRN-6R18-35ER-11Z3-6HW3-AWSR-RH73-VJP4-C57G-K2M8-77QA';
const tree = [
  "       | Text = '[Add this device]'",
  "       | ContentDescription = '[Recovery key · 52 of 52 characters]'",
  `       | EditableText = '${key.toLowerCase().replaceAll('-', ' ')}'`,
  `       | InputText = '${key.replaceAll('-', '')}'`,
  "       |  |-Node #191 at (l=111.0, t=1069.0, r=222.0, b=1132.0)px",
  "       |    Text = '[G2QQ]'",
  "       |    Text = '[C57G]'",
  "       | Text = '[hunter2-but-longer]'",
  "       | Text = '[The connection dropped. Check it and try again.]'",
].join('\n');

test('a failed walk prints no secret: not the key in a field however it was typed, not a group of it, not the password', () => {
  const out = mask(tree, ['hunter2-but-longer', '123456', key]);
  for (const part of [key, 'G2QQ', 'C57G', 'g2qq', 'hunter2']) assert.ok(!out.toLowerCase().includes(part.toLowerCase()), `${part} in\n${out}`);
  assert.match(out, /EditableText = •/);
  assert.match(out, /InputText = •/);
  // What says where the walk stood stays.
  assert.match(out, /Add this device/);
  assert.match(out, /The connection dropped/);
});

test('the groups of a key are the page\'s, four letters and digits at a time, also of a key given without its dashes', () => {
  const out = mask(tree, [key.replaceAll('-', '')]);
  for (const part of ['G2QQ', 'C57G']) assert.ok(!out.includes(part), `${part} in\n${out}`);
  assert.ok(forms([key]).includes('K2M8'));
  assert.ok(forms(['ab']).length === 0, 'nothing shorter than three is a secret: it would take letters out of every word');
});
