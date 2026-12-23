//! The monoline icon (Lucide, 24x24, stroke 2), tinted by the text colour like `currentColor` on the web.

use gpui::{
    App, Hsla, InteractiveElement, IntoElement, Pixels, RenderOnce, SharedString, Styled,
    Transformation, Window, px, svg,
};

use crate::icon_names::IconName;

/// An icon. Size defaults to 20px (the web `Icon`'s default). GPUI draws an svg only in its own text colour, never an
/// inherited one, so an icon without `color` paints nothing (the voice panel's leave, 2026-12-23).
#[derive(IntoElement, Clone)]
pub struct Icon {
    name: IconName,
    size: Pixels,
    color: Option<Hsla>,
    /// The colour while the pointer is over the named group (a button marks itself with `.group`).
    group_hover: Option<(SharedString, Hsla)>,
    /// The turn about the icon's centre, in radians.
    rotation: f32,
}

impl Icon {
    pub fn new(name: IconName) -> Self {
        Self {
            name,
            size: px(20.0),
            color: None,
            group_hover: None,
            rotation: 0.0,
        }
    }

    /// The rendered size; the stroke scales with it.
    pub fn size(mut self, size: Pixels) -> Self {
        self.size = size;
        self
    }

    /// The icon turned `radians` about its centre (the web's `transform: rotate`; default upright).
    pub fn rotate(mut self, radians: f32) -> Self {
        self.rotation = radians;
        self
    }

    /// The stroke colour. Without one the icon paints nothing: GPUI does not pass a parent's text colour to an svg.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// The stroke colour while the pointer is over the element marked `.group(group)`, for a glyph whose button turns
    /// its fill under the pointer. A parent's hover text colour never reaches the svg.
    pub fn group_hover_color(mut self, group: impl Into<SharedString>, color: Hsla) -> Self {
        self.group_hover = Some((group.into(), color));
        self
    }

    /// Whether the icon paints at all: it has a stroke colour.
    pub fn paints(&self) -> bool {
        self.color.is_some()
    }
}

impl RenderOnce for Icon {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut element = svg().path(self.name.path()).size(self.size).flex_none();
        if self.rotation != 0.0 {
            element =
                element.with_transformation(Transformation::rotate(gpui::radians(self.rotation)));
        }
        if let Some(color) = self.color {
            element = element.text_color(color);
        }
        match self.group_hover {
            Some((group, color)) => element.group_hover(group, move |s| s.text_color(color)),
            None => element,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_count_is_138() {
        assert_eq!(IconName::ALL.len(), 138);
    }

    #[test]
    fn the_snowflake_icon_is_vendored() {
        assert_eq!(IconName::Snowflake.path(), "icons/snowflake.svg");
        assert_eq!(IconName::Snowflake.name(), "snowflake");
    }

    #[test]
    fn names_are_unique_and_match_the_assets() {
        let mut names: Vec<_> = IconName::ALL.iter().map(|i| i.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), IconName::ALL.len());
        assert_eq!(IconName::Volume2.name(), "volume-2");
        assert_eq!(IconName::Volume2.path(), "icons/volume-2.svg");
    }
}
