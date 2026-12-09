import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { relativeLuminance, contrastRatio, parseColor, composite } from './contrast.ts';
import { contrastRatio as contrastRatioFromRoot } from './index.ts';

describe('parseColor', () => {
  it('parses hex and rgba', () => {
    assert.deepStrictEqual(parseColor('#FFFFFF'), [255, 255, 255, 1]);
    assert.deepStrictEqual(parseColor('#070809'), [7, 8, 9, 1]);
    assert.deepStrictEqual(parseColor('rgba(124,255,142,0.14)'), [124, 255, 142, 0.14]);
    assert.throws(() => parseColor('blue'));
  });
});

describe('relativeLuminance', () => {
  it('is 0 for black and 1 for white', () => {
    assert.strictEqual(relativeLuminance('#000000'), 0);
    assert.ok(Math.abs((relativeLuminance('#FFFFFF')) - (1)) < 10 ** -6 / 2);
  });
});

describe('contrastRatio', () => {
  it('is 21 for white on black and symmetric', () => {
    assert.ok(Math.abs((contrastRatio('#FFFFFF', '#000000')) - (21)) < 10 ** -2 / 2);
    assert.ok(Math.abs((contrastRatio('#000000', '#FFFFFF')) - (21)) < 10 ** -2 / 2);
  });
  it('matches the well-known 4.54:1 of #767676 on white', () => {
    assert.ok(Math.abs((contrastRatio('#767676', '#FFFFFF')) - (4.54)) < 10 ** -2 / 2);
  });
  it('flattens alpha colours onto the background before comparing', () => {
    // 14% green tint on near-black is almost the background: ratio close to 1
    assert.ok(contrastRatio('rgba(124,255,142,0.14)', '#070809') < 1.6);
  });
});

describe('composite', () => {
  it('returns the background for alpha 0 and the foreground for alpha 1', () => {
    assert.strictEqual(composite('rgba(255,0,0,0)', '#070809'), '#070809');
    assert.strictEqual(composite('rgba(255,0,0,1)', '#070809'), '#ff0000');
  });
});

describe('package root export', () => {
  it('exports functions from the package entry point', () => {
    assert.ok(Math.abs((contrastRatioFromRoot('#FFFFFF', '#000000')) - (21)) < 10 ** -2 / 2);
  });
});
