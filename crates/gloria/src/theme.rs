//! The look of the form controls: the colors of Chrome on macOS for each state of a control.
//!
//! The style sheet of the engine gives a control the computed style of Chrome (`border: 2px inset`, for example). The
//! page does not paint this border and this background as long as the author declares no property of them: it paints a
//! thin line with round corners (`ComputedStyle::authored`). `appearance: none` takes the look away.
//!
//! `paint::build::controls` paints the boxes and the marks. `input::slider` and `input::gauge` paint the bars.

use crate::dom::{Dom, DomTree, ElementState, NodeId};
use crate::forms;
use crate::geom::Color;
use crate::style::{Appearance, ComputedStyle, AUTHORED_BOX, AUTHORED_SHADOW};

const fn gray(v: u8) -> Color {
    Color::rgb(v, v, v)
}

/// The default accent color.
const ACCENT: Color = Color::rgb(0x00, 0x75, 0xff);
const DARK_ACCENT: Color = Color::rgb(0x99, 0xc8, 0xff);
/// The line of a control that is disabled.
const OFF_LINE: Color = Color::rgba(118, 118, 118, 77);
const OFF_FILL: Color = Color::rgba(239, 239, 239, 77);

/// What the user does with a control now.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    Rest,
    Hover,
    Active,
    Disabled,
}

/// The state of a control that its colors depend on.
#[derive(Clone, Copy)]
pub(crate) struct Theme {
    dark: bool,
    used: Use,
    /// The `accent-color` of the author.
    accent: Option<Color>,
}

/// The boxes that the theme paints.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Part {
    /// A text field, a `textarea`, and a drop-down list.
    Field,
    /// A button and a color well.
    Button,
    /// A control without a box of its own: its mark is the full control.
    Mark,
}

impl Theme {
    pub fn of(dom: &Dom, n: NodeId, style: &ComputedStyle) -> Theme {
        let state = dom.state(n);
        let used = if forms::is_disabled(dom, n) {
            Use::Disabled
        } else if state.contains(ElementState::ACTIVE) {
            Use::Active
        } else if state.contains(ElementState::HOVER) {
            Use::Hover
        } else {
            Use::Rest
        };
        Theme::with(style, used)
    }

    /// The button of a file control. The style sheet of the engine gives it a border that is not opaque if the control
    /// is disabled.
    pub fn of_file_button(style: &ComputedStyle) -> Theme {
        let off = style.border_top_color.resolve(style.color).a < 255;
        Theme::with(style, if off { Use::Disabled } else { Use::Rest })
    }

    fn with(style: &ComputedStyle, used: Use) -> Theme {
        Theme { dark: style.inherited.dark, used, accent: style.inherited.accent_color.as_ref().map(|c| c.resolve(style.color)) }
    }

    /// One of four colors: at rest, below the pointer, while the user presses the control, and disabled.
    fn pick(&self, colors: [Color; 4]) -> Color {
        colors[self.used as usize]
    }

    /// The line around a control.
    pub fn line(&self) -> Color {
        if self.dark {
            self.pick([gray(0x85), gray(0xac), gray(0x6e), gray(0x62)])
        } else {
            self.pick([gray(0x76), gray(0x4f), gray(0x8d), OFF_LINE])
        }
    }

    /// The background and the line of a box.
    pub fn colors(&self, part: Part) -> (Color, Color) {
        match part {
            Part::Button if self.dark => {
                let fill = self.pick([gray(0x6b), gray(0x7b), gray(0x61), gray(0x36)]);
                (fill, fill)
            }
            Part::Button => (self.pick([gray(0xef), gray(0xe5), gray(0xf5), gray(0xee)]), self.line()),
            _ if self.dark => (gray(0x3b), self.line()),
            _ => (if self.used == Use::Disabled { gray(0xf8) } else { Color::WHITE }, self.line()),
        }
    }

    /// The accent color for a mark or for the value part of a slider.
    pub fn accent(&self) -> Color {
        match self.accent.filter(|_| self.used != Use::Disabled) {
            Some(c) => c,
            None if self.dark => self.pick([DARK_ACCENT, Color::rgb(0xd1, 0xe6, 0xff), Color::rgb(0x61, 0xa9, 0xff), gray(0x75)]),
            None => self.pick([ACCENT, Color::rgb(0x00, 0x5c, 0xc8), Color::rgb(0x37, 0x93, 0xff), gray(0xcb)]),
        }
    }

    /// The theme of a control that shows its accent color on a background. If the `accent-color` of the author has not
    /// enough contrast, the control has the other color scheme, as in Chrome.
    pub fn on_accent(mut self) -> Theme {
        if let Some(c) = self.accent.filter(|_| self.used != Use::Disabled) {
            let light = luminance(c) + 0.05;
            self.dark = if self.dark { light / 0.05 >= 3.0 } else { 1.05 / light < 3.0 };
        }
        self
    }

    /// The color of the mark on the accent color.
    pub fn mark(&self) -> Color {
        match (self.dark, self.used) {
            (true, _) => gray(0x3b),
            (false, Use::Disabled) => gray(0xed),
            (false, _) => Color::WHITE,
        }
    }

    /// The background and the line of the bar of a slider and of a progress bar.
    pub fn track(&self) -> (Color, Color) {
        match (self.dark, self.used) {
            (true, Use::Disabled) => (gray(0x36), gray(0x62)),
            (true, _) => (gray(0x3b), gray(0x85)),
            (false, Use::Disabled) => (OFF_FILL, OFF_LINE),
            (false, _) => (gray(0xef), Color::rgba(118, 118, 118, 128)),
        }
    }

    /// The line of the bar of a `meter`.
    pub fn meter_line(&self) -> Color {
        if self.dark { gray(0x85) } else { gray(0xcb) }
    }
}

/// The relative luminance of a color (WCAG 2).
fn luminance(c: Color) -> f32 {
    let part = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
}

/// True if the page paints the look of the engine for a `progress` or a `meter`.
pub(crate) fn has_look(style: &ComputedStyle) -> bool {
    style.appearance != Appearance::None && style.authored & AUTHORED_BOX == 0
}

/// The box that the theme paints in place of the background and of the border of an element. `None`: the box has the
/// look of its style.
pub(crate) fn part(dom: &Dom, n: NodeId, style: &ComputedStyle) -> Option<Part> {
    if style.appearance == Appearance::None {
        return None;
    }
    let part = if dom.is_html(n, "input") {
        match forms::input_type(dom, n).as_str() {
            "checkbox" | "radio" | "range" => return Some(Part::Mark),
            "button" | "submit" | "reset" | "color" => Part::Button,
            "file" | "image" | "hidden" => return None,
            _ => Part::Field,
        }
    } else if dom.is_html(n, "button") {
        Part::Button
    } else if dom.is_html(n, "textarea") || (dom.is_html(n, "select") && !forms::is_list_box(dom, n)) {
        Part::Field
    } else {
        return None;
    };
    // A text field with a shadow has the look of its style, as in Chrome.
    let shadow = if part == Part::Field && !dom.is_html(n, "select") { AUTHORED_SHADOW } else { 0 };
    (style.authored & (AUTHORED_BOX | shadow) == 0).then_some(part)
}
