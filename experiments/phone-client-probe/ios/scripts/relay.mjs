// Stands between the phone and the test host, and cuts or stalls the connections on command.
// Usage: relay.mjs <listen address> <port> <host's port on 127.0.0.1>. One command a line on stdin: cut, stall, on, count.
// stdout: `ready`, and for each `count` one line of JSON: how many connections are open, and when the last one closed.
import { connect, createServer } from 'node:net';
import { createInterface } from 'node:readline';

const [address, port, to] = [process.argv[2], Number(process.argv[3]), Number(process.argv[4])];
const open = new Set();
let mode = 'on', lastClosed = 0;
const server = createServer(phone => {
  if (mode === 'cut') return phone.destroy();
  const host = connect(to, '127.0.0.1');
  const pair = { phone, host };
  open.add(pair);
  for (const [from, into] of [[phone, host], [host, phone]]) {
    from.on('data', data => { if (!into.write(data)) { from.pause(); into.once('drain', () => mode !== 'stall' && from.resume()); } });
    from.on('end', () => into.end());
    from.on('error', () => into.destroy());
    from.on('close', () => { into.destroy(); if (open.delete(pair)) lastClosed = Date.now(); });
  }
  if (mode === 'stall') { phone.pause(); host.pause(); }
});
server.listen(port, address, () => console.log('ready'));
createInterface({ input: process.stdin }).on('line', line => {
  if (line === 'count') return console.log(JSON.stringify({ open: open.size, lastClosed }));
  if (!['cut', 'stall', 'on'].includes(line)) return console.log('unknown');
  mode = line;
  for (const { phone, host } of [...open]) for (const s of [phone, host]) line === 'cut' ? s.destroy() : line === 'stall' ? s.pause() : s.resume();
  console.log(line);
}).on('close', () => process.exit(0));
