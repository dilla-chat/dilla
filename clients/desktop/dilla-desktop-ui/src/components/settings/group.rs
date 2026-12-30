//! A settings group (METRICS.md, Header and groups): a heading line (with a right slot), an optional note, one or more
//! cards of rows, an optional footnote. A card draws the 1px hairlines between its rows, so a card of n plain rows is
//! `58n + (n - 1)` tall plus its 2px edge. Every word comes from the caller.

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};

use crate::a11y::{Accessible, Live, Role, heading};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::LABEL_TRACKING_WIDE;
use crate::text::{flow_paragraph, line, line_height};
use crate::tokens::{color, font, radius, settings, text};

/// The widest a note or a footnote runs.
const NOTE_MAX: f32 = 600.0;

/// The edge of a card: `--hairline-2`, or `--danger-border` in the danger zone.
pub fn card_edge(danger: bool) -> gpui::Hsla {
    if danger {
        color::DANGER_BORDER
    } else {
        color::HAIRLINE_2
    }
}

/// The ink of a group's heading: `--fg-2`, or `--danger` in the danger zone.
pub fn heading_ink(danger: bool) -> gpui::Hsla {
    if danger { color::DANGER } else { color::FG_2 }
}

/// A card: `--surface` in a 1px `--hairline-2` edge, radius 10, a 1px `--hairline` between its rows.
pub fn card(id: impl Into<ElementId>, rows: Vec<AnyElement>) -> gpui::Stateful<gpui::Div> {
    card_with(id, rows, color::HAIRLINE_2)
}

fn card_with(
    id: impl Into<ElementId>,
    rows: Vec<AnyElement>,
    edge: gpui::Hsla,
) -> gpui::Stateful<gpui::Div> {
    let id: ElementId = id.into();
    let mut body = div()
        .id(id.clone())
        .debug_selector({
            let selector = format!("settings-card-{id}");
            move || selector.clone()
        })
        .flex()
        .flex_col()
        .w_full()
        .bg(color::SURFACE)
        .border_1()
        .border_color(edge)
        .rounded(radius::XL);
    // A danger zone's card says so to the tests that find it (`settings-danger-edge-…`), as its edge does: an
    // out-of-flow marker, so the card lays out as any other.
    if edge == color::DANGER_BORDER {
        body = body.child(div().absolute().debug_selector({
            let selector = format!("settings-danger-edge-{id}");
            move || selector.clone()
        }));
    }
    for (i, row) in rows.into_iter().enumerate() {
        if i > 0 {
            body = body.child(div().h(px(1.0)).w_full().flex_none().bg(color::HAIRLINE));
        }
        body = body.child(row);
    }
    body
}

/// A card of rows (the builder form of [`card`], for a danger edge).
#[derive(IntoElement)]
pub struct Card {
    id: ElementId,
    rows: Vec<AnyElement>,
    danger: bool,
}

impl Card {
    pub fn new(id: impl Into<ElementId>, rows: Vec<AnyElement>) -> Self {
        Self {
            id: id.into(),
            rows,
            danger: false,
        }
    }

    /// The danger zone's card: its edge is `--danger-border`.
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        card_with(self.id, self.rows, card_edge(self.danger))
    }
}

/// A note under a heading: 11.5 / 17 in `--fg-2`, at most 600 wide.
#[derive(IntoElement)]
pub struct Note {
    id: ElementId,
    text: SharedString,
}

impl Note {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
        }
    }
}

impl RenderOnce for Note {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        prose(self.id, "note", self.text)
    }
}

/// A footnote under a card: as a note, 10px under the card.
#[derive(IntoElement)]
pub struct Footnote {
    id: ElementId,
    text: SharedString,
}

impl Footnote {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
        }
    }
}

impl RenderOnce for Footnote {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .w_full()
            .mt(settings::FOOTNOTE_GAP)
            .child(prose(self.id, "footnote", self.text))
    }
}

fn prose(id: ElementId, kind: &str, text: SharedString) -> impl IntoElement {
    div()
        .id((id.clone(), kind.to_owned()))
        .debug_selector({
            let selector = format!("settings-{kind}-{id}");
            move || selector.clone()
        })
        .a11y(Role::Paragraph, text.clone())
        .w_full()
        .max_w(px(NOTE_MAX))
        .child(flow_paragraph(text, text::BTN, 17.0, color::FG_2))
}

/// How a banner reads: the glyph and the colours of its tone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerTone {
    Info,
    Warn,
    Danger,
}

/// A banner in a section: 16px above, 10px 12px of padding, radius 8, a 14px glyph, a 10px gap, 12 / 18 text. A warning or
/// a danger is an alert (said at once), an info a status.
#[derive(IntoElement)]
pub struct Banner {
    id: ElementId,
    tone: BannerTone,
    text: SharedString,
    action: Option<AnyElement>,
    /// Without the room a section leaves above its banner.
    flush: bool,
    /// Read out by nobody here.
    silent: bool,
}

impl Banner {
    pub fn new(id: impl Into<ElementId>, tone: BannerTone, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            tone,
            text: text.into(),
            action: None,
            flush: false,
            silent: false,
        }
    }

    /// In a box with its own padding (a dialog's body): no room above.
    pub fn flush(mut self) -> Self {
        self.flush = true;
        self
    }

    /// A plain paragraph, not a live region: the caller reads it out through the window's announcer.
    pub fn silent(mut self) -> Self {
        self.silent = true;
        self
    }

    /// A button at the banner's right, centred on its first line ("Open Bot").
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let (glyph, ink, fill, edge, role) = match self.tone {
            BannerTone::Info => (
                IconName::Info,
                color::FG_2,
                color::SURFACE_2,
                color::HAIRLINE_2,
                Role::Status,
            ),
            BannerTone::Warn => (
                IconName::TriangleAlert,
                color::WARN,
                color::WARN_SOFT,
                color::WARN,
                Role::Alert,
            ),
            BannerTone::Danger => (
                IconName::TriangleAlert,
                color::DANGER,
                color::DANGER_SOFT,
                color::DANGER_BORDER,
                Role::Alert,
            ),
        };
        let role = if self.silent { Role::Paragraph } else { role };
        let banner = div()
            .id(self.id.clone())
            .debug_selector({
                let selector = format!("settings-banner-{}", self.id);
                move || selector.clone()
            })
            .a11y(role, self.text.clone())
            .flex()
            .items_start()
            .gap(px(10.0))
            .w_full()
            .when(!self.flush, |b| b.mt(settings::BANNER_ABOVE))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(radius::LG)
            .border_1()
            .border_color(edge)
            .bg(fill)
            .child(
                div()
                    .flex_none()
                    .mt(px(2.0))
                    .child(Icon::new(glyph).size(px(14.0)).color(ink)),
            )
            .child(div().flex_1().min_w_0().child(flow_paragraph(
                self.text,
                text::UI,
                18.0,
                color::FG,
            )))
            .children(self.action.map(|a| div().flex_none().child(a)));
        if role == Role::Alert {
            banner.live(Live::Assertive)
        } else {
            banner
        }
    }
}

/// A group of a section: heading, note, cards, footnote.
#[derive(IntoElement)]
pub struct SettingsGroup {
    id: ElementId,
    heading: SharedString,
    right: Option<AnyElement>,
    note: Option<SharedString>,
    cards: Vec<Vec<AnyElement>>,
    footnote: Option<SharedString>,
    danger: bool,
}

impl SettingsGroup {
    /// With an empty `heading` the cards stand alone.
    pub fn new(id: impl Into<ElementId>, heading: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            heading: heading.into(),
            right: None,
            note: None,
            cards: Vec::new(),
            footnote: None,
            danger: false,
        }
    }

    /// The heading line's right slot (a count, a select, a button).
    pub fn right(mut self, element: impl IntoElement) -> Self {
        self.right = Some(element.into_any_element());
        self
    }

    pub fn note(mut self, text: impl Into<SharedString>) -> Self {
        self.note = Some(text.into());
        self
    }

    /// A card of `rows`; call it again for a second card, 12px under the first.
    pub fn card(mut self, rows: Vec<AnyElement>) -> Self {
        self.cards.push(rows);
        self
    }

    pub fn footnote(mut self, text: impl Into<SharedString>) -> Self {
        self.footnote = Some(text.into());
        self
    }

    /// The danger zone: the heading is `--danger` and the cards' edge `--danger-border`.
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
}

impl RenderOnce for SettingsGroup {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let titled = !self.heading.is_empty();
        let ink = heading_ink(self.danger);
        let title = heading(
            3,
            self.heading.clone(),
            line(
                self.heading.to_uppercase(),
                text::MICRO,
                line_height(text::MICRO, 1.4),
                ink,
            )
            .weight(font::WEIGHT_LABEL)
            .tracking(LABEL_TRACKING_WIDE),
        );
        let mut head = div()
            .id((self.id.clone(), "heading"))
            .debug_selector({
                let selector = format!("settings-heading-{}", self.id);
                move || selector.clone()
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(settings::CONTROL_GAP)
            .w_full()
            .min_h(px(22.0))
            .child(title);
        if let Some(right) = self.right {
            head = head.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(settings::CONTROL_GAP)
                    .child(right),
            );
        }
        let mut group = div()
            .id(self.id.clone())
            .flex()
            .flex_col()
            .w_full()
            .children(titled.then_some(head));
        // Heading to card 8; heading to note 6, note to card 10.
        let mut gap = if titled {
            settings::HEADING_GAP
        } else {
            px(0.0)
        };
        if let Some(note) = self.note {
            group = group.child(
                div()
                    .mt(settings::NOTE_GAP)
                    .child(Note::new((self.id.clone(), "note"), note)),
            );
            gap = settings::NOTE_TO_CARD;
        }
        let count = self.cards.len();
        for (i, rows) in self.cards.into_iter().enumerate() {
            let edge = card_edge(self.danger);
            let spacing = if i == 0 { gap } else { settings::CARD_GAP };
            group = group.child(div().mt(spacing).child(card_with(
                (self.id.clone(), format!("card-{i}")),
                rows,
                edge,
            )));
            if i + 1 == count
                && let Some(footnote) = self.footnote.clone()
            {
                group = group.child(Footnote::new((self.id.clone(), "footnote"), footnote));
            }
        }
        group
    }
}
