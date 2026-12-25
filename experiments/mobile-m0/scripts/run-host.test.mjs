import { test } from 'node:test';
import assert from 'node:assert/strict';
import { startHost } from './run-host.mjs';

test('the host clock follows the wall clock', async () => {
  const host = await startHost({ port: 0 });
  try {
    await new Promise(r => setTimeout(r, 4000));
    const { now } = await (await fetch(`${host.control}/debug/clock`)).json();
    assert.ok(Math.abs(now - Date.now() / 1000) <= 2, 'the test host froze its clock');
  } finally { await host.stop(); }
});
test('the control listener stays on loopback', async () => {
  const host = await startHost({ port: 0 });
  try { assert.match(host.control, /^http:\/\/127\.0\.0\.1:/); } finally { await host.stop(); }
});
