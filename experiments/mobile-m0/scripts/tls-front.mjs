#!/usr/bin/env node
// TLS before the test host, for the Android client: the test host speaks plain HTTP, and what counts the bytes of a TLS
// connection (Meter.kt) has another TLS library under it on Android than on Java.
//   tls-front.mjs make            a key and a certificate for `localhost`, new each time and good for two days, in
//                                 $M0_OUT/state/tls, and beside them what makes an app trust it: build with -Pm0.tls=1
//   tls-front.mjs <port> <to>     takes TLS on the one port of loopback, and passes it on to the other
// Source env.sh first. Exit: 0 made, 1 it could not, 2 usage.
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { connect } from 'node:net';
import { join } from 'node:path';
import { createServer } from 'node:tls';

const [first, second] = process.argv.slice(2);
if (!process.env.M0_OUT || (first !== 'make' && !(Number(first) && Number(second)))) {
  console.error('usage: tls-front.mjs make | <port> <to>   (source env.sh first)');
  process.exit(2);
}
const dir = join(process.env.M0_OUT, 'state/tls');
const [key, cert] = ['key.pem', 'cert.pem'].map(name => join(dir, name));

if (first === 'make') {
  for (const sub of ['raw', 'xml']) mkdirSync(join(dir, 'res', sub), { recursive: true, mode: 0o700 });
  execFileSync('openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes', '-days', '2', '-subj', '/CN=localhost',
    '-addext', 'subjectAltName=DNS:localhost', '-keyout', key, '-out', cert], { stdio: 'ignore' });
  copyFileSync(cert, join(dir, 'res/raw/test_ca.pem'));
  writeFileSync(join(dir, 'res/xml/network.xml'), `<?xml version="1.0" encoding="utf-8"?>
<network-security-config>
    <base-config cleartextTrafficPermitted="false" />
    <domain-config><domain includeSubdomains="false">localhost</domain><trust-anchors><certificates src="@raw/test_ca" /></trust-anchors></domain-config>
</network-security-config>
`);
} else {
  createServer({ key: readFileSync(key), cert: readFileSync(cert) }, phone => {
    const host = connect(Number(second), '127.0.0.1');
    for (const [one, other] of [[phone, host], [host, phone]]) one.on('error', () => other.destroy()).on('close', () => other.destroy());
    phone.pipe(host).pipe(phone);
  }).listen(Number(first), '127.0.0.1');
}
