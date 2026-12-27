//! Colours, sizes and widget styles. Views never contain raw colours.

use iced::widget::{
    button, checkbox, container, overlay, pick_list, rule, scrollable, slider, svg, text, text_input, toggler,
};
use iced::{Background, Border, Color, Font, Shadow, Theme, Vector, border, color, font};

/// Adwaita Sans in fixed weights, with digits of equal width so live values do not jitter.
pub const REGULAR: Font = Font::with_name("Hyunarium Sans");
pub const MEDIUM: Font = Font { weight: font::Weight::Medium, ..REGULAR };
pub const BOLD: Font = Font { weight: font::Weight::Bold, ..REGULAR };

pub const TEXT_SMALL: f32 = 12.0;
pub const TEXT_NORMAL: f32 = 14.0;
pub const TEXT_HEADING: f32 = 15.0;
pub const TEXT_TITLE: f32 = 24.0;
pub const TEXT_FIGURE: f32 = 30.0;

pub const RADIUS_CARD: f32 = 12.0;
pub const RADIUS_CONTROL: f32 = 8.0;

/// The colours of one appearance. Both are chosen by hand, neither is derived.
#[derive(Debug, Clone, Copy)]
pub struct Colors {
    pub page: Color,
    pub sidebar: Color,
    pub card: Color,
    /// Hovered rows, input fields and quiet buttons.
    pub raised: Color,
    pub border: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_soft: Color,
    /// Text on filled buttons.
    pub on_accent: Color,
    pub good: Color,
    pub warning: Color,
    pub critical: Color,
    /// Text on the page in the critical colour, readable at small sizes.
    pub critical_text: Color,
    /// Chart colours in fixed order; tested for colour blindness as a set of three.
    pub series: [Color; 3],
}

const DARK: Colors = Colors {
    page: color!(0x121316),
    sidebar: color!(0x0d0e10),
    card: color!(0x1a1b1f),
    raised: color!(0x25272c),
    border: color!(0x2b2d33),
    text: color!(0xefeff1),
    text_secondary: color!(0xa9adb6),
    text_muted: color!(0x828690),
    accent: color!(0x257de0),
    accent_soft: color!(0x1b2c42),
    on_accent: color!(0xffffff),
    good: color!(0x0aac23),
    warning: color!(0xfbb315),
    critical: color!(0xdc3c3d),
    critical_text: color!(0xf07f80),
    series: [color!(0x338ced), color!(0xe76624), color!(0x00a888)],
};

const LIGHT: Colors = Colors {
    page: color!(0xf4f5f7),
    sidebar: color!(0xebecef),
    card: color!(0xffffff),
    raised: color!(0xedeff2),
    border: color!(0xdcdfe4),
    text: color!(0x191a1d),
    text_secondary: color!(0x565b65),
    text_muted: color!(0x6d727c),
    accent: color!(0x2370cd),
    accent_soft: color!(0xdbe9fb),
    on_accent: color!(0xffffff),
    good: color!(0x0aac23),
    warning: color!(0xfbb315),
    critical: color!(0xdc3c3d),
    critical_text: color!(0xb92a2b),
    series: [color!(0x257de0), color!(0xf47230), color!(0x00b894)],
};

pub fn colors(theme: &Theme) -> &'static Colors {
    if theme.extended_palette().is_dark { &DARK } else { &LIGHT }
}

pub fn application(theme: &Theme) -> iced::theme::Style {
    let colors = colors(theme);
    iced::theme::Style { background_color: colors.page, text_color: colors.text }
}

// Text

pub fn secondary(theme: &Theme) -> text::Style {
    text::Style { color: Some(colors(theme).text_secondary) }
}

pub fn muted(theme: &Theme) -> text::Style {
    text::Style { color: Some(colors(theme).text_muted) }
}

pub fn critical_text(theme: &Theme) -> text::Style {
    text::Style { color: Some(colors(theme).critical_text) }
}

// Containers

fn filled(background: Color, radius: f32) -> container::Style {
    container::Style {
        background: Some(background.into()),
        border: border::rounded(radius),
        ..container::Style::default()
    }
}

pub fn sidebar(theme: &Theme) -> container::Style {
    filled(colors(theme).sidebar, 0.0)
}

pub fn card(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style {
        border: Border { color: colors.border, width: 1.0, radius: RADIUS_CARD.into() },
        ..filled(colors.card, RADIUS_CARD)
    }
}

pub fn dialog(theme: &Theme) -> container::Style {
    container::Style {
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(0.45),
            offset: Vector::new(0.0, 12.0),
            blur_radius: 40.0,
        },
        ..card(theme)
    }
}

pub fn scrim(_theme: &Theme) -> container::Style {
    filled(Color::BLACK.scale_alpha(0.55), 0.0)
}

pub fn badge(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style { text_color: Some(colors.text_secondary), ..filled(colors.raised, 6.0) }
}

pub fn notice(theme: &Theme) -> container::Style {
    container::Style {
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(0.3),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 16.0,
        },
        ..card(theme)
    }
}

/// Stands out from the cards: something is selected.
pub fn selection_bar(theme: &Theme) -> container::Style {
    let colors = colors(theme);
    container::Style {
        border: Border { color: colors.accent, width: 1.0, radius: RADIUS_CARD.into() },
        ..filled(colors.accent_soft, RADIUS_CARD)
    }
}

/// Background of a number in a table; the higher the load, the stronger.
pub fn load(percent: f32) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let strength = (percent / 100.0).clamp(0.0, 1.0).sqrt() * 0.5;
        // Below one percent everything stays plain.
        let strength = if percent < 1.0 { 0.0 } else { strength };
        filled(colors(theme).accent.scale_alpha(strength), 6.0)
    }
}

/// Part of a bar that is split into several uses.
pub fn chart_color(index: usize, opacity: f32) -> impl Fn(&Theme) -> container::Style {
    move |theme| filled(colors(theme).series[index].scale_alpha(opacity), 2.0)
}

pub fn separator(theme: &Theme) -> rule::Style {
    rule::Style {
        color: colors(theme).border,
        radius: 0.0.into(),
        fill_mode: rule::FillMode::Full,
        snap: true,
    }
}

// Buttons

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// The one main action.
    Primary,
    Secondary,
    /// Deletes or ends something.
    Danger,
    /// No background until hovered.
    Quiet,
}

pub fn button_style(kind: ButtonKind) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let colors = colors(theme);
        let (background, text_color) = match kind {
            ButtonKind::Primary => (Some(colors.accent), colors.on_accent),
            ButtonKind::Danger => (Some(colors.critical), colors.on_accent),
            ButtonKind::Secondary => (Some(colors.raised), colors.text),
            ButtonKind::Quiet => (None, colors.text_secondary),
        };
        let background = match status {
            button::Status::Active => background,
            button::Status::Hovered | button::Status::Pressed => {
                Some(background.map_or(colors.raised, |fill| mix(fill, colors.text, 0.12)))
            }
            button::Status::Disabled => background.map(|fill| fill.scale_alpha(0.4)),
        };
        let is_disabled = status == button::Status::Disabled;
        button::Style {
            background: background.map(Background::Color),
            text_color: if is_disabled { text_color.scale_alpha(0.45) } else { text_color },
            border: border::rounded(RADIUS_CONTROL),
            ..button::Style::default()
        }
    }
}

/// Rows of lists and entries of the sidebar.
pub fn row_button(is_selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let colors = colors(theme);
        let is_hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = match (is_selected, is_hovered) {
            (true, _) => Some(colors.accent_soft),
            (false, true) => Some(colors.raised),
            (false, false) => None,
        };
        button::Style {
            background: background.map(Background::Color),
            text_color: colors.text,
            border: border::rounded(RADIUS_CONTROL),
            ..button::Style::default()
        }
    }
}

fn mix(from: Color, to: Color, amount: f32) -> Color {
    let channel = |from: f32, to: f32| from + (to - from) * amount;
    Color { r: channel(from.r, to.r), g: channel(from.g, to.g), b: channel(from.b, to.b), a: from.a }
}

// Controls

/// A card that can be clicked.
pub fn card_button(theme: &Theme, status: button::Status) -> button::Style {
    let colors = colors(theme);
    let is_active = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(if is_active { colors.raised } else { colors.card }.into()),
        text_color: colors.text,
        border: Border {
            color: if is_active { colors.accent } else { colors.border },
            width: 1.0,
            radius: RADIUS_CARD.into(),
        },
        ..button::Style::default()
    }
}

pub fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let colors = colors(theme);
    let is_focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: colors.raised.into(),
        border: Border {
            color: if is_focused { colors.accent } else { colors.border },
            width: 1.0,
            radius: RADIUS_CONTROL.into(),
        },
        icon: colors.text_muted,
        placeholder: colors.text_muted,
        value: colors.text,
        selection: colors.accent.scale_alpha(0.4),
    }
}

pub fn checkbox_style(theme: &Theme, status: checkbox::Status) -> checkbox::Style {
    let colors = colors(theme);
    let (is_checked, is_hovered) = match status {
        checkbox::Status::Active { is_checked } => (is_checked, false),
        checkbox::Status::Hovered { is_checked } => (is_checked, true),
        checkbox::Status::Disabled { .. } => {
            return checkbox::Style {
                background: Color::TRANSPARENT.into(),
                icon_color: colors.text_muted,
                border: Border { color: colors.text_muted.scale_alpha(0.3), width: 1.0, radius: 5.0.into() },
                text_color: Some(colors.text_muted),
            };
        }
    };
    checkbox::Style {
        background: if is_checked { colors.accent } else { colors.raised }.into(),
        icon_color: colors.on_accent,
        border: Border {
            color: if is_checked || is_hovered { colors.accent } else { colors.text_muted },
            width: 1.0,
            radius: 5.0.into(),
        },
        text_color: Some(colors.text),
    }
}

pub fn toggler_style(theme: &Theme, status: toggler::Status) -> toggler::Style {
    let colors = colors(theme);
    let (is_on, is_disabled) = match status {
        toggler::Status::Active { is_toggled } | toggler::Status::Hovered { is_toggled } => {
            (is_toggled, false)
        }
        toggler::Status::Disabled { is_toggled } => (is_toggled, true),
    };
    let opacity = if is_disabled { 0.4 } else { 1.0 };
    toggler::Style {
        background: if is_on { colors.accent } else { colors.border }.scale_alpha(opacity).into(),
        background_border_width: 0.0,
        background_border_color: Color::TRANSPARENT,
        foreground: if is_on { colors.on_accent } else { colors.text_secondary }.scale_alpha(opacity).into(),
        foreground_border_width: 0.0,
        foreground_border_color: Color::TRANSPARENT,
        text_color: Some(colors.text_secondary),
        border_radius: None,
        padding_ratio: 0.15,
    }
}

pub fn slider_style(theme: &Theme, status: slider::Status) -> slider::Style {
    let colors = colors(theme);
    let radius = if status == slider::Status::Active { 8.0 } else { 9.0 };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (colors.accent.into(), colors.raised.into()),
            width: 6.0,
            border: border::rounded(3.0),
        },
        handle: slider::Handle {
            shape: slider::HandleShape::Circle { radius },
            background: colors.on_accent.into(),
            border_width: 2.0,
            border_color: colors.accent,
        },
    }
}

pub fn pick_list_style(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    let colors = colors(theme);
    pick_list::Style {
        text_color: colors.text,
        placeholder_color: colors.text_muted,
        handle_color: colors.text_secondary,
        background: colors.raised.into(),
        border: Border {
            color: if status == pick_list::Status::Active { colors.border } else { colors.accent },
            width: 1.0,
            radius: RADIUS_CONTROL.into(),
        },
    }
}

pub fn menu(theme: &Theme) -> overlay::menu::Style {
    let colors = colors(theme);
    overlay::menu::Style {
        background: colors.card.into(),
        border: Border { color: colors.border, width: 1.0, radius: RADIUS_CONTROL.into() },
        text_color: colors.text,
        selected_text_color: colors.text,
        selected_background: colors.accent_soft.into(),
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(0.3),
            offset: Vector::new(0.0, 4.0),
            blur_radius: 16.0,
        },
    }
}

pub fn scrollable_style(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let colors = colors(theme);
    let is_active = matches!(
        status,
        scrollable::Status::Hovered { is_vertical_scrollbar_hovered: true, .. }
            | scrollable::Status::Dragged { .. }
    );
    let rail = scrollable::Rail {
        background: None,
        border: Border::default(),
        scroller: scrollable::Scroller {
            background: if is_active { colors.text_muted } else { colors.border }.into(),
            border: border::rounded(4.0),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        ..scrollable::default(theme, status)
    }
}

/// Colour of a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tint {
    Text,
    Secondary,
    Muted,
    Accent,
    OnAccent,
    Good,
    Warning,
    Critical,
}

impl Tint {
    pub fn color(self, theme: &Theme) -> Color {
        let colors = colors(theme);
        match self {
            Self::Text => colors.text,
            Self::Secondary => colors.text_secondary,
            Self::Muted => colors.text_muted,
            Self::Accent => colors.series[0],
            Self::OnAccent => colors.on_accent,
            Self::Good => colors.good,
            Self::Warning => colors.warning,
            Self::Critical => colors.critical_text,
        }
    }
}

pub fn symbol(tint: Tint) -> impl Fn(&Theme, svg::Status) -> svg::Style {
    move |theme, _status| svg::Style { color: Some(tint.color(theme)) }
}
