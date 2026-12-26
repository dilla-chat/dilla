//! The mute switch over a call's changing microphone tracks and its speaker: whichever comes first, the press or the
//! track (or the speaker), both end in the state the person asked for last.

use super::*;
use crate::devices::{DeviceList, InputSink, OnLost, OutputSource, Running};

/// A microphone track as a call makes it, in the runtime a call has.
fn track() -> (tokio::runtime::Runtime, LocalAudioTrack) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let _in = rt.enter();
    let track =
        LocalAudioTrack::create_audio_track("microphone", RtcAudioSource::Native(native_source()));
    drop(_in);
    (rt, track)
}

/// The publish read the switch while it was open, and the mute came before the publish returned.
#[test]
fn a_mute_made_while_a_track_is_published_is_on_it_once_attached() {
    let (rt, track) = track();
    let _in = rt.enter();
    let switch = MuteSwitch::new(false, false);
    switch.set_muted(true);
    assert!(!track.is_muted(), "not attached yet");
    switch.attach_track(track.clone());
    assert!(track.is_muted() && !track.is_enabled());
    assert!(switch.is_muted());
}

/// The publish muted the track, and the unmute came before the publish returned: the person is not left silent.
#[test]
fn an_unmute_made_while_a_track_is_published_is_on_it_once_attached() {
    let (rt, track) = track();
    let _in = rt.enter();
    let switch = MuteSwitch::new(true, false);
    track.mute();
    switch.set_muted(false);
    switch.attach_track(track.clone());
    assert!(!track.is_muted() && track.is_enabled());
    assert!(!switch.is_muted());
}

/// A mute during a join: there is no track, and the frames are silence already.
#[test]
fn a_mute_with_no_track_covers_the_feeders_frames() {
    let switch = MuteSwitch::new(false, false);
    let feeder = switch.feeder();
    assert!(!feeder.covers(Some(Instant::now())), "open");
    switch.set_muted(true);
    assert!(feeder.covers(Some(Instant::now())));
}

/// A deafen during a join, before the speaker is open.
#[test]
fn a_deafen_before_the_speaker_is_there_applies_when_it_is() {
    let switch = MuteSwitch::new(false, false);
    switch.set_deafened(true);
    let sink = PlayoutSink::default();
    switch.attach_speaker(sink.clone());
    let played = || {
        let mut out = [0i16; FRAME_SAMPLES];
        Playback::default().frame(&sink, "aa:1", &[12_000; FRAME_SAMPLES], || true);
        sink.mix(&mut out);
        out
    };
    assert_eq!(played(), [0; FRAME_SAMPLES], "deafened: silence");
    switch.set_deafened(false);
    assert_ne!(played(), [0; FRAME_SAMPLES], "undeafened: it plays");
}

/// The switch outlives its call: once the call has ended, a press no longer reaches the call's track, and the switch
/// keeps neither the track (and with it the sender) nor the speaker's mix alive.
#[test]
fn a_switch_lets_go_of_an_ended_calls_track() {
    let (rt, track) = track();
    let _in = rt.enter();
    let switch = MuteSwitch::new(false, false);
    switch.attach_track(track.clone());
    assert!(switch.track_id().is_some());
    switch.detach();
    assert!(switch.track_id().is_none());
    switch.set_muted(true);
    assert!(switch.is_muted() && !track.is_muted());
}

/// A closed switch is muted for good, for the feeder and for the track it has or gets: no press and no publish that comes
/// late opens it. It needs no runtime, as a call may be dropped anywhere.
#[test]
fn a_closed_switch_never_opens() {
    let (rt, track) = track();
    let switch = MuteSwitch::new(false, false);
    {
        let _in = rt.enter();
        switch.attach_track(track.clone());
    }
    let feeder = switch.feeder();
    switch.close();
    assert!(switch.is_muted() && feeder.covers(Some(Instant::now())));
    assert!(!track.is_enabled());
    let _in = rt.enter();
    switch.set_muted(false);
    assert!(switch.is_muted() && feeder.covers(Some(Instant::now())));
    assert!(!track.is_enabled());
    track.enable();
    switch.attach_track(track.clone());
    assert!(!track.is_enabled(), "published late");
}

/// A join whose microphone the instance refused ends its own attempt; the retry is given the same switch and still opens
/// with it.
#[test]
fn a_failed_join_closes_no_switch_its_retry_uses() {
    let switch = MuteSwitch::new(false, false);
    let mut attempts = switch.clone();
    attempts.let_go();
    attempts.close();
    assert!(attempts.is_muted());
    assert!(!switch.is_muted());
    switch.set_muted(true);
    switch.set_muted(false);
    assert!(!switch.is_muted());
}

/// The SDK's publish ends with the track's audio enabled, also when it was published muted: attached to a muted switch it
/// is silent by itself, not only by the feeder's silence, and an unmute opens it whole.
#[test]
fn a_track_published_muted_is_disabled_once_attached_and_opens_with_the_switch() {
    let (rt, track) = track();
    let _in = rt.enter();
    let switch = MuteSwitch::new(true, false);
    track.mute();
    track.enable();
    assert!(
        track.is_muted() && track.is_enabled(),
        "as a publish leaves it"
    );
    switch.attach_track(track.clone());
    assert!(track.is_muted() && !track.is_enabled());
    switch.set_muted(false);
    assert!(!track.is_muted() && track.is_enabled());
}

/// An open switch leaves a track open, and opens one whose audio is off though it is not muted.
#[test]
fn a_track_attached_to_an_open_switch_is_enabled() {
    let (rt, track) = track();
    let _in = rt.enter();
    let switch = MuteSwitch::new(false, false);
    track.enable();
    switch.attach_track(track.clone());
    assert!(!track.is_muted() && track.is_enabled());
    track.disable();
    switch.attach_track(track.clone());
    assert!(!track.is_muted() && track.is_enabled());
}

/// A machine with no device, which notes whether the switch had the speaker when the microphone was asked for.
struct NoDevice(MuteSwitch, AtomicBool);

impl AudioHost for NoDevice {
    fn list(&self) -> DeviceList {
        DeviceList::default()
    }

    fn open_input(
        &self,
        _: Option<&DeviceId>,
        _: InputSink,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        self.1
            .store(self.0.state().speaker.is_some(), Ordering::SeqCst);
        Err(MediaError::Audio("no microphone".into()))
    }

    fn open_output(
        &self,
        _: Option<&DeviceId>,
        _: OutputSource,
        _: OnLost,
    ) -> Result<Box<dyn Running>, MediaError> {
        Err(MediaError::Audio("no speaker".into()))
    }
}

/// A join that fails between the speaker and the call (here the microphone, before any room): the switch, which its
/// retry shares, keeps nothing of it.
#[test]
fn a_join_that_fails_before_the_call_lets_go_of_its_speaker() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let switch = MuteSwitch::new(false, false);
    let host = Arc::new(NoDevice(switch.clone(), AtomicBool::new(false)));
    let feed = crate::EpochFeed::new();
    feed.publish(crate::MediaEpoch {
        epoch: 1,
        base_key: Zeroizing::new([7; 16]),
        roster: vec![(0, [1; 16])],
        own_leaf: 0,
    });
    let joined = rt.block_on(Call::join_on(
        LiveKitToken {
            url: String::new(),
            token: Zeroizing::new(String::new()),
            ice_servers: Vec::new(),
        },
        feed,
        CallOptions {
            switch: switch.clone(),
            ..CallOptions::default()
        },
        host.clone(),
    ));
    assert!(matches!(joined, Err(MediaError::Audio(_))));
    assert!(host.1.load(Ordering::SeqCst), "the speaker was attached");
    assert!(switch.state().speaker.is_none(), "and let go of");
}

/// The SDK publishes the attached track again after a full reconnect and enables its audio. `tell` stands for the event's
/// publication: what the SFU is told.
#[test]
fn a_track_the_sdk_republished_is_brought_back_to_the_switch() {
    let (rt, track) = track();
    let _in = rt.enter();
    let told = std::cell::RefCell::new(Vec::new());
    let republished = |switch: &MuteSwitch| {
        switch.republished(&track, |muted| told.borrow_mut().push(muted));
    };

    let switch = MuteSwitch::new(true, false);
    switch.attach_track(track.clone());
    track.enable();
    republished(&switch);
    assert!(track.is_muted() && !track.is_enabled(), "muted");
    assert_eq!(told.take(), [true]);

    let switch = MuteSwitch::new(false, false);
    switch.attach_track(track.clone());
    track.enable();
    republished(&switch);
    assert!(!track.is_muted() && track.is_enabled(), "open");
    assert_eq!(told.take(), [false], "told, though nothing changed");
}

/// A press during the SDK's republish: it reaches the track, whose audio the publish then enables, and not the SFU, which
/// holds the state from before it. The press is what both end on.
#[test]
fn a_press_during_the_sdks_republish_is_what_the_track_and_the_sfu_end_on() {
    let (rt, track) = track();
    let _in = rt.enter();
    let switch = MuteSwitch::new(false, false);
    switch.attach_track(track.clone());
    for muted in [true, false] {
        switch.set_muted(muted);
        track.enable();
        let mut told = None;
        switch.republished(&track, |muted| told = Some(muted));
        assert_eq!((track.is_muted(), track.is_enabled()), (muted, !muted));
        assert_eq!(told, Some(muted));
    }
}
