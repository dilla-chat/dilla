import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { themes, TEXT_PAIRS, UI_PAIRS, CONTROL_EDGE_KEYS, CONTROL_EDGE_EXEMPT, structural, densities, type ThemeName } from './tokens.ts';
import { contrastRatio, composite } from './contrast.ts';
import { renderCss } from './css.ts';
import { ICONS } from './icons.ts';

const names = Object.keys(themes) as ThemeName[];

describe('themes', () => {
  it('keeps Signal in the named theme catalog', () => {
    assert.deepStrictEqual([...names].sort(), ['signal']);
    assert.deepStrictEqual(names, ['signal']);
    const keys = Object.keys(themes.signal).sort();
    for (const n of names) assert.deepStrictEqual(Object.keys(themes[n]).sort(), keys);
  });
  it('has the Signal background and blue accent', () => {
    assert.strictEqual(themes.signal.bg, '#08090B');
    assert.strictEqual(themes.signal.accent, '#5AA8E6');
    assert.strictEqual(themes.signal.fg4, '#5C636E');
  });
});

describe('WCAG AA guard', () => {
  for (const n of names) {
    for (const [fg, bg] of TEXT_PAIRS) {
      it(`${n}: text ${fg} on ${bg} is at least 4.5:1`, () => {
        assert.ok(contrastRatio(themes[n][fg], themes[n][bg]) >= 4.5);
      });
    }
    for (const [fg, bg] of UI_PAIRS) {
      it(`${n}: ui ${fg} on ${bg} is at least 3:1`, () => {
        assert.ok(contrastRatio(themes[n][fg], themes[n][bg]) >= 3);
      });
    }
  }
  // Jonas 2026-10-27: signal draws control borders exactly as the prototype does (below 3:1, accepted);
  // light and high-contrast were not designed and keep accessible boundaries.
  it('exempts only signal from the 3:1 control-boundary rule', () => {
    assert.deepStrictEqual(CONTROL_EDGE_EXEMPT, ['signal']);
  });
  it('signal control edges are the prototype values', () => {
    assert.strictEqual(themes.signal.controlEdge, '#2A303A');
    assert.strictEqual(themes.signal.controlEdgeField, '#252A33');
    assert.strictEqual(themes.signal.controlEdgeKey, '#3A404A');
  });
  for (const n of names.filter((t) => !CONTROL_EDGE_EXEMPT.includes(t))) {
    for (const key of CONTROL_EDGE_KEYS) {
      it(`${n}: ${key} is the theme's edge and at least 3:1 on bg, bg2, surface, surface2`, () => {
        assert.strictEqual(themes[n][key], themes[n].edge);
        for (const bg of ['bg', 'bg2', 'surface', 'surface2'] as const) {
          assert.ok(contrastRatio(themes[n][key], themes[n][bg]) >= 3);
        }
      });
    }
  }
  it('keeps Signal link styling in the theme tokens', () => {
    assert.strictEqual(themes.signal.linkUnderline, 0);
  });
});

describe('structural tokens', () => {
  it('has the Signal radii and layout dimensions', () => {
    assert.deepStrictEqual(structural.radius, {
      sm: '4px', md: '6px', lg: '8px', xl: '10px', xxl: '12px', pill: '999px', avatar: '999px', bot: '6px', seg: '7px', row: '5px', tag: '3px', tile: '14px', menu: '9px',
        // Task 9
        sheet: '16px',
    });
    assert.strictEqual(structural.layout.railW, '56px');
  });
  it('states the type scale in rem at a 16px root, never px', () => {
    assert.deepStrictEqual(structural.text, {
      pico: '0.40625rem', nano: '0.5rem', mini: '0.46875rem', micro: '0.625rem', meta: '0.65625rem', tag: '0.53125rem', badge: '0.5625rem', chip: '0.59375rem', xs: '0.6875rem', btn: '0.71875rem', ui: '0.75rem', sm: '0.78125rem', input: '0.8125rem', base: '0.84375rem',
      md: '0.875rem', lg: '1.0625rem', welcome: '1.125rem', title: '1.1875rem', xl: '1.375rem', preview: '1rem', face: '2.125rem',
      // Task 9
      card: '0.9375rem',
      heading: '1.25rem',
      // Task 7
      'poll-voter': '0.4375rem',
    });
    for (const [step, size] of Object.entries(structural.text)) {
      assert.match(size, /rem$/, `--text-${step} must be rem so browser text size and 200 % zoom scale it`);
    }
  });
  it('sizes the boxes that bound text in rem, and only the resizable panes in px', () => {
    // A box that bounds scale text has to grow with the text (WCAG 1.4.4):
    // a px bar around rem text clips it. The pane widths are furniture the
    // user drags, not text boxes, so they stay px.
    assert.strictEqual(structural.layout.topbarH, '2.75rem');
    assert.strictEqual(structural.layout.bottombarH, '1.625rem');
    assert.strictEqual(structural.layout.channelHeaderH, '2.75rem');
    assert.strictEqual(structural.layout.barH, '2.75rem');
    assert.strictEqual(structural.layout.panelH, '4rem');
    assert.strictEqual(structural.layout.rowH, '1.75rem');
    assert.strictEqual(structural.layout.rowHSub, '1.625rem');
    assert.strictEqual(structural.layout.rowH2, '2.75rem');
    assert.strictEqual(structural.layout.listGap, '0.0625rem');
    assert.strictEqual(structural.layout.railTile, '38px');
    assert.strictEqual(structural.layout.slotW, '32px');
    assert.strictEqual(structural.layout.railW, '56px');
    assert.strictEqual(structural.layout.sidebarW, '244px');
    assert.strictEqual(structural.layout.membersW, '232px');
    assert.strictEqual(structural.layout.threadW, '340px');
  });
  it('keeps every bar, row and panel height in rem', () => {
    for (const k of ['topbarH', 'barH', 'channelHeaderH', 'panelH', 'rowH', 'rowHSub'] as const) {
      assert.match(structural.layout[k], /rem$/, `--${k} must be rem so 200 % text does not clip it`);
    }
  });
  it('has three densities, every length in rem', () => {
    assert.deepStrictEqual(Object.keys(densities), ['compact', 'regular', 'cozy']);
    assert.strictEqual(densities.regular.avatar, '2rem');
    for (const [name, d] of Object.entries(densities)) {
      for (const key of ['rowPadY', 'rowPadX', 'rowGap', 'groupGap', 'avatar'] as const) {
        assert.match(d[key], /rem$/, `densities.${name}.${key} must be rem so a raised text size keeps fitting`);
      }
      // Unitless on purpose: a line height already scales with its font size.
      assert.match(d.lineHeight, /^[\d.]+$/);
    }
  });
});

// Task 11 (Task 4 minors): the prototype's settings and dialog buttons are weight 400 and its toggle track changes colour over 200ms.
describe('Task 11 button weight and toggle track', () => {
  it('weight.btn is 400 and motion.track is 200ms', () => {
    assert.strictEqual(structural.weight.btn, '400');
    assert.strictEqual(structural.motion.track, '200ms');
  });
});

// Wave C Task 11 (parity sweep 2026-11-05, Jonas): body text weight is the prototype's 400, not 420.
describe('Wave C Task 11 body weight', () => {
  it('weight.body is 400 and the css carries --weight-body: 400', () => {
    assert.strictEqual(structural.weight.body, '400');
    assert.ok(renderCss().includes('--weight-body: 400;'));
  });
});

// Wave B Task 2: the command picker's prototype values (an invalid chip's ring, the source tag's tracking, a row's 100ms).
describe('Wave B Task 2 command picker tokens', () => {
  it('carries the prototype literals', () => {
    assert.strictEqual(themes.signal.dangerRing, 'rgba(255,110,110,0.15)');
    assert.strictEqual(structural.trackingTag, '0.06em');
    assert.strictEqual(structural.motion.cmdRow, '100ms');
  });
});

it('Task 6: uses the prototype success result fill', () => {
  assert.strictEqual(themes.signal.okResult, 'rgba(124,255,142,.1)');
});

it('Task 6 I2: the Not confirmed chip uses the prototype warning fill and ink', () => {
  assert.strictEqual(themes.signal.warnResult, 'rgba(255,209,106,.1)');
  assert.strictEqual(themes.signal.warnResultText, '#FFD16A');
});

// Task 7
it('preserves the prototype poll fill and winner tokens', () => {
  assert.strictEqual(themes.signal.pollMineFill, 'rgba(90,168,230,.2)');
  assert.strictEqual(themes.signal.pollWinnerFill, 'rgba(124,255,142,.12)');
  assert.strictEqual(themes.signal.pollFill, 'rgba(255,255,255,.05)');
  assert.strictEqual(themes.signal.pollWinnerEdge, 'rgba(124,255,142,.5)');
});

it('reuses hoverHi without a duplicate pollIdle token', () => {
  for (const theme of Object.values(themes)) assert.ok(!Object.hasOwn(theme, 'pollIdle'));
});

it('pins the Task 8 reaction tooltip shadow to the prototype', () => {
  assert.strictEqual(structural.shadow.reaction, '0 12px 30px rgba(0,0,0,0.55)');
});

it('ships one named theme while keeping the shared token catalog', () => {
  assert.deepStrictEqual(Object.keys(themes), ['signal']);
  assert.ok(Object.keys(themes.signal).length > 80);
});

describe('voice panel', () => {
  it('voice panel: the hover fill and the motion durations', () => {
    assert.strictEqual(themes.signal.hoverAction, '#1F242C');
    assert.strictEqual(structural.motion.dock, '380ms');
    assert.strictEqual(structural.motion.dockOut, '220ms');
    assert.strictEqual(structural.motion.dockRowDelay, '60ms');
    assert.strictEqual(structural.motion.dockRowStagger, '50ms');
    assert.strictEqual(structural.motion.dockRowFade, '260ms');
    assert.strictEqual(structural.motion.dockRowOut, '100ms');
    assert.strictEqual(structural.motion.dockPulse, '600ms');
    assert.strictEqual(structural.motion.dockBarStagger, '60ms');
    assert.strictEqual(structural.motion.dockEdge, '900ms');
  });
  it('voice panel: accent on accentSoft over surface is at least 3:1', () => {
    for (const n of names) assert.ok(contrastRatio(themes[n].accent, composite(themes[n].accentSoft, themes[n].surface)) >= 3);
  });
  it('voice panel: the new text and UI pairs are checked', () => {
    const has = (a: ReadonlyArray<readonly string[]>, p: readonly string[]) => a.some((x) => x[0] === p[0] && x[1] === p[1]);
    for (const p of [['ok', 'surface'], ['warn', 'surface'], ['danger', 'surface'], ['fg2', 'surface']]) assert.ok(has(TEXT_PAIRS, p), p.join());
    for (const p of [['fgStrong', 'surfaceHi'], ['fg', 'hoverAction']]) assert.ok(has(UI_PAIRS, p), p.join());
  });
  it('voice panel: audio-lines is vendored', () => {
    assert.ok('audio-lines' in ICONS);
  });
});
