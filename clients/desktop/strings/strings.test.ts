import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('the copy rules', () => {
  const values = Object.entries<string>(en);
  it('has no empty value and only one-word placeholders', () => {
    for (const [key, value] of values) {
      assert.notStrictEqual(value.trim(), '', key);
      for (const m of value.matchAll(/\{([^}]*)\}/g)) assert.match(m[1], /^[a-zA-Z]+$/, key);
    }
  });
  it('never exclaims and never reassures', () => {
    for (const [key, value] of values) {
      // Wave B task 3b: "somewhere safe" is the prototype's instruction where to keep a key or codes (its check-box labels),
      // not a claim about dilla; any other "safe" still fails.
      assert.doesNotMatch(value.replace(/\bsomewhere safe\b/g, ''), /!|\bsecure\b|\bsafe\b|\bprotected\b|\u{1F512}/iu, key);
    }
  });
  it('keeps the boot truth rule of L-COPY-01 and names the dialog close button', () => {
    assert.strictEqual(en['boot.revoked.detail'], 'Your account no longer accepts this browser. Ask the host if you did not expect this. To start over here, clear this site’s data in the browser’s settings.');
    assert.doesNotMatch(en['boot.storeLost.detail'], /recovery/i);
    assert.strictEqual(en['dialog.close'], 'Close');
  });
  // Wave B task 3b (Jonas, "match the prototype"): the key step says it in the prototype's words; the loss paragraph and
  // the "What this browser keeps" step are gone.
  it('says what the recovery key does now, in the words of the prototype (L-COPY-02, task 3b)', () => {
    assert.strictEqual(en['onboarding.keys.body'], 'Shown once. You need it to add another browser.');
    assert.deepStrictEqual(Object.keys(en).filter(k => k.startsWith('onboarding.browser.') || k === 'onboarding.keys.loss'), []);
    assert.strictEqual(en['signin.done.body'], 'This browser is now one of your devices.');
    assert.strictEqual(en['signin.step'], 'Sign in · step {n} of {total}');
    assert.strictEqual(en['signin.error.totpFailed'], 'That code did not work. Sign in again with a fresh code.');
    assert.strictEqual(en['signin.error.required'], 'Fill in this field.');
    assert.strictEqual(en['signin.error.evicted'], 'Someone else is signing in to this account. Change your password from a device you still have, or ask the operator.');
    assert.strictEqual((Object.keys(en).filter(k => k.startsWith('signin.'))).length, 37);
  });
  // Flow 03 as task 15 froze it (L-COPY-02): the count line has two forms, `devices.cap.one` and `devices.cap.other`, in
  // place of the one `devices.cap`, so the settings rows are 62; the two buttons under the list are lower-case chrome.
  it('names settings in lower case in the chrome and sentence case on its surfaces (Q14)', () => {
    for (const k of ['settings.nav.devices', 'settings.nav.notifications', 'settings.nav.appearance', 'devices.revoke', 'devices.rename', 'devices.refresh',
      'devices.signOut', 'devices.forget', 'notify.channel.default', 'notify.mute', 'appearance.theme.contrast',
      'notify.permission.label', 'notify.permission.ask', 'notify.default.label', 'appearance.theme.label'] as const) assert.match(en[k], /^[A-Z#]/, k); // Signal task 10: sentence case
    for (const k of ['settings.title', 'devices.title', 'devices.revokeTitle', 'devices.removeUnlistedTitle', 'devices.signOutTitle',
      'devices.forgetTitle', 'devices.keyLabel', 'notify.title', 'appearance.title', 'notify.channels.title'] as const) assert.match(en[k], /^[A-Z]/, k);
    assert.strictEqual(en['notify.title.channel'], '#{channel} · {server}');
    assert.strictEqual(en['devices.cap.other'], '{n} devices');
    assert.strictEqual(en['devices.cap.one'], 'One device');
    // EOD E7: a device can be named; the body says who can read the name.
    assert.strictEqual(en['devices.renameBody'], 'The server can change it, so check a device by its id before you remove it.');
    assert.strictEqual(en['devices.renameSuggestion'], '{browser} on {os}');
    assert.strictEqual(en['settings.error.other'], 'That did not work ({code}). Try again.');
    // BACKUPS-RECOVERY-04 adds devices.rootMismatch.
    assert.strictEqual(en['devices.rootMismatch'], 'The recovery data stored for this account on {instance} is not this account’s. Your recovery key will not work until the people who run this host reset it. Keep the devices you have signed in.');
    // Flow 15 (change password) adds 23: settings.password.*.
    // Flow 06 (web-3) adds 19: settings.nav.voice, settings.voice.* (15), settings.notify.sounds and settings.sound.voice / .ring.
    // Honest labels (2026-12-24) drops the 29 keys nothing reads: eleven notify.*, three appearance.theme.* and fifteen settings.voice.* (the browser's noise suppression notes among them).
    // The small client wins (2026-12-25) drop settings.voice.outputUnsupported, a browser's output limit.
    // Quiet failures (2026-12-29) adds settings.password.error.already, .noAnswer and .unsure, what became of a password (+3).
    assert.strictEqual((Object.keys(en).filter(k => /^(settings|devices|notify|appearance)\./.test(k))).length, 136); // live bug T9 adds notify.voice.hint and notify.ring.hint; 2026-11-04 adds the five devices.platform.* (the own device's informational platform tag); wave B Task 5 adds devices.removed and devices.unnamed; fix round 2 adds devices.subOwn and devices.subOther; flow 17 adds settings.nav.profile, EOD E7 adds six devices.rename*, web3.12.1 devices.renameServerReads; Signal task 10 fix round 1 adds the twelve notify.* of the prototype's rows and drops settings.voice.automaticBeta; task 10b drops the nine strings of the record-and-play test and the input meter (Let's check is signalSettings.voice.*)
    assert.ok(!Object.keys(en).includes('devices.error.other'));
    assert.ok(!Object.keys(en).includes('devices.cap'));
  });
  it('has no copy of the browser client\'s tab hand-over (flow 05, "other tab")', () => {
    assert.deepStrictEqual(Object.keys(en).filter(k => k.startsWith('tabs.')), []);
  });
  it('keeps the shell chrome in lower case and names badges by count (L-COPY-02)', () => {
    for (const k of ['shell.rail.settings', 'shell.tabs.label', 'shell.tabs.channels', 'shell.tabs.dms', 'shell.dms.label', 'shell.dms.empty',
      'shell.dms.new', 'shell.dms.open', 'shell.status.devices', 'shell.dm.log', 'shell.dm.composer'] as const) assert.match(en[k], /^[a-z]/, k);
    assert.strictEqual(en['shell.channels.rowLabel'], '{name}, unread {unread}, mentions {mentions}');
    assert.strictEqual(en['shell.channels.rowLabelMuted'], '{name}, muted, mentions {mentions}');
    assert.strictEqual(en['shell.rail.itemLabel'], '{name}, unread {unread}, mentions {mentions}');
    assert.strictEqual(en['shell.dm.log'], 'messages with {name}');
    // Pre-flight ruling (rows 1.10, loop note 15): `@` before the name, so the composer keeps the name's case (web-1's label rule).
    assert.strictEqual(en['shell.dm.composer'], 'message @{name}');
    // Flow 07 and 04 add the start-server, empty-DM, empty-log and GIF copy; Bot moderation adds recovery copy.
    // The later GIF attachment label adds one more shell key.
    // Task 6b fix round 1 (Ruling Z): the DM header topic adds shell.dm.topic, topicGroup and you.
    // Task 7 (Signal §5.5, §6.4, §6.8): the toolbar's "more", the code block's four, the composer's five, the welcome's three
    // and the tray's remove tooltip. shell.composer.attach is the prototype's sentence-case tooltip (fix round 1).
    // Task 11: the DM composer's placeholder, the prototype's 'Message {name}' (the label keeps 'message @{name}').
    assert.strictEqual(en['shell.dm.placeholder'], 'Message {name}');
    // Task 11 (Jonas, Q2): the DM list's head: shell.dms.title, section, online and count.
    // Bot v2 final review M5: shell.banner.instanceTooOld, the banner for a server older than this client.
    // GUI-gaps Task 13 (Jonas 2026-11-19): shell.channels.markRead, the desktop row menu's "Mark as read" (the web has no such item).
    // Desktop polish 2 (Jonas-approved copy): shell.banner.unreachable, the banner for a server that cannot be reached.
    // Batch 4 (Task 8) adds shell.message.markUnread and the four shell.dms.* group keys.
    // Releases/reactions Task 2 adds the eight shell.message.reactors/reactedWith/reactorYou/reactionWho keys.
    // Releases task 10 adds the five shell.message.heading/list/cell/namedLink keys (reading markdown aloud).
    // Desktop alpha.32 adds shell.composer.channels and shell.composer.channelsTitle, the `#` channel list in the composer.
    // The emoji picker (2026-12-16) drops the 33 shell.emoji.* keys (the fixed 32 reactions and the grid's label): emoji.ts names every emoji.
    // The after-reset batch (2026-12-21) adds shell.log.waiting, the log's line while it waits for the connection.
    // The winter follow-ups (2026-12-24) add shell.pins.loading and shell.pins.failed (+2).
    // Honest labels (2026-12-24) drops the 32 shell.* keys nothing reads (the web client's status bar, sidebar and channel-open states among them).
    // Honest labels Task 9 adds shell.banner.unavailable, a command the server cannot do right now (503 E_UNAVAILABLE).
    // Moderation that works Task 2 adds shell.moderation.refused{NotAllowed,Gone,Other}, why the server refused a removal (+3).
    // Its final review adds shell.moderation.refusedClock, a removal this device refuses itself (+1).
    // The reader's rule for a removal a device cannot check adds shell.message.deletedUnverified, shell.log.feedRefused,
    // shell.log.feedInvalid and shell.banner.channelUnavailable (+4).
    // Quiet failures (2026-12-29) adds shell.send.textBack, .placeGone and .filesGone, the notices of a refused message (+3).
    // Files that could not be cleaned (Claude Design 2026-12-29, B6) adds shell.tray.notCleaned and .notCleanedMany (+2).
    // Waiting to be let back in (Claude Design 2026-12-29, A3) adds shell.composer.unavailable (+1).
    // Removing one file adds shell.moderation.refusedNotTheAuthors and refusedShownElsewhere (+2).
    // The reports queue adds shell.attachment.gone and shell.attachment.notSaved, in place of a code on the screen (+2).
    // The removal dialog in Signal adds thirteen shell.moderation.*: its two titles, what becomes of the files, the copies,
    // the reason's name, placeholder, counts, rule and two hints, and that the message is shown here only.
    // Its review adds shell.moderation.reason.noLog, changed and changed.waiting, and shell.message.caseNotFound, for a
    // case in the moderation log whose message is not in the conversation (+4).
    // Removing one file in the app adds the fifteen shell.moderation.* that say "file", twelve shell.attachment.* (its menu and
    // what stands in place of the files that are gone) and three shell.lightbox.* (+30).
    // Who removed a message adds shell.message.deletedByModerator, replyDeletedByModerator and replyDeletedUnverified (+3);
    // and why files are not shown shell.attachment.checking.many and shell.lightbox.gone.unchecked (+2).
    // The words of the design return for the removal dialog add nine shell.moderation.* and shell.lightbox.unshown, and take
    // the two counts in bytes and six results away (+1).
    // Its second return adds eight shell.moderation.*: the rows for files, reasons nobody can confirm, and Dismiss (+8).
    // A direct message with a deleted account adds shell.composer.accountDeleted (+1).
    // A reply to a blocked person's message adds shell.message.replyBlocked (+1).
    assert.strictEqual((Object.keys(en).filter(k => k.startsWith('shell.'))).length, 274);
  });
  it('holds the conversation copy of L-COPY-03: chrome lower case, dialogs and refusals sentence case', () => {
    assert.strictEqual((Object.keys(en).filter(k => k.startsWith('shell.emoji.'))).length, 0);
    for (const k of ['shell.message.toolbar', 'shell.message.react', 'shell.message.edited', 'shell.message.replyJump', 'shell.message.saving',
      'shell.edit.label', 'shell.edit.hint', 'shell.composer.mentions', 'shell.pins.open',
      'shell.pins.by', 'shell.tray.label', 'shell.tray.ready', 'shell.attachment.open', 'shell.attachment.unnamed'] as const) {
      assert.match(en[k], /^[a-z]/, k);
    }
    for (const k of ['shell.delete.title', 'shell.delete.body', 'shell.delete.confirm', 'shell.delete.cancel', 'shell.pins.title', 'shell.pins.titleDm',
      'shell.pins.empty', 'shell.pins.loading', 'shell.pins.failed', 'shell.pins.close', 'shell.drop.title', 'shell.drop.body', 'shell.tray.tooMany', 'shell.tray.notReady',
      'shell.lightbox.close', 'shell.lightbox.save', 'shell.lightbox.previous', 'shell.lightbox.next', 'shell.message.replyNotLoaded', 'shell.tray.failedHint', 'shell.message.attachmentGone'] as const) {
      assert.match(en[k], /^[A-Z]/, k);
    }
    assert.strictEqual(en['shell.message.reaction'], '{name}, {count}');
    assert.strictEqual(en['shell.delete.body'], 'It is removed for everyone in this conversation, with its reactions and files. Copies someone already saved stay with them. This cannot be undone.');
    assert.strictEqual(en['shell.message.replyMissing'], 'the original message cannot be shown here');
    assert.strictEqual(en['shell.tray.failedHint'], 'Remove it and attach it again.');
    assert.strictEqual(en['shell.message.attachmentGone'], 'A file of this message is no longer on the server. Discard it and attach the file again.');
    assert.ok(!Object.keys(en).includes('shell.composer.mentionHere'));
    assert.strictEqual(en['shell.drop.body'], 'Up to 10 files, 25 MB each.');
    assert.strictEqual(en['shell.tray.overLimitToast'], 'Files over 25 MB can’t be sent from a browser');
    assert.ok(!Object.keys(en).includes('shell.tray.tooLarge'));
    assert.strictEqual(en['shell.tray.notCleaned'], 'Dilla could not take the place, camera and date out of this file. They may still be in it.');
    assert.strictEqual(en['shell.tray.notCleanedMany'], 'Dilla could not take the place, camera and date out of {n} of these files: {names}. They may still be in them.');
    assert.strictEqual(en['conversation.waitingRejoin.field'], 'You can write here again once this device is let back in.');
    assert.strictEqual(en['startup.dataFolderMissing.where'], 'Your profile is kept in a folder that is not there right now:');
    assert.strictEqual(en['shell.pins.by'], 'pinned by {name}');
  });

});

describe('flow 06 (L-COPY-05)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/06-voice.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  // The flow still lists what only the browser client showed (its voice support, autoplay and tab-sound notices, its
  // output and input limits, its participants' tag). That client is removed, so its copy is not in the table.
  const browserOnly: readonly string[] = ['voice.audioBlocked', 'voice.audioStart', 'voice.shareAudio.none.unsupported',
    'voice.shareAudio.none.tabOnly', 'voice.shareAudio.none.tabOrSystem', 'voice.unsupported.title', 'voice.unsupported.body',
    'voice.tag.web', 'settings.voice.outputUnsupported', 'signalSettings.voice.stageUnsupported'];
  it('strings: every flow-06 copy key equals en.ts byte for byte, but the browser client\'s are gone', () => {
    assert.ok(pairs.length >= 98);
    const table = en as Readonly<Record<string, string>>;
    for (const [key, value] of pairs) assert.strictEqual(table[key], browserOnly.includes(key) ? undefined : value, key);
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
  });
  it('late rejoin (2026-10-21): a device gone longer than the AFK timeout is told it left, and the flow lists the line', () => {
    assert.strictEqual(en['voice.leftWhileAway'], 'You left the call while away.');
    assert.strictEqual(pairs.find(([k]) => k === 'voice.leftWhileAway')?.[1], 'You left the call while away.');
  });
  it('names the joined voice row for assistive technology (MP6)', () => {
    assert.strictEqual(en['voice.row.joined'], 'connected');
  });
  it('fills each placeholder the flow names and keeps chrome lower case', () => {
    assert.strictEqual((en['voice.paused'].match(/\{name\}/g)).length, 2);
    for (const k of ['voice.join', 'voice.mute', 'voice.leave', 'call.ring.answer', 'call.ring.decline', 'media.save'] as const) assert.match(en[k], /^[a-z]/, k);
    // Signal task 10: the settings chrome is sentence case.
    for (const k of ['settings.nav.voice', 'settings.notify.sounds', 'settings.sound.voice', 'settings.sound.ring'] as const) assert.match(en[k], /^[A-Z]/, k);
  });
  it('MP5: the dock names the channel and shows ping and rates; the flow lists the eight keys, and "voice connected" is gone', () => {
    const table = en as Readonly<Record<string, string>>;
    const expected = {
      'voice.dock.ping': '{ms} ms', 'voice.dock.pingSub': '<1 ms', 'voice.dock.pingNone': '— ms', 'voice.dock.rate': '↑ {up} ↓ {down} kb/s',
      'voice.dock.stats': 'Ping {ms} milliseconds, {quality}. Sending {up}, receiving {down} kilobits per second.',
      'voice.dock.quality.good': 'good', 'voice.dock.quality.poor': 'poor', 'voice.dock.quality.bad': 'bad',
    };
    for (const [key, value] of Object.entries(expected)) {
      assert.strictEqual(table[key], value, key);
      assert.strictEqual(pairs.find(([k]) => k === key)?.[1], value, `${key} in flow 06`);
    }
    assert.strictEqual(table['layout.dock.connected'], undefined);
    // The voice panel spec (2026-12-12) brings `voice.dock.connected` back as the panel's "Voice connected" label; the
    // lower-case MP5 sentence stays gone.
    assert.ok(!Object.values(table).includes('voice connected'));
  });
  it('voice panel 2026-12-12: the panel\'s copy', () => {
    const table = en as Readonly<Record<string, string>>;
    const expected = {
      'voice.dock.connecting': 'Connecting…',
      'voice.dock.connected': 'Voice connected',
      'voice.dock.weak': 'Weak connection',
      'voice.dock.bad': 'Bad connection',
      'voice.dock.pausedLabel': 'Call paused',
      'voice.dock.where': '{place} · {ping}',
      'voice.dock.noise': 'noise suppression',
      'voice.dock.details.ping': 'Ping',
      'voice.dock.details.upload': 'Upload',
      'voice.dock.details.download': 'Download',
      'voice.dock.details.loss': 'Packet loss',
      'voice.dock.details.kbps': '{kbps} kb/s',
      'voice.dock.details.lossValue': '{pct} %',
      'voice.announce.connecting': 'Connecting to {where}.',
      'voice.announce.connected': 'Voice connected.',
      'voice.announce.weak': 'Weak connection.',
      'voice.announce.bad': 'Bad connection.',
      'voice.announce.paused': 'Call paused.',
    };
    for (const [key, value] of Object.entries(expected)) assert.strictEqual(table[key], value, key);
    // R10: the ping suffix is the line with an empty place, so the place comes first.
    assert.ok(table['voice.dock.where'].startsWith('{place}'));
  });
});

describe('flow 07 (v0.1.0-web3.1, the create flow)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/07-create.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-07 copy key equals en.ts byte for byte, and every new key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
    const listed = new Set(pairs.map(([key]) => key));
    const added = Object.keys(en).filter(k => /^(create|invite)\./.test(k) || ['shell.noServer.create', 'shell.noServer.body',
      'shell.noServer.action', 'shell.dms.noServer', 'shell.dms.alone'].includes(k));
    assert.deepStrictEqual(added.filter(k => !listed.has(k)), []);
  });
  it('names the invite constants in the Copy table and keeps the chrome lower case', () => {
    assert.ok(copy.includes('`INVITE_MAX_USES=10`'));
    assert.ok(copy.includes('`INVITE_TTL_DAYS=7`'));
    assert.strictEqual(en['invite.copied'], 'Invite link copied.');
    for (const k of ['create.rail.new', 'create.rail.newLabel', 'create.rail.join', 'create.channel.open', 'create.channel.button',
      'invite.open', 'invite.copy', 'create.channel.text', 'create.channel.voice', 'create.actions'] as const) assert.match(en[k], /^[a-z]/, k);
  });
});

describe('flow 08 (v0.1.0-web3.4, server admin and moderation)', () => {
  it('keeps the admin and members chrome lower case', () => {
    // Task 9 (Rulings T/AA): the members head and the card's Message follow the prototype's case.
    for (const k of ['members.menu.compare', 'members.menu.kick', 'members.menu.ban',
      'admin.open', 'admin.nav.overview', 'admin.nav.channels', 'admin.nav.invites', 'admin.nav.bans', 'admin.nav.delete', 'admin.nav.leave', 'admin.nav.transfer',
      'admin.channels.edit', 'admin.channels.up', 'admin.channels.down', 'admin.channels.delete', 'admin.channels.newCategory',
      'admin.invites.new', 'admin.invites.revoke',
      'admin.bans.unban',
      'admin.leave.open', 'admin.channel.open',
      'invite.options'] as const) assert.match(en[k], /^[a-z]/, k);
  });
});
