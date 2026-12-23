import { describe, expect, it } from 'vitest';
import { protocolVersion } from 'livekit-client';

// dillad's /rtc gate admits a closed list of LiveKit signalling protocols (ClientProtocols in
// internal/sfu/rtcjoin.go), because LiveKit labels metric series with the number a client sends.
// livekit-client sends `protocolVersion` (src/version.ts): 18 as of 2.26.3, the same as the GPUI
// desktop (RustClientProtocol). This pins exactly 18 on purpose: a livekit-client bump that
// changes it fails here, and the gate must be updated with it before any call is refused at /rtc.
describe('the LiveKit signalling protocol', () => {
  it('is exactly 18, which the /rtc gate admits (internal/sfu/rtcjoin.go ClientProtocols)', () => {
    expect(protocolVersion).toBe(18);
  });
});
