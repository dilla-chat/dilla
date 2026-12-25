import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { followWallClock, startHost } from './run-host.mjs';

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

const wait = ms => new Promise(r => setTimeout(r, ms));
const answers = url => fetch(url, { signal: AbortSignal.timeout(1000) }).then(() => true, () => false);
async function goneWithin(url, ms) {
  for (const end = Date.now() + ms; Date.now() < end; await wait(200)) if (!(await answers(url))) return true;
  return false;
}
// The runner as a command, up and with its JSON line read.
async function command(...args) {
  const child = spawn(process.execPath, [fileURLToPath(new URL('./run-host.mjs', import.meta.url)), '--port', '0', ...args],
    { stdio: ['ignore', 'pipe', 'inherit'] });
  const [line] = await once(child.stdout, 'data');
  return { child, host: JSON.parse(line) };
}

for (const signal of ['SIGTERM', 'SIGHUP', 'SIGKILL']) {
  test(`the host does not outlive a runner that got ${signal}`, async () => {
    const { child, host } = await command();
    const exit = once(child, 'exit');
    child.kill(signal);
    const [code] = await exit;
    if (signal !== 'SIGKILL') assert.equal(code, 0);
    assert.ok(await goneWithin(`${host.control}/debug/clock`, 20_000));
  });
}
test('a signal while the host starts ends both at once', async () => {
  const data = mkdtempSync(join(process.env.M0_OUT, 'state', 'test-'));
  try {
    const child = spawn(process.execPath, [fileURLToPath(new URL('./run-host.mjs', import.meta.url)), '--port', '0', '--sfu', '--data', data],
      { stdio: ['ignore', 'pipe', 'inherit'] });
    let printed = '';
    child.stdout.on('data', part => { printed += part; });
    const closed = once(child, 'close');
    while (!existsSync(join(data, 'web', 'dilla-manifest.json'))) await wait(10); // written just before the host is started
    child.kill('SIGTERM');
    assert.equal((await closed)[0], 0);
    assert.equal(printed, '', 'the runner waited until the host was up');
    assert.ok(!existsSync(join(data, 'host.pid')), 'the host was not seen to end');
  } finally { rmSync(data, { recursive: true, force: true }); }
});
test('a taken port is refused by name', async () => {
  const host = await startHost({ port: 0 });
  try {
    await assert.rejects(startHost({ port: Number(new URL(host.public).port) }), /port \d+ .*taken/);
  } finally { await host.stop(); }
});
test('a data folder is one host\'s, under state', async () => {
  await assert.rejects(startHost({ port: 0, data: '/nowhere/m0' }), /state/);
  const data = mkdtempSync(join(process.env.M0_OUT, 'state', 'test-'));
  try {
    const host = await startHost({ port: 0, data });
    try { await assert.rejects(startHost({ port: 0, data }), /in use/); } finally { await host.stop(); }
    await (await startHost({ port: 0, data })).stop();
  } finally { rmSync(data, { recursive: true, force: true }); }
});
test('a step whose answer was lost is not made twice', async () => {
  const wall = () => Math.floor(Date.now() / 1000);
  let now = wall() - 100;
  let posts = 0;
  const server = createServer((request, response) => {
    if (request.method === 'GET') return response.end(JSON.stringify({ now }));
    let body = '';
    request.on('data', part => { body += part; });
    request.on('end', () => {
      now += JSON.parse(body).seconds;
      posts++;
      if (posts === 2) request.socket.destroy(); else response.writeHead(204).end();
    });
  });
  await new Promise(done => server.listen(0, '127.0.0.1', done));
  const unfollow = await followWallClock(`http://127.0.0.1:${server.address().port}`, () => assert.fail('the clock was given up'));
  await wait(4000);
  unfollow();
  server.closeAllConnections();
  server.close();
  assert.ok(posts > 2);
  assert.ok(now <= wall() && now >= wall() - 2, `${now - wall()} s from the wall clock`);
});
