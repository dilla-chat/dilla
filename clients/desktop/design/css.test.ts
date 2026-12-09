import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { renderCss, kebab } from './css.ts';

describe('kebab', () => {
  it('maps token keys to custom property names', () => {
    assert.strictEqual(kebab('bg2'), 'bg-2');
    assert.strictEqual(kebab('surfaceHi'), 'surface-hi');
    assert.strictEqual(kebab('accentInk'), 'accent-ink');
    assert.strictEqual(kebab('fg'), 'fg');
  });
});

describe('renderCss', () => {
  const css = renderCss();
  it('sets Signal on :root and the named theme selector', () => {
    assert.match(css, /:root\s*{[^}]*--bg:\s*#08090B;/);
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--bg:\s*#08090B;/);
    assert.ok(!css.toLowerCase().includes('mesh'));
  });
  it('emits the Signal toggle knob token', () => {
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--knob:\s*#FFFFFF;/);
  });
  it('emits the prototype values the scale lacked (ruling K)', () => {
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--track-off:\s*#2A303A;/);
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--accent-chip:\s*rgba\(90,168,230,0\.16\);/);
    assert.ok(css.includes('--shadow-knob: 0 1px 3px rgba(0,0,0,0.4);'));
    assert.ok(css.includes('--shadow-1:'));
    assert.ok(css.includes('--duration-toggle: 240ms;'));
    assert.match(css, /--text-btn: 0\.71875rem;/);
    assert.match(css, /--text-input: 0\.8125rem;/);
    assert.match(css, /--text-chip: 0\.59375rem;/);
    assert.match(css, /--text-tag: 0\.53125rem;/);
    assert.ok(css.includes('--tracking-soft: 0.04em;'));
  });
  it('emits the reminders popover values (task 6b fix round 1)', () => {
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--warn-tint:\s*rgba\(255,209,106,0\.14\);/);
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--fg-chip:\s*#C9CED6;/);
    assert.ok(css.includes('--shadow-popover: 0 20px 50px rgba(0,0,0,0.6);'));
    assert.ok(css.includes('--duration-popover: 200ms;'));
    assert.match(css, /\[data-motion="reduced"\]\s*{[^}]*--duration-popover: 0ms;/);
  });
  // Task 9
  it('emits the overlay values (task 9)', () => {
    assert.ok(css.includes('--shadow-profile: 0 24px 60px rgba(0,0,0,0.6);'));
    assert.ok(css.includes('--shadow-status: 0 16px 40px rgba(0,0,0,0.55);'));
    assert.match(css, /--text-card: 0\.9375rem;/);
    assert.ok(css.includes('--duration-scrim: 160ms;'));
    assert.ok(css.includes('--duration-dialog: 240ms;'));
    assert.ok(css.includes('--duration-profile: 260ms;'));
    for (const k of ['scrim', 'dialog', 'profile']) assert.match(css, new RegExp(`\\[data-motion="reduced"\\]\\s*{[^}]*--duration-${k}: 0ms;`));
  });
  it('emits the control edges (task 6b, prototype parity in signal)', () => {
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--control-edge:\s*#2A303A;/);
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--control-edge-field:\s*#252A33;/);
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--control-edge-key:\s*#3A404A;/);
  });
  it('emits the top bar values (task 5, rulings K and L)', () => {
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--line-strong:\s*#2A303A;/);
    assert.match(css, /\[data-theme="signal"\]\s*{[^}]*--brand-ink:\s*#FFFFFF;/);
    assert.match(css, /--text-ui: 0\.75rem;/);
    assert.match(css, /--text-badge: 0\.5625rem;/);
    assert.ok(css.includes('--duration-pop: 400ms;'));
    assert.ok(css.includes('--duration-turn: 200ms;'));
    assert.ok(css.includes('--duration-aside: 280ms;'));
    assert.ok(!css.includes('--duration-bar'));
    assert.match(css, /\[data-motion="reduced"\]\s*{[^}]*--duration-aside: 0ms;/);
    assert.match(css, /prefers-reduced-motion: reduce[\s\S]*--duration-aside: 0ms;/);
    assert.match(css, /prefers-reduced-motion: reduce[\s\S]*--duration-pop: 0ms;[\s\S]*--duration-turn: 0ms;/);
    assert.match(css, /\[data-motion="reduced"\]\s*{[^}]*--duration-pop: 0ms;[^}]*--duration-turn: 0ms;/);
  });
  // Task 10
  it('emits the settings and sign-in values (task 10, the prototype literals)', () => {
    const root = css.slice(0, css.indexOf('}'));
    for (const decl of ['--accent-tag: rgba(90,168,230,0.14);', '--danger-edge: rgba(255,110,110,0.4);', '--danger-faint: rgba(255,110,110,0.08);',
      '--accent-ring: rgba(90,168,230,0.15);', '--brand-glow: rgba(0,87,153,0.28);', '--accent-pick: rgba(90,168,230,0.06);',
      '--text-heading: 1.25rem;', '--shadow-card: 0 30px 80px rgba(0,0,0,0.55);', '--duration-modal: 260ms;', '--duration-card: 420ms;', '--duration-step: 360ms;']) {
      assert.ok(root.includes(decl));
    }
  });
  // Task 10b
  it('emits the sensitivity meter values (task 10b, the prototype literals); the segment fade is never zeroed', () => {
    const root = css.slice(0, css.indexOf('}'));
    for (const decl of ['--meter-off: #161A20;', '--ok-line: rgba(124,255,142,0.3);', '--warn-faint: rgba(255,209,106,0.08);',
      '--warn-line: rgba(255,209,106,0.3);', '--duration-meter-segment: 70ms;']) assert.ok(root.includes(decl));
    assert.ok(!css.includes('--duration-meter-segment: 0ms;'));
  });
  it('zeroes --duration-toggle under reduced motion', () => {
    assert.match(css, /prefers-reduced-motion: reduce[\s\S]*--duration-toggle: 0ms;/);
  });
  it('emits only the Signal theme and keeps its color scheme independent of OS light preferences', () => {
    assert.ok(!css.includes('[data-theme="light"]'));
    assert.ok(!css.includes('[data-theme="high-contrast"]'));
    assert.ok(!css.includes('prefers-color-scheme'));
    assert.ok(css.includes('color-scheme: dark'));
  });
  it('emits densities', () => {
    assert.match(css, /\[data-density="compact"\]\s*{[^}]*--avatar-size:\s*1\.75rem;/);
    assert.match(css, /:root\s*{[^}]*--row-pad-y:\s*0\.375rem;/);
  });
  it('zeroes every duration but the meter, in the media query and under data-motion', () => {
    const zeroed = ['press', 'fast', 'normal', 'slow', 'enter', 'badge', 'toast', 'pulse', 'caret', 'flash', 'hover', 'tab', 'spin', 'dock', 'rail-badge'];
    const blocks = [
      css.match(/@media \(prefers-reduced-motion: reduce\)\s*{\s*:root\s*{([^}]*)}/)?.[1],
      css.match(/\[data-motion="reduced"\]\s*{([^}]*)}/)?.[1],
    ];
    for (const body of blocks) {
      assert.notStrictEqual(body, undefined);
      for (const k of zeroed) assert.ok(body.includes(`--duration-${k}: 0ms;`));
      assert.ok(!body.includes('meter'));
    }
    assert.strictEqual(blocks[0]!.replace(/\s+/g, ''), blocks[1]!.replace(/\s+/g, ''));
  });
  it('emits the new durations, shadow and tracking', () => {
    assert.ok(css.includes('--duration-press: 120ms;'));
    assert.ok(css.includes('--duration-enter: 380ms;'));
    assert.ok(css.includes('--duration-badge: 450ms;'));
    assert.ok(css.includes('--duration-meter: 120ms;'));
    // Task 6 (Ruling K): the sidebar's own durations, read off the prototype.
    assert.ok(css.includes('--duration-hover: 140ms;'));
    assert.ok(css.includes('--duration-tab: 160ms;'));
    assert.ok(css.includes('--duration-spin: 180ms;'));
    assert.ok(css.includes('--duration-dock: 340ms;'));
    assert.ok(css.includes('--duration-rail-badge: 500ms;'));
    assert.ok(css.includes('--text-meta: 0.65625rem;'));
    assert.ok(css.includes('--text-title: 1.1875rem;'));
    assert.ok(css.includes('--text-mini: 0.46875rem;'));
    assert.ok(css.includes('--r-row: 5px;'));
    assert.ok(css.includes('--r-tag: 3px;')); // every prototype tag (BOT, LIVE, playback only): task 6b
    assert.ok(css.includes('--hover-hi: #1A1E25;'));
    assert.ok(css.includes('--shadow-3: 0 30px 80px rgba(0,0,0,0.65);'));
    assert.ok(css.includes('--label-tracking-wide: 0.12em;'));
    assert.ok(css.includes('--accent: #5AA8E6;'));
    assert.ok(css.includes('--ok-text: #9EF5AC;'));
  });
  it('emits structural tokens', () => {
    assert.ok(css.includes('--r-md: 6px;'));
    assert.ok(css.includes('--r-xl: 10px;'));
    assert.ok(css.includes('--r-bot: 6px;'));
    assert.ok(css.includes('--rail-w: 56px;'));
    assert.ok(css.includes('--panel-h: 4rem;'));
    assert.ok(css.includes('--focus-ring: 2px solid var(--accent);'));
    assert.ok(css.includes('--font-mono: "JetBrains Mono Variable"'));
  });
  it('emits the type scale in rem, never px', () => {
    assert.ok(css.includes('--text-micro: 0.625rem;'));
    assert.ok(css.includes('--text-base: 0.84375rem;'));
    assert.ok(css.includes('--text-xl: 1.375rem;'));
    assert.doesNotMatch(css, /--text-[a-z]+:\s*[\d.]+px;/);
  });
  it('emits the boxes around that text in rem, and the resizable panes in px', () => {
    assert.ok(css.includes('--topbar-h: 2.75rem;'));
    assert.ok(css.includes('--bottombar-h: 1.625rem;'));
    assert.ok(css.includes('--channel-header-h: 2.75rem;'));
    assert.ok(css.includes('--bar-h: 2.75rem;'));
    assert.ok(css.includes('--row-h: 1.75rem;'));
    assert.ok(css.includes('--row-h-sub: 1.625rem;'));
    assert.ok(css.includes('--row-h-2: 2.75rem;'));
    assert.ok(css.includes('--list-gap: 0.0625rem;'));
    assert.ok(css.includes('--rail-tile: 38px;'));
    assert.ok(css.includes('--slot-w: 32px;'));
    assert.match(css, /\[data-density="cozy"\]\s*{[^}]*--avatar-size:\s*2\.25rem;/);
    assert.ok(css.includes('--sidebar-w: 244px;'));
    assert.ok(css.includes('--thread-w: 340px;'));
    assert.doesNotMatch(css, /--(topbar-h|bottombar-h|channel-header-h|row-pad-[xy]|row-gap|group-gap|avatar-size):\s*[\d.]+px;/);
  });
});

import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
it('committed design/tokens.css equals renderCss()', () => {
  const dist = join(dirname(fileURLToPath(import.meta.url)), 'tokens.css');
  assert.strictEqual(readFileSync(dist, 'utf8'), renderCss());
});
