//! Connection statistics Task 6: the details tooltip's footer (a 1px `CARD_EDGE` rule, 6px above and below it, then one
//! line in `FG_2`) and a tooltip that is held hidden (the bars' while their popover is open).

use dilla_desktop_ui::components::tooltip::{SHOW_DELAY, WithTooltip};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, point, px,
};

struct Host {
    focus: gpui::FocusHandle,
    footer: bool,
    hidden: bool,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let mut tip = WithTooltip::new(
            "tip",
            "",
            &[],
            div()
                .id("owner")
                .track_focus(&self.focus)
                .w(px(40.0))
                .h(px(20.0)),
        )
        .rows(vec![
            ("Ping".into(), "3 ms".into()),
            ("Packet loss".into(), "0 %".into()),
        ])
        .focus(focused)
        .hidden(self.hidden);
        if self.footer {
            tip = tip.footer("Press for more".into());
        }
        div().p(px(60.0)).child(tip)
    }
}

fn host(
    cx: &mut TestAppContext,
    footer: bool,
    hidden: bool,
) -> (gpui::Entity<Host>, &mut VisualTestContext) {
    let (host, vcx) = cx.add_window_view(|_, cx| Host {
        focus: cx.focus_handle().tab_stop(true),
        footer,
        hidden,
    });
    vcx.run_until_parked();
    (host, vcx)
}

/// The owner takes the keyboard's focus (a key press first, so the focus counts as the keyboard's).
fn focus_by_keyboard(host: &gpui::Entity<Host>, vcx: &mut VisualTestContext) {
    vcx.simulate_keystrokes("a");
    let handle = host.read_with(vcx, |h, _| h.focus.clone());
    vcx.update(|window, cx| handle.focus(window, cx));
    vcx.run_until_parked();
    vcx.executor().advance_clock(SHOW_DELAY);
    vcx.run_until_parked();
    draw(vcx);
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn hover(vcx: &mut VisualTestContext) {
    vcx.simulate_mouse_move(point(px(70.0), px(70.0)), None, gpui::Modifiers::none());
    vcx.executor().advance_clock(SHOW_DELAY);
    vcx.run_until_parked();
    draw(vcx);
}

#[gpui::test]
fn footer_draws_under_a_6_1_6_rule(cx: &mut TestAppContext) {
    let (_, vcx) = host(cx, true, false);
    hover(vcx);
    let last = vcx.debug_bounds("tip-row-label-1").expect("the last row");
    let rule = vcx.debug_bounds("tip-footer-rule").expect("the rule");
    let footer = vcx.debug_bounds("tip-footer").expect("the footer line");
    assert_eq!(f32::from(rule.size.height), 1.0, "the rule is 1 high");
    assert_eq!(
        f32::from(rule.top() - last.bottom()),
        6.0,
        "6 below the rows"
    );
    assert_eq!(
        f32::from(footer.top() - rule.bottom()),
        6.0,
        "6 above the footer"
    );
    let tip = vcx.debug_bounds("tip-details").expect("the box");
    assert_eq!(
        f32::from(rule.size.width),
        f32::from(tip.size.width) - 2.0 * (1.0 + 8.0),
        "the rule spans the rows' width"
    );
}

#[gpui::test]
fn no_footer_draws_no_rule(cx: &mut TestAppContext) {
    let (_, vcx) = host(cx, false, false);
    hover(vcx);
    assert!(vcx.debug_bounds("tip-details").is_some());
    assert!(vcx.debug_bounds("tip-footer-rule").is_none());
    assert!(vcx.debug_bounds("tip-footer").is_none());
}

#[gpui::test]
fn hidden_tooltip_does_not_show_on_hover_or_focus(cx: &mut TestAppContext) {
    let (host, vcx) = host(cx, true, true);
    hover(vcx);
    assert!(vcx.debug_bounds("tip-details").is_none(), "not on hover");
    focus_by_keyboard(&host, vcx);
    assert!(vcx.debug_bounds("tip-details").is_none(), "not on focus");
}

/// The same host, not hidden: the keyboard's focus does show it (so the test above proves `hidden`).
#[gpui::test]
fn the_same_tooltip_shows_when_not_hidden(cx: &mut TestAppContext) {
    let (host, vcx) = host(cx, true, false);
    focus_by_keyboard(&host, vcx);
    assert!(vcx.debug_bounds("tip-details").is_some(), "on focus");
}
