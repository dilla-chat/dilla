// I1 against the real livekit-client 2.26.3 Room (it constructs under Node; nothing connects): the options joinCall
// builds make Room use the dilla manager, whatever the caller passes, and assertDillaManager refuses any other Room.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { Room } from 'livekit-client';
import { assertDillaManager, dillaRoomOptions } from '../src/connect';
import { DATA_CHANNEL_ERROR, DillaE2EEManager } from '../src/manager';

class FakeWorker extends EventTarget {
  postMessage(): void {}
  terminate(): void {}
}

const manager = (): DillaE2EEManager => new DillaE2EEManager(new FakeWorker() as unknown as Worker, { initTimeoutMs: 60_000 });

describe('the real Room uses the dilla manager (I1)', () => {
  it('with dillaRoomOptions, even when the caller passes encryption, e2ee or frameMetadata', () => {
    const m = manager();
    const other = manager();
    const room = new Room(dillaRoomOptions(m, { encryption: { e2eeManager: other }, e2ee: { e2eeManager: other }, frameMetadata: {} } as never));
    expect(room.hasE2EESetup).toBe(true);
    expect(() => assertDillaManager(room, m)).not.toThrow();
    expect(() => assertDillaManager(room, other)).toThrow('E_E2EE_REQUIRED');
    expect(m.isDataChannelEncryptionEnabled).toBe(false);
  });

  it('the real Room and LocalParticipant never see preConnectBuffer or frame metadata in publishDefaults (N1)', () => {
    const m = manager();
    const room = new Room(dillaRoomOptions(m, {
      publishDefaults: { preConnectBuffer: true, frameMetadata: { userTimestamp: true }, packetTrailer: { userTimestamp: true } },
    } as never));
    // LocalParticipant merges roomOptions.publishDefaults under every publish (publishTrack, publishOptionsFor,
    // preparePublication).
    const lpDefaults = (room.localParticipant as unknown as { roomOptions: typeof room.options }).roomOptions.publishDefaults;
    for (const pd of [room.options.publishDefaults, lpDefaults]) {
      expect(pd?.preConnectBuffer).toBe(false);
      expect(pd).not.toHaveProperty('frameMetadata');
      expect(pd).not.toHaveProperty('packetTrailer');
      expect(pd?.red).toBe(false);
      expect(pd?.backupCodec).toBe(false);
    }
  });

  it('a Room without the dilla manager is refused; `encryption:` cannot even construct one around it', () => {
    const m = manager();
    expect(() => assertDillaManager(new Room({}), m)).toThrow('E_E2EE_REQUIRED');
    // livekit-client 2.26.3's e2ee extension assigns isDataChannelEncryptionEnabled = !room.options.e2ee (true with
    // `encryption:` alone); the setter refuses true.
    expect(() => new Room({ encryption: { e2eeManager: m } })).toThrow(DATA_CHANNEL_ERROR);
  });

  // N1: livekit-client 2.26.3's prepared publications start a pre-connect recorder in
  // PreparedPublicationState.attachTrack and can put media on a reserved sender before LocalSenderCreated. Neither
  // happens with a manager: LocalParticipant.preparePublication's `eligible` (stored as canReserve) requires
  // !slots.e2eeManager, so the publication falls back to createSender and the manager sees LocalSenderCreated first.
  describe('prepared publications never reserve a sender with the dilla manager (N1)', () => {
    afterEach(() => vi.unstubAllGlobals());
    const prepare = (room: Room): { canReserve: boolean; cancel: () => Promise<void> } =>
      (room.localParticipant as unknown as { preparePublication: (o: object, release: () => void) => { canReserve: boolean; cancel: () => Promise<void> } })
        .preparePublication({ source: 'microphone', publishOptions: { preConnectBuffer: true } }, () => undefined);

    it('canReserve is false with the dilla manager and true without one (the stand-in codec support works)', async () => {
      vi.stubGlobal('RTCRtpSender', { getCapabilities: () => ({ codecs: [{ mimeType: 'audio/opus' }] }) });
      const withManager = prepare(new Room(dillaRoomOptions(manager())));
      const without = prepare(new Room({}));
      expect(withManager.canReserve).toBe(false);
      expect(without.canReserve).toBe(true);
      await Promise.all([withManager.cancel(), without.cancel()]).catch(() => undefined);
    });
  });
});
