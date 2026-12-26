import { it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { VECTORS_DIR, envelopeVectors, frankingVectors, sframeVectors, identityVectors } from './generate.ts';
import { frameVectors } from './frames.ts';
import { attachmentVectors } from './attachment.ts';
import { assetVectors } from './assets.ts';
import { botVectors } from './bot.ts';
import { hex } from './bytes.ts';

const j = (o: unknown) => JSON.stringify(o, (_, v) => v instanceof Uint8Array ? hex(v) : v, 2) + '\n';

// frames.json is generated synchronously; `await` on a non-promise is the identity, so it joins
// the same loop rather than getting a second one.
for (const [file, gen] of [['envelope.json', envelopeVectors], ['franking.json', frankingVectors], ['sframe.json', sframeVectors], ['identity.json', identityVectors], ['frames.json', frameVectors], ['attachment.json', attachmentVectors], ['assets.json', assetVectors], ['bot.json', botVectors]] as const) {
  it(`committed ${file} equals the generator output`, async () => {
    assert.strictEqual(readFileSync(join(VECTORS_DIR, file), 'utf8'), j(await gen()));
  });
}
