//! Which preview a clip read starts: the reads run beside each other on the background executor, and only the newest press
//! still wanted plays. The executor's order is drawn from the test's seed, so each test runs over several.
//!
//! The calls are made as the handlers make them, in one turn of the UI thread, so every read is still pending when the
//! next call comes.

use super::*;
use dilla_client::calls::CallPhase;
use dilla_client::state::voice::OwnCall;
use gpui::{TestAppContext, VisualTestContext};

const FIRST: AssetId = AssetId([1; 16]);
const SECOND: AssetId = AssetId([2; 16]);
/// Not on this device.
const MISSING: AssetId = AssetId([9; 16]);

fn in_call(call: u8) -> Arc<AppState> {
    let mut s = AppState::default();
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        community: Some(CommunityId([1; 16])),
        call_id: Some([call; 16]),
        ..OwnCall::default()
    };
    Arc::new(s)
}

/// A window in call 1 whose clips are as many samples long as their asset's first byte.
fn rig(cx: &mut TestAppContext) -> (&mut VisualTestContext, WindowId, Rc<TestSounds>) {
    cx.update(crate::install);
    let vcx = cx.add_empty_window();
    let sounds = Rc::new(TestSounds::default());
    *sounds.clips.borrow_mut() =
        Arc::new(|a| (a != MISSING).then(|| Arc::from(vec![1i16; usize::from(a.0[0])])));
    let test = sounds.clone();
    let w = vcx.update(|window, cx| {
        let w = voice::wid(window);
        voice::sync(w, in_call(1), None, cx);
        set_test_sounds(w, test, cx);
        w
    });
    vcx.run_until_parked();
    (vcx, w, sounds)
}

/// The previews that started, by their clip's length.
fn started(sounds: &TestSounds) -> Vec<usize> {
    let ops = sounds.ops.borrow();
    ops.iter()
        .filter_map(|op| match op {
            Op::PreviewStarted(n) => Some(*n),
            _ => None,
        })
        .collect()
}

#[gpui::test(iterations = 10)]
fn a_newer_preview_press_wins_over_a_pending_read(cx: &mut TestAppContext) {
    let (vcx, w, sounds) = rig(cx);
    vcx.update(|_, cx| {
        preview_sound(w, FIRST, cx);
        preview_sound(w, SECOND, cx);
    });
    vcx.run_until_parked();
    assert_eq!(started(&sounds), vec![2], "only the second sound plays");
    // The add dialog's selection is a newer preview too, and so is a sound whose clip is not here.
    vcx.update(|_, cx| {
        preview_sound(w, FIRST, cx);
        preview_clip(w, Arc::from(vec![1i16; 7]), cx);
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        preview_sound(w, FIRST, cx);
        preview_sound(w, MISSING, cx);
    });
    vcx.run_until_parked();
    assert_eq!(started(&sounds), vec![2], "an older read starts nothing");
    vcx.update(|_, cx| preview_sound(w, FIRST, cx));
    vcx.run_until_parked();
    assert_eq!(started(&sounds), vec![2, 1], "the next press plays");
}

#[gpui::test(iterations = 10)]
fn a_preview_stopped_while_its_clip_is_read_does_not_start(cx: &mut TestAppContext) {
    let (vcx, w, sounds) = rig(cx);
    vcx.update(|_, cx| {
        preview_sound(w, FIRST, cx);
        stop_preview(w, cx);
    });
    vcx.run_until_parked();
    assert_eq!(started(&sounds), Vec::<usize>::new());
}

/// Closing the picker (by its button or Escape, by another panel opening, by the deafen that closes it), leaving the
/// call, moving to another one and closing the window each drop the preview still being read.
#[gpui::test(iterations = 10)]
fn a_preview_read_after_the_soundboard_closed_does_not_start(cx: &mut TestAppContext) {
    type Close = fn(WindowId, &mut gpui::Window, &mut App);
    let closes: [(&str, Close); 6] = [
        ("the picker closed", |w, window, cx| {
            picker::close(w, window, cx)
        }),
        ("the picker closed quietly", |w, _, cx| {
            picker::close_quiet(w, cx)
        }),
        ("deafened", |w, window, cx| {
            let mut s = AppState::clone(&in_call(1));
            s.voice.self_deaf = true;
            drop(picker::overlay(w, &s, window, cx));
        }),
        ("the call was left", |w, _, cx| {
            voice::sync(w, Arc::new(AppState::default()), None, cx)
        }),
        ("another call", |w, _, cx| {
            voice::sync(w, in_call(2), None, cx)
        }),
        ("the window closed", |w, _, cx| voice::window_closed(w, cx)),
    ];
    let (vcx, w, sounds) = rig(cx);
    for (what, close) in closes {
        vcx.update(|window, cx| {
            voice::sync(w, in_call(1), None, cx);
            ui_mut(w, cx).open = true;
            preview_sound(w, FIRST, cx);
            close(w, window, cx);
        });
        vcx.run_until_parked();
        assert_eq!(started(&sounds), Vec::<usize>::new(), "{what}");
    }
}
