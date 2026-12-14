// The Microsoft Store identity (clients/desktop/packaging/windows/store-identity.json), its validation and the Store
// version mapping. The one place the package identity is read from; the app (include_str!), the MSIX build and CI use it.
//
//   node scripts/store-identity.mjs version <semver>   the Store's four-part version for a release
//   node scripts/store-identity.mjs field <key>        one identity field, printed
//   node scripts/store-identity.mjs github-output      listed, product_id and web_page, appended to $GITHUB_OUTPUT
import { appendFileSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
export const IDENTITY_PATH = join(here, '..', 'clients', 'desktop', 'packaging', 'windows', 'store-identity.json');

const KEYS = ['name', 'publisher', 'publisherDisplayName', 'familyName', 'appId', 'productId', 'listed'];

/** The problems with an identity object; empty when it is valid. */
export function validateIdentity(o) {
  if (o === null || typeof o !== 'object' || Array.isArray(o)) return ['the identity is not an object'];
  const problems = [];
  for (const k of Object.keys(o)) if (!KEYS.includes(k)) problems.push(`unknown key ${k}`);
  for (const k of KEYS) {
    if (!(k in o)) problems.push(`missing key ${k}`);
    else if (k !== 'listed' && (typeof o[k] !== 'string' || o[k] === '')) problems.push(`${k} must be a non-empty string`);
  }
  if (typeof o.publisher === 'string' && !/^CN=[0-9A-F]{8}(-[0-9A-F]{4}){3}-[0-9A-F]{12}$/.test(o.publisher)) problems.push('publisher must be CN=<upper-case GUID>');
  if (typeof o.productId === 'string' && !/^[0-9A-Z]{12}$/.test(o.productId)) problems.push('productId must be 12 characters of [0-9A-Z]');
  if (typeof o.name === 'string' && typeof o.familyName === 'string' && !o.familyName.startsWith(`${o.name}_`)) problems.push('familyName must start with name_');
  if (typeof o.appId === 'string' && !/^[A-Za-z][A-Za-z0-9]{0,63}$/.test(o.appId)) problems.push('appId must be a letter then up to 63 letters or digits');
  if ('listed' in o && typeof o.listed !== 'boolean') problems.push('listed must be a boolean');
  return problems;
}

export function readIdentity(path = IDENTITY_PATH) {
  const o = JSON.parse(readFileSync(path, 'utf8'));
  const problems = validateIdentity(o);
  if (problems.length) throw new Error(`store identity is invalid: ${problems.join('; ')}`);
  return o;
}

const STAGE_BASE = { alpha: 0, beta: 300, rc: 600 };
const NUM = '(0|[1-9]\\d*)';
const SEMVER = new RegExp(`^${NUM}\\.${NUM}\\.${NUM}(?:-(alpha|beta|rc)\\.${NUM})?$`);

/**
 * The Store's four-part version, A.B.C.0, with A = MAJOR*100 + MINOR, B = PATCH and C = S: N for alpha.N, 300+N for
 * beta.N, 600+N for rc.N and 999 for the final release (N up to 299). Microsoft's MSIX package requirements: each part
 * is 0..65535, the first part cannot be 0, the fourth must be 0. Strictly increasing in semver order. Refuses, never
 * wraps: a first part of 0, A or PATCH above 65535, MINOR above 99 (it would collide with the next MAJOR), N above 299,
 * an unknown pre-release tag.
 */
export function storeVersion(v) {
  const m = SEMVER.exec(v);
  if (!m) throw new Error('unsupported release version');
  const [major, minor, patch] = [m[1], m[2], m[3]].map(Number);
  let stage = 999;
  if (m[4]) {
    const n = Number(m[5]);
    if (n > 299) throw new Error('the pre-release number is above 299');
    stage = STAGE_BASE[m[4]] + n;
  }
  if (minor > 99) throw new Error('the minor version is above 99');
  const first = major * 100 + minor;
  if (first === 0) throw new Error('the Store version cannot start with 0');
  if (first > 65535 || patch > 65535) throw new Error('a version part is above 65535');
  return `${first}.${patch}.${stage}.0`;
}

/** The ms-windows-store: link that opens the Store app on the product. */
export const storePage = (o) => `ms-windows-store://pdp/?productid=${o.productId}`;
/** The public Store page of the product. */
export const webPage = (o) => `https://apps.microsoft.com/detail/${o.productId}`;

function main(argv) {
  const [cmd, arg] = argv;
  if (cmd === 'version' && arg !== undefined) { process.stdout.write(`${storeVersion(arg)}\n`); return; }
  const id = readIdentity();
  if (cmd === 'field' && KEYS.includes(arg)) { process.stdout.write(`${id[arg]}\n`); return; }
  if (cmd === 'github-output' && process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, `listed=${id.listed}\nproduct_id=${id.productId}\nweb_page=${webPage(id)}\n`);
    return;
  }
  throw new Error('usage: store-identity.mjs version <semver> | field <key> | github-output (needs $GITHUB_OUTPUT)');
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  try { main(process.argv.slice(2)); } catch (e) { process.stderr.write(`store-identity: ${e.message}\n`); process.exit(1); }
}
