//! Pure paint policy and normalized icon strokes. Tested independently of GDI.
pub(super) const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
pub(super) const BACKGROUND: u32 = rgb(23, 26, 30);
pub(super) const TOOLBAR: u32 = rgb(33, 37, 42);
pub(super) const CONTROL: u32 = rgb(43, 48, 55);
pub(super) const HOVER: u32 = rgb(50, 56, 64);
pub(super) const PRESSED: u32 = rgb(64, 72, 83);
pub(super) const ACTIVE: u32 = rgb(43, 64, 88);
pub(super) const TEXT: u32 = rgb(232, 236, 241);
pub(super) const SECONDARY: u32 = rgb(185, 193, 204);
pub(super) const MUTED: u32 = rgb(142, 150, 161);
pub(super) const ACCENT: u32 = rgb(145, 186, 255);
pub(super) const DIVIDER: u32 = rgb(64, 71, 81);
pub(super) const CLOSE_HOVER: u32 = rgb(255, 182, 174);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    TabTitle,
    TabClose,
    TabTool,
    Toolbar,
    PanelLabel,
    PanelAction,
}
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Flags {
    pub selected: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub disabled: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Style {
    pub base: u32,
    pub fill: Option<u32>,
    pub text: u32,
    pub outline: bool,
    pub indicator: bool,
    pub flat: bool,
    pub left: bool,
}
pub(super) fn button_style(role: Role, f: Flags) -> Style {
    let tab = matches!(role, Role::TabTitle | Role::TabClose);
    let base = if role == Role::Toolbar {
        TOOLBAR
    } else {
        BACKGROUND
    };
    let active = f.selected && !f.disabled;
    let hover = f.hovered && !f.disabled;
    let pressed = f.pressed && !f.disabled;
    let fill = if pressed {
        Some(PRESSED)
    } else if hover {
        Some(HOVER)
    } else if active {
        Some(if tab { TOOLBAR } else { ACTIVE })
    } else if matches!(role, Role::PanelLabel | Role::PanelAction) {
        Some(CONTROL)
    } else {
        None
    };
    let text = if f.disabled {
        MUTED
    } else if role == Role::TabClose && hover {
        CLOSE_HOVER
    } else if active && !tab {
        ACCENT
    } else if matches!(role, Role::TabTitle | Role::TabClose) && !active {
        SECONDARY
    } else {
        TEXT
    };
    Style {
        base,
        fill,
        text,
        outline: f.focused && !f.disabled,
        indicator: active && tab,
        flat: tab,
        left: matches!(role, Role::TabTitle | Role::PanelLabel),
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Back,
    Forward,
    Refresh,
    Plus,
    Close,
    Star,
    Bookmarks,
    Downloads,
    Fullscreen,
    Previous,
    Next,
    Up,
    Down,
    History,
    Shield,
    Exception,
    Sleep,
    Audio,
    Gear,
}
type Stroke = &'static [(i32, i32)];
pub(super) fn icon_strokes(icon: Icon) -> &'static [Stroke] {
    match icon {
        Icon::Back => &[&[(13, 8), (3, 8)], &[(7, 4), (3, 8), (7, 12)]],
        Icon::Forward => &[&[(3, 8), (13, 8)], &[(9, 4), (13, 8), (9, 12)]],
        Icon::Refresh => &[
            &[
                (13, 5),
                (11, 3),
                (8, 2),
                (5, 3),
                (3, 5),
                (2, 8),
                (3, 11),
                (5, 13),
                (8, 14),
                (11, 13),
                (13, 11),
            ],
            &[(13, 2), (13, 6), (9, 6)],
        ],
        Icon::Plus => &[&[(8, 3), (8, 13)], &[(3, 8), (13, 8)]],
        Icon::Close => &[&[(4, 4), (12, 12)], &[(4, 12), (12, 4)]],
        Icon::Star => &[&[
            (8, 2),
            (10, 6),
            (15, 6),
            (11, 9),
            (12, 14),
            (8, 11),
            (4, 14),
            (5, 9),
            (1, 6),
            (6, 6),
            (8, 2),
        ]],
        Icon::Bookmarks => &[
            &[(3, 3), (3, 13), (7, 10), (11, 13), (11, 3), (3, 3)],
            &[(13, 4), (13, 12)],
        ],
        Icon::Downloads => &[
            &[(8, 2), (8, 10)],
            &[(4, 6), (8, 10), (12, 6)],
            &[(3, 11), (3, 14), (13, 14), (13, 11)],
        ],
        Icon::Fullscreen => &[
            &[(2, 6), (2, 2), (6, 2)],
            &[(10, 2), (14, 2), (14, 6)],
            &[(14, 10), (14, 14), (10, 14)],
            &[(6, 14), (2, 14), (2, 10)],
        ],
        Icon::Previous => &[&[(10, 3), (5, 8), (10, 13)]],
        Icon::Next => &[&[(6, 3), (11, 8), (6, 13)]],
        Icon::Up => &[&[(3, 10), (8, 5), (13, 10)]],
        Icon::Down => &[&[(3, 6), (8, 11), (13, 6)]],
        Icon::History => &[
            &[
                (3, 5),
                (5, 3),
                (8, 2),
                (11, 3),
                (13, 5),
                (14, 8),
                (13, 11),
                (11, 13),
                (8, 14),
                (5, 13),
                (3, 11),
                (2, 8),
            ],
            &[(2, 3), (2, 6), (5, 6)],
            &[(8, 4), (8, 8), (11, 10)],
        ],
        Icon::Shield => &[
            &[
                (8, 2),
                (14, 4),
                (14, 8),
                (13, 11),
                (8, 15),
                (3, 11),
                (2, 8),
                (2, 4),
                (8, 2),
            ],
            &[(5, 8), (11, 8)],
        ],
        Icon::Exception => &[
            &[
                (8, 2),
                (14, 4),
                (14, 8),
                (13, 11),
                (8, 15),
                (3, 11),
                (2, 8),
                (2, 4),
                (8, 2),
            ],
            &[(5, 8), (7, 10), (11, 6)],
        ],
        Icon::Sleep => &[&[
            (10, 2),
            (7, 3),
            (5, 5),
            (5, 8),
            (7, 11),
            (10, 12),
            (13, 11),
            (14, 10),
            (12, 13),
            (9, 14),
            (6, 13),
            (3, 11),
            (2, 8),
            (3, 5),
            (6, 2),
            (10, 2),
        ]],
        Icon::Audio => &[
            &[(2, 6), (5, 6), (9, 3), (9, 13), (5, 10), (2, 10), (2, 6)],
            &[(11, 5), (13, 8), (11, 11)],
            &[(13, 3), (15, 8), (13, 13)],
        ],
        Icon::Gear => &[
            &[
                (6, 2),
                (10, 2),
                (10, 4),
                (12, 5),
                (14, 4),
                (15, 7),
                (13, 8),
                (13, 9),
                (15, 10),
                (14, 13),
                (12, 12),
                (10, 13),
                (10, 15),
                (6, 15),
                (6, 13),
                (4, 12),
                (2, 13),
                (1, 10),
                (3, 9),
                (3, 8),
                (1, 7),
                (2, 4),
                (4, 5),
                (6, 4),
                (6, 2),
            ],
            &[
                (8, 5),
                (10, 6),
                (11, 8),
                (10, 10),
                (8, 11),
                (6, 10),
                (5, 8),
                (6, 6),
                (8, 5),
            ],
        ],
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn luma(c: u32) -> f64 {
        let component = |n: u32| {
            let v = f64::from(n & 255) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * component(c) + 0.7152 * component(c >> 8) + 0.0722 * component(c >> 16)
    }
    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luma(a), luma(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    #[test]
    fn enabled_text_contrast_and_disabled_distinction() {
        assert!(contrast(ACCENT, DIVIDER) >= 3.0);
        for role in [
            Role::TabTitle,
            Role::TabClose,
            Role::TabTool,
            Role::Toolbar,
            Role::PanelLabel,
            Role::PanelAction,
        ] {
            for selected in [false, true] {
                for hovered in [false, true] {
                    for pressed in [false, true] {
                        let s = button_style(
                            role,
                            Flags {
                                selected,
                                hovered,
                                pressed,
                                ..Flags::default()
                            },
                        );
                        assert!(
                            contrast(s.text, s.fill.unwrap_or(s.base)) >= 4.5,
                            "{role:?} {s:?}"
                        );
                        let d = button_style(
                            role,
                            Flags {
                                selected,
                                hovered,
                                pressed,
                                disabled: true,
                                focused: true,
                            },
                        );
                        assert_eq!(d.text, MUTED);
                        assert!(!d.indicator && !d.outline);
                    }
                }
            }
        }
    }
    #[test]
    fn tabs_keep_indicator_and_toolbar_distinguishes_states() {
        let active = button_style(
            Role::TabTitle,
            Flags {
                selected: true,
                ..Flags::default()
            },
        );
        assert!(active.indicator && active.flat && active.left);
        assert_eq!(active.fill, Some(TOOLBAR));
        let idle = button_style(Role::Toolbar, Flags::default());
        let hover = button_style(
            Role::Toolbar,
            Flags {
                hovered: true,
                ..Flags::default()
            },
        );
        let press = button_style(
            Role::Toolbar,
            Flags {
                pressed: true,
                ..Flags::default()
            },
        );
        let selected = button_style(
            Role::Toolbar,
            Flags {
                selected: true,
                focused: true,
                ..Flags::default()
            },
        );
        assert_ne!(idle.fill, hover.fill);
        assert_ne!(hover.fill, press.fill);
        assert_ne!(selected.fill, hover.fill);
        assert!(selected.outline);
    }
    #[test]
    fn normalized_icon_paths_are_nonempty_and_bounded() {
        for icon in [
            Icon::Back,
            Icon::Forward,
            Icon::Refresh,
            Icon::Plus,
            Icon::Close,
            Icon::Star,
            Icon::Bookmarks,
            Icon::Downloads,
            Icon::Fullscreen,
            Icon::Previous,
            Icon::Next,
            Icon::Up,
            Icon::Down,
            Icon::History,
            Icon::Shield,
            Icon::Exception,
            Icon::Sleep,
            Icon::Audio,
            Icon::Gear,
        ] {
            let strokes = icon_strokes(icon);
            assert!(!strokes.is_empty());
            for stroke in strokes {
                assert!((2..=32).contains(&stroke.len()));
                assert!(
                    stroke
                        .iter()
                        .all(|&(x, y)| (1..=15).contains(&x) && (1..=15).contains(&y))
                );
            }
        }
    }
    #[test]
    fn svg_symbols_match_compiled_gdi_strokes() {
        let svg = include_str!("icons.svg");
        for icon in [
            Icon::Back,
            Icon::Forward,
            Icon::Refresh,
            Icon::Plus,
            Icon::Close,
            Icon::Star,
            Icon::Bookmarks,
            Icon::Downloads,
            Icon::Fullscreen,
            Icon::Previous,
            Icon::Next,
            Icon::Up,
            Icon::Down,
            Icon::History,
            Icon::Shield,
            Icon::Exception,
            Icon::Sleep,
            Icon::Audio,
            Icon::Gear,
        ] {
            let marker = format!("<symbol id=\"{icon:?}\"");
            let body = svg
                .split_once(&marker)
                .unwrap()
                .1
                .split_once("</symbol>")
                .unwrap()
                .0;
            assert_eq!(body.matches("<path d=").count(), icon_strokes(icon).len());
            for stroke in icon_strokes(icon) {
                let d = stroke
                    .iter()
                    .enumerate()
                    .map(|(i, (x, y))| format!("{}{} {}", if i == 0 { "M" } else { " L" }, x, y))
                    .collect::<String>();
                assert!(
                    body.contains(&format!("<path d=\"{d}\"/>")),
                    "{icon:?}: {d}"
                );
            }
        }
    }
}
