#!/usr/bin/env node
// The Microsoft Store submission of a desktop release (Windows Store plan, Task 6): desktop-sign.yml's store-submit job,
// after publish, so a failed submission never holds back a release.
//
//   node scripts/msstore-submit.mjs --msix <dir>/dilla-<v>-win-x64.msix
//
// Direct REST through fetch (never the msstore CLI, which takes no bearer token or federated assertion). The token comes
// from msstore-auth.mjs's storeToken: GitHub OIDC exchanged at Entra first, the client secret MS_STORE_CLIENT_SECRET only
// when federation is refused. Then, against Partner Center's submission API:
//   1. GET  /v1.0/my/applications/<productId>                  (appReadable first: 401/403 means not linked yet)
//   2. a pendingApplicationSubmission: still PendingCommit (a stale draft) is DELETEd; any other status (in
//      certification, publishing...) skips with a warning: the next release catches up, each MSIX replaces the last
//   3. POST .../submissions                                     a new submission, cloned from the last published one, so
//      the listing text, screenshots, pricing and age rating stay as they are; only the packages and "What's new in
//      this version" (each listing's releaseNotes) change. The latter is the `## What's new` section of the release's
//      public notes, docs/releases/desktop/<version>.md, as plain text (storeReleaseNotes); notes or a section that
//      are missing or empty fail the job before any request, so the listing never keeps an older release's text
//   4. PUT  .../submissions/<id>                                those release notes, every existing package PendingDelete, plus
//      {fileName: "dilla-<v>-win-x64.msix", fileStatus: "PendingUpload"}; refused when the Store already has a package
//      at or above this release's Store version (store-identity.mjs storeVersion, the MSIX's own Identity Version)
//   5. PUT  <fileUploadUrl>                                     a zip with that one file, x-ms-blob-type: BlockBlob; a
//      failure in 4 or 5 (or the checks before them) DELETEs the new draft (its answer ignored), then fails the job
//   6. POST .../submissions/<id>/commit                          then GET .../status every 30 s until it leaves
//      committing (CommitStarted, PendingCommit or None; at most 30 minutes); CommitFailed, any other *Failed status or
//      Canceled, an unknown status or the bound is a red job (store-submit is continue-on-error, so the run stays green)
//
// It skips (exit 0 with ::notice, or ::warning for a submission in progress, and a step-summary line) when STORE_LISTED
// is not "true" (store-identity.json's listed, from build-win), a var is missing, federation is refused with no secret,
// the app is not linked, or a submission is in progress. An absent MS_STORE_SELLER_ID (the REST API needs none) is a
// summary line only. Everything else that goes wrong exits 1 with one ::error line naming the check.
//
// No echo: every id, token and the SAS upload URL is masked (::add-mask::) as soon as it is known, and messages carry
// only HTTP statuses, Partner Center status names and error codes in their fixed shapes, never a response body, an id
// or a URL. Every response is untrusted: shapes are checked before use, ids before they enter a path.
import { readFile } from 'node:fs/promises';
import { appendFileSync } from 'node:fs';
import { basename } from 'node:path';
import { fileURLToPath } from 'node:url';
import { crc32 } from 'node:zlib';

import { appReadable, mask, readIdentity, storeRequest, storeToken } from './msstore-auth.mjs';
import { storeVersion } from './store-identity.mjs';

const TITLE = 'Microsoft Store';
export const POLL_INTERVAL_MS = 30_000;
export const POLL_LIMIT = 60;
const UPLOAD_TIMEOUT_MS = 20 * 60_000;
/** msstore-auth.mjs's per-request timeout. */
const REQUEST_TIMEOUT_MS = 30_000;
/**
 * The script's worst case, which desktop-sign.yml's store-submit timeout-minutes must exceed with margin (pinned by
 * msstore-submit.test.mjs): at most 11 requests before the commit (the last a draft's delete after a failure), the
 * upload, and every poll's sleep plus its request.
 */
export const WORST_CASE_MS = 11 * REQUEST_TIMEOUT_MS + UPLOAD_TIMEOUT_MS + REQUEST_TIMEOUT_MS + POLL_LIMIT * (POLL_INTERVAL_MS + REQUEST_TIMEOUT_MS);
/**
 * Partner Center's submission statuses (Microsoft's documented list) after the commit: still committing (poll on),
 * failed, or past the commit (submitted). Anything else is refused as unknown.
 */
const POLL_ON = ['CommitStarted', 'PendingCommit', 'None'];
const FAILED = ['CommitFailed', 'Canceled', 'PreProcessingFailed', 'CertificationFailed', 'PublishFailed', 'ReleaseFailed'];
const SUBMITTED = ['PreProcessing', 'Certification', 'PendingPublication', 'Publishing', 'Published', 'Release'];
const MAX_MSIX_BYTES = 1024 * 1024 * 1024;
/** Partner Center's limit for "What's new in this version". */
export const STORE_NOTES_LIMIT = 1500;
/** Partner Center ids (numeric strings in practice); anything else never enters a path. */
const ID = /^[0-9A-Za-z-]{1,64}$/;
const STATUS = /^[A-Za-z]{1,40}$/;
const CODE = /^[A-Za-z][A-Za-z0-9_.]{0,63}$/;
const BLOB_HOST = /^[a-z0-9]{3,24}\.blob\.core\.windows\.net$/;
const QUAD = /^(\d{1,5})\.(\d{1,5})\.(\d{1,5})\.(\d{1,5})$/;

const set = (value) => typeof value === 'string' && value.trim() !== '';
const defaultOut = (line) => process.stdout.write(`${line}\n`);
const sleepFor = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** A one-file zip, stored (method 0: the MSIX is already compressed). The file is below 1 GiB, so no ZIP64. */
export function zipOne(name, data) {
  const nameBytes = Buffer.from(name, 'utf8');
  const crc = crc32(data);
  const DOS_DATE = (0 << 9) | (1 << 5) | 1; // 1980-01-01
  const local = Buffer.alloc(30);
  local.writeUInt32LE(0x04034b50, 0);
  local.writeUInt16LE(20, 4); // version needed
  local.writeUInt16LE(0, 6); // flags
  local.writeUInt16LE(0, 8); // stored
  local.writeUInt16LE(0, 10); // time
  local.writeUInt16LE(DOS_DATE, 12);
  local.writeUInt32LE(crc, 14);
  local.writeUInt32LE(data.length, 18);
  local.writeUInt32LE(data.length, 22);
  local.writeUInt16LE(nameBytes.length, 26);
  local.writeUInt16LE(0, 28);
  const central = Buffer.alloc(46);
  central.writeUInt32LE(0x02014b50, 0);
  central.writeUInt16LE(20, 4); // made by
  central.writeUInt16LE(20, 6); // needed
  central.writeUInt16LE(0, 8);
  central.writeUInt16LE(0, 10);
  central.writeUInt16LE(0, 12);
  central.writeUInt16LE(DOS_DATE, 14);
  central.writeUInt32LE(crc, 16);
  central.writeUInt32LE(data.length, 20);
  central.writeUInt32LE(data.length, 24);
  central.writeUInt16LE(nameBytes.length, 28);
  // extra, comment, disk, internal and external attributes, local header offset: all 0
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(1, 8);
  end.writeUInt16LE(1, 10);
  end.writeUInt32LE(central.length + nameBytes.length, 12);
  end.writeUInt32LE(local.length + nameBytes.length + data.length, 16);
  return Buffer.concat([local, nameBytes, data, central, nameBytes, end]);
}

/** Markdown inline syntax as plain text. Code spans and backslash escapes are set aside first, so their content stays. */
function plainText(markdown) {
  const kept = [];
  const keep = (text) => `\0${kept.push(text) - 1}\0`;
  return markdown
    .replaceAll('\0', '')
    .replace(/(`+)([\s\S]*?)\1/g, (_, ticks, code) => keep(code.trim()))
    .replace(/\\([!-/:-@[-`{-~])/g, (_, char) => keep(char))
    .replace(/!?\[([^\]]*)\](?:\((?:[^()]|\([^()]*\))*\)|\[[^\]]*\])/g, '$1')
    .replace(/<((?:https?|mailto):[^>\s]+)>/g, (_, url) => keep(url))
    .replace(/<\/?[A-Za-z][^>]*>/g, '')
    .replace(/(\*\*|~~)(?=\S)([\s\S]*?\S)\1/g, '$2')
    .replace(/(?<!\w)__(?=\S)([\s\S]*?\S)__(?!\w)/g, '$1')
    .replace(/(?<![\w*])\*(?=[^\s*])([^*]*?[^\s*])\*(?![\w*])/g, '$1')
    .replace(/(?<!\w)_(?=\S)([\s\S]*?\S)_(?!\w)/g, '$1')
    .replace(/\0(\d+)\0/g, (_, i) => kept[Number(i)])
    .replace(/\s+/g, ' ')
    .trim();
}

const STORE_HEADING = /^## What's new[ \t]*$/;
/** The section ends at the next heading of its level or above, or at the notes' `Wire:`/`Server:` trailer. */
const SECTION_END = /^(?:#{1,2} |(?:Wire|Server):)/;
const LIST_ITEM = /^\s*(?:[-*+]|\d+[.)])(?:\s+|$)/;
/** What the listing cannot show as plain text: a subheading, table, quote or code fence. */
const NOT_PROSE = /^\s*(?:#{3,6} |\||>|```|~~~)/;
/** A code fence's line (CommonMark: up to three spaces, then three or more backticks or tildes). */
const FENCE = /^ {0,3}(`{3,}|~{3,})/;

/**
 * Whether each line is in a fenced code block, its fences included: a heading there is an example, not the notes' own.
 * A fence is closed by a bare fence of its kind and at least its length; one never closed runs to the end.
 */
function fencedLines(lines) {
  let open = '';
  return lines.map((line) => {
    const fence = FENCE.exec(line)?.[1];
    if (!open) {
      open = fence ?? '';
      return Boolean(fence);
    }
    if (fence && fence[0] === open[0] && fence.length >= open.length && line.trim() === fence) open = '';
    return true;
  });
}

/** The section's paragraphs and list items (`item`), each with its wrapped lines joined. */
function blocksOf(lines) {
  const blocks = [];
  let open;
  for (const line of lines) {
    if (line.trim() === '') { open = undefined; continue; }
    if (NOT_PROSE.test(line)) throw new Error('the "## What\'s new" section may hold only paragraphs and lists');
    const marker = LIST_ITEM.exec(line)?.[0];
    if (marker === undefined && open) { open.text += `\n${line}`; continue; }
    open = { item: marker !== undefined, text: line.slice(marker?.length ?? 0) };
    blocks.push(open);
  }
  return blocks;
}

/**
 * The Store's "What's new in this version": the `## What's new` section of a release's notes as plain text, one line per
 * paragraph or list item ("• "), cut after the last sentence or line that fits STORE_NOTES_LIMIT. Throws when the
 * section is missing or empty, holds anything else, or nothing of it fits. check-release-notes.mjs asks the same of it.
 */
export function storeReleaseNotes(markdown) {
  const lines = markdown.replace(/^\uFEFF/, '').replace(/<!--[\s\S]*?(?:-->|$)/g, '').split(/\r?\n/);
  const fenced = fencedLines(lines);
  const heading = lines.findIndex((line, i) => !fenced[i] && STORE_HEADING.test(line));
  if (heading < 0) throw new Error('the release notes have no "## What\'s new" section');
  const end = lines.findIndex((line, i) => i > heading && !fenced[i] && SECTION_END.test(line));
  const text = blocksOf(lines.slice(heading + 1, end < 0 ? lines.length : end))
    .map(({ item, text: block }) => ({ item, plain: plainText(block) }))
    .filter(({ plain }) => plain)
    .map(({ item, plain }) => (item ? `\u2022 ${plain}` : plain))
    .join('\n');
  if (!text) throw new Error('the release notes\' "## What\'s new" section is empty');
  if (text.length <= STORE_NOTES_LIMIT) return text;
  // One character past the limit shows whether a sentence or line ends exactly on it.
  const ends = [...text.slice(0, STORE_NOTES_LIMIT + 1).matchAll(/[.!?][)"'\u201d\u2019]*(?=\s)|(?=\n)/g)];
  const last = ends.at(-1);
  if (!last) throw new Error(`the "## What's new" section is too long and no sentence ends within ${STORE_NOTES_LIMIT} characters`);
  return text.slice(0, last.index + last[0].length);
}

const notesOf = (version) => readFile(new URL(`../docs/releases/desktop/${version}.md`, import.meta.url), 'utf8');

/** The submission's listings with `notes` as every language's release notes (and in a platform override that has its own). */
function withReleaseNotes(listings, notes) {
  const refuse = () => { throw new Error('Store API: the new submission\'s listings are not listings with a baseListing'); };
  if (!isObject(listings) || Object.keys(listings).length === 0) refuse();
  return Object.fromEntries(Object.entries(listings).map(([language, listing]) => {
    if (!isObject(listing) || !isObject(listing.baseListing)) refuse();
    const next = { ...listing, baseListing: { ...listing.baseListing, releaseNotes: notes } };
    if (isObject(listing.platformOverrides)) {
      next.platformOverrides = Object.fromEntries(Object.entries(listing.platformOverrides).map(([platform, override]) =>
        [platform, isObject(override) && 'releaseNotes' in override ? { ...override, releaseNotes: notes } : override]));
    }
    return [language, next];
  }));
}

/** Partner Center's error code from a body, only in its fixed shape. */
const codeOf = (json) => (typeof json?.code === 'string' && CODE.test(json.code) ? json.code : undefined);
const isObject = (json) => json !== null && typeof json === 'object' && !Array.isArray(json);

/** One Store request that must answer one of `ok` with a JSON object (or, with `body: false`, anything). */
async function call(token, fetch, what, method, path, { ok, body, json: wantJson = true }) {
  const { status, json } = await storeRequest(token, method, path, fetch, body);
  if (!ok.includes(status)) throw new Error(`Store API: ${what} failed (status ${status}${codeOf(json) ? `, ${codeOf(json)}` : ''})`);
  if (wantJson && !isObject(json)) throw new Error(`Store API: ${what} answered without a JSON object`);
  return json;
}

function idOf(value, what, out) {
  if (typeof value !== 'string' || !ID.test(value)) throw new Error(`Store API: the ${what} id is not a Partner Center id`);
  mask(value, out);
  return value;
}
function statusOf(json, what) {
  if (typeof json?.status !== 'string' || !STATUS.test(json.status)) throw new Error(`Store API: the ${what} status is missing or not a status name`);
  return json.status;
}
/** The error codes of a status answer, at most five, each in its fixed shape. */
function errorCodes(json) {
  const errors = Array.isArray(json?.statusDetails?.errors) ? json.statusDetails.errors : [];
  return [...new Set(errors.map((e) => e?.code).filter((c) => typeof c === 'string' && CODE.test(c)))].slice(0, 5);
}
const quad = (v) => QUAD.exec(v)?.slice(1).map(Number);
const atOrAbove = (a, b) => { for (let i = 0; i < 4; i++) if (a[i] !== b[i]) return a[i] > b[i]; return true; };

/**
 * Submits the release's MSIX to the Store: `{status: "submitted"|"skipped", reason}`. Throws on a failure (the CLI
 * turns that into one ::error line and exit 1). `out` receives every log line (notices and ::add-mask:: commands),
 * `summary` the step-summary lines.
 */
export async function submit({ env, msix, fetch, sleep = sleepFor, out = defaultOut, summary = () => {}, identity, readMsix = readFile, readNotes = notesOf, pollLimit = POLL_LIMIT, pollIntervalMs = POLL_INTERVAL_MS }) {
  const skip = (reason, level = 'notice') => {
    out(`::${level} title=${TITLE}::Store submission skipped: ${reason}`);
    summary(`Microsoft Store: submission skipped: ${reason}`);
    return { status: 'skipped', reason };
  };
  if (env.STORE_LISTED !== 'true') return skip('not listed yet');
  for (const name of ['MS_STORE_TENANT_ID', 'MS_STORE_CLIENT_ID', 'MS_STORE_PRODUCT_ID']) if (set(env[name])) mask(env[name].trim(), out);
  if (!set(env.MS_STORE_PRODUCT_ID)) return skip('MS_STORE_PRODUCT_ID is not set');
  const productId = env.MS_STORE_PRODUCT_ID.trim();
  if (productId !== (identity ?? readIdentity()).productId) throw new Error('MS_STORE_PRODUCT_ID does not match store-identity.json productId');
  if (set(env.MS_STORE_SELLER_ID)) mask(env.MS_STORE_SELLER_ID.trim(), out);
  else summary('Microsoft Store: MS_STORE_SELLER_ID is not set (the submission API does not need it)');

  // The package, before any request: this release's file, a sane size, a Store version the mapping accepts.
  let packageVersion;
  try { packageVersion = storeVersion(String(env.VERSION ?? '')); } catch (error) { throw new Error(`the release version has no Store version (${error.message})`); }
  const fileName = `dilla-${env.VERSION}-win-x64.msix`;
  if (typeof msix !== 'string' || basename(msix) !== fileName) throw new Error('the MSIX is not this release\'s package (dilla-<version>-win-x64.msix)');
  let bytes;
  try { bytes = await readMsix(msix); } catch { throw new Error('the MSIX cannot be read'); }
  if (bytes.length < 1 || bytes.length > MAX_MSIX_BYTES) throw new Error('the MSIX size is out of bounds');
  // storeVersion accepted the version above, so it is safe in the notes' path.
  let markdown;
  try { markdown = await readNotes(env.VERSION); } catch { throw new Error('the release notes (docs/releases/desktop/<version>.md) cannot be read'); }
  const releaseNotes = storeReleaseNotes(markdown);

  const got = await storeToken({ env, fetch, out });
  if (got.skip) return skip(got.detail ? `${got.skip} (${got.detail})` : got.skip);
  const { token } = got;
  if ((await appReadable(token, productId, fetch)) === 'unlinked') return skip('the Store API refused the app (401/403); link the Entra app in Partner Center');

  const app = `/v1.0/my/applications/${productId}`;
  const application = await call(token, fetch, 'read the application', 'GET', app, { ok: [200] });
  const pending = application.pendingApplicationSubmission;
  if (pending !== undefined && pending !== null) {
    const pendingId = idOf(pending?.id, 'pending submission', out);
    const status = statusOf(await call(token, fetch, 'read the pending submission', 'GET', `${app}/submissions/${pendingId}`, { ok: [200] }), 'pending submission');
    if (status !== 'PendingCommit') return skip(`a previous submission is still in progress (status ${status}); the next release catches up`, 'warning');
    await call(token, fetch, 'delete the stale submission', 'DELETE', `${app}/submissions/${pendingId}`, { ok: [200, 204], json: false });
    out(`::notice title=${TITLE}::deleted a stale uncommitted submission (PendingCommit) before submitting`);
  }

  const created = await call(token, fetch, 'create the submission', 'POST', `${app}/submissions`, { ok: [200, 201] });
  const id = idOf(created.id, 'new submission', out);
  try {
    const uploadUrl = created.fileUploadUrl;
    let upload;
    try { upload = new URL(uploadUrl); } catch { /* refused below */ }
    if (typeof uploadUrl !== 'string' || !upload || upload.protocol !== 'https:' || !BLOB_HOST.test(upload.hostname) || upload.username || upload.password) {
      throw new Error('Store API: the new submission has no fileUploadUrl on Azure blob storage (https)');
    }
    mask(uploadUrl, out);
    if (!Array.isArray(created.applicationPackages) || !created.applicationPackages.every(isObject)) throw new Error('Store API: the new submission\'s applicationPackages is not a list of packages');
    const ours = quad(packageVersion);
    if (created.applicationPackages.some((p) => typeof p.version === 'string' && quad(p.version) && atOrAbove(quad(p.version), ours))) {
      throw new Error(`the Store already has a package at or above ${packageVersion}; each submission must be higher than the last`);
    }
    const update = {
      ...created,
      listings: withReleaseNotes(created.listings, releaseNotes),
      applicationPackages: [
        ...created.applicationPackages.map((p) => ({ ...p, fileStatus: 'PendingDelete' })),
        { fileName, fileStatus: 'PendingUpload' },
      ],
    };
    await call(token, fetch, 'update the submission', 'PUT', `${app}/submissions/${id}`, { ok: [200], body: update });

    let uploaded;
    try {
      uploaded = await fetch(uploadUrl, { method: 'PUT', headers: { 'x-ms-blob-type': 'BlockBlob', 'Content-Type': 'application/zip' }, body: zipOne(fileName, bytes), signal: AbortSignal.timeout(UPLOAD_TIMEOUT_MS) });
    } catch (error) {
      throw new Error(`package upload failed (network error${error?.name === 'TimeoutError' ? ' timeout' : ''})`);
    }
    if (uploaded.status !== 201) throw new Error(`package upload failed (status ${uploaded.status})`);
  } catch (error) {
    // The draft would block the next release as a pending submission: delete it, whatever that answers, and report the
    // failure that stopped this one. A failed commit is left alone: it may already be committing.
    try {
      await storeRequest(token, 'DELETE', `${app}/submissions/${id}`, fetch);
    } catch { /* the next run deletes a stale PendingCommit draft itself */ }
    throw error;
  }

  const commit = await call(token, fetch, 'commit the submission', 'POST', `${app}/submissions/${id}/commit`, { ok: [200, 202] });
  const committed = statusOf(commit, 'commit');
  if (committed !== 'CommitStarted') throw new Error(`Store API: commit the submission answered status ${committed}`);

  let last = committed;
  for (let poll = 0; poll < pollLimit; poll++) {
    await sleep(pollIntervalMs);
    const answer = await call(token, fetch, 'read the submission status', 'GET', `${app}/submissions/${id}/status`, { ok: [200] });
    const status = statusOf(answer, 'submission');
    last = status;
    if (POLL_ON.includes(status)) continue;
    if (FAILED.includes(status)) {
      const codes = errorCodes(answer);
      throw new Error(`the submission's commit failed (status ${status}${codes.length ? `; errors: ${codes.join(', ')}` : ''})`);
    }
    if (!SUBMITTED.includes(status)) throw new Error(`Store API: the submission answered an unknown status ${status}`);
    out(`::notice title=${TITLE}::submitted the MSIX at Store version ${packageVersion}; status ${status}`);
    summary(`Microsoft Store: submitted the MSIX at Store version ${packageVersion} (status ${status})`);
    return { status: 'submitted', reason: status };
  }
  throw new Error(`the submission did not finish committing within ${Math.round((pollLimit * pollIntervalMs) / 60_000)} minutes (last status ${last})`);
}

/** The CLI: `--msix <path>`. Returns the exit code (0 submitted or skipped, 1 failed, 2 bad usage); never throws. */
export async function run({ argv, env, fetch, sleep, identity, readNotes, out = defaultOut, err = (line) => process.stderr.write(`${line}\n`), summary, pollLimit }) {
  if (argv.length !== 2 || argv[0] !== '--msix' || !argv[1]) {
    err('usage: node scripts/msstore-submit.mjs --msix <dir>/dilla-<version>-win-x64.msix');
    return 2;
  }
  const toSummary = summary ?? ((line) => { if (env.GITHUB_STEP_SUMMARY) appendFileSync(env.GITHUB_STEP_SUMMARY, `${line}\n`); });
  try {
    await submit({ env, msix: argv[1], fetch, out, summary: toSummary, ...(sleep ? { sleep } : {}), ...(identity ? { identity } : {}), ...(readNotes ? { readNotes } : {}), ...(pollLimit ? { pollLimit } : {}) });
    return 0;
  } catch (error) {
    const message = error instanceof Error ? error.message : 'failed';
    err(`::error title=${TITLE}::${message}`);
    try { toSummary(`Microsoft Store: submission failed: ${message}`); } catch { /* the log line is enough */ }
    return 1;
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  process.exitCode = await run({ argv: process.argv.slice(2), env: process.env, fetch: globalThis.fetch });
}
