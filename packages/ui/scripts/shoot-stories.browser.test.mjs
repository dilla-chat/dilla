// Runs the real shooter, so it needs Playwright Chromium: `npm run test:shoot-browser` (the ui job, after
// `playwright install`). `npm test` stays browser-free.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fsp from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import net from 'node:net';
import { THEMES, outFile, shoot } from './shoot-stories.mjs';

// Chromium cancels every in-flight request, loopback included, with ERR_NETWORK_CHANGED when the host's
// network changes, and never retries a story's chunk or CSS: the story stays empty until the 60 s timeout.
// The shooter therefore must not fetch the catalog over a socket at all.
test('the catalog reaches the browser without a socket, so a network change cannot cancel a story load', async () => {
  const temp = await fsp.mkdtemp(path.join(os.tmpdir(), 'dilla-shoot-root-'));
  const connections = [];
  const listener = net.createServer(socket => { connections.push(1); socket.destroy(); });
  try {
    const root = path.join(temp, 'storybook-static');
    await fsp.mkdir(path.join(root, 'assets'), { recursive: true });
    await fsp.writeFile(path.join(root, 'index.json'), JSON.stringify({ v: 5, entries: { 'x-y--z': { type: 'story', id: 'x-y--z', title: 'X/Y', name: 'Z' } } }));
    await fsp.writeFile(path.join(root, 'assets', 'story.js'), "document.getElementById('storybook-root').append(document.createElement('div'));\n");
    await fsp.writeFile(path.join(root, 'iframe.html'), `<!doctype html><html><body><div id="storybook-root"></div><script type="module">
globalThis.__STORYBOOK_PREVIEW__ = { storyStoreValue: { loadStory: async () => ({ parameters: {} }) } };
// Storybook's channel, which the shooter listens on for the end of the story's play function.
const handlers = {};
globalThis.__STORYBOOK_ADDONS_CHANNEL__ = { on: (event, handler) => { (handlers[event] ??= []).push(handler); } };
import('./assets/story.js').then(() => { for (const h of handlers.storyFinished ?? []) h({ status: 'success' }); });
</script></body></html>`);
    // Something else owns the port: a socket-bound shooter cannot even start, and one that dials it is counted.
    await new Promise(resolve => listener.listen(0, '127.0.0.1', resolve));
    const port = listener.address().port;
    const outDir = path.join(temp, 'out');
    const result = await shoot({ port, outDir, prefixes: ['x-'], root, viewport: { width: 360, height: 740 } });
    assert.deepEqual(result, { written: THEMES.length, consoleErrors: [], unmatched: [], skipped: [] });
    assert.deepEqual(connections, []);
    await fsp.access(outFile(outDir, 'x-y--z', THEMES[0]));
  } finally {
    await new Promise(resolve => listener.close(() => resolve()));
    await fsp.rm(temp, { recursive: true, force: true });
  }
});

// The shot waits for the story's play function and reports its failure, even when the page would close at once.
test('a story whose play function throws is reported, not shot before it ends', async () => {
  const temp = await fsp.mkdtemp(path.join(os.tmpdir(), 'dilla-shoot-play-'));
  try {
    const root = path.join(temp, 'storybook-static');
    await fsp.mkdir(path.join(root, 'assets'), { recursive: true });
    await fsp.writeFile(path.join(root, 'index.json'), JSON.stringify({ v: 5, entries: { 'x-y--z': { type: 'story', id: 'x-y--z', title: 'X/Y', name: 'Z' } } }));
    await fsp.writeFile(path.join(root, 'assets', 'story.js'), "document.getElementById('storybook-root').append(document.createElement('div'));\n");
    await fsp.writeFile(path.join(root, 'iframe.html'), `<!doctype html><html><body><div id="storybook-root"></div><script type="module">
globalThis.__STORYBOOK_PREVIEW__ = { storyStoreValue: { loadStory: async () => ({ parameters: {} }) } };
const handlers = {};
globalThis.__STORYBOOK_ADDONS_CHANNEL__ = { on: (event, handler) => { (handlers[event] ??= []).push(handler); } };
import('./assets/story.js').then(() => { for (const h of handlers.playFunctionThrewException ?? []) h({ message: 'wrong width' }); });
</script></body></html>`);
    const result = await shoot({ port: 6999, outDir: path.join(temp, 'out'), prefixes: ['x-'], root, viewport: { width: 360, height: 740 } });
    assert.deepEqual(result.consoleErrors, THEMES.map(theme => `x-y--z ${theme}: playFunctionThrewException: wrong width`));
  } finally {
    await fsp.rm(temp, { recursive: true, force: true });
  }
});
