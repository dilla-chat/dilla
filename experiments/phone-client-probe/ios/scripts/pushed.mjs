#!/usr/bin/env node
// The phone's part in `m0-peer rounds`: tells drive.mjs that a round is ready, and prints its answer.
// Usage: pushed.mjs <drive.mjs's socket> …  With --kill-session there is nothing to do: the app's own session is as good.
import { connect } from 'node:net';

if (process.argv.includes('--kill-session')) process.exit(0);
let answer = '';
const socket = connect(process.argv[2], () => socket.write('push\n'));
socket.setEncoding('utf8').on('data', d => { answer += d; }).on('end', () => { process.stdout.write(answer); process.exit(answer ? 0 : 1); });
socket.on('error', () => process.exit(1));
