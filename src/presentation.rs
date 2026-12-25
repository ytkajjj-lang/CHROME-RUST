//! Shared original chrome palette, icon geometry and cached rasterization.
//! No OS object or web-page mutation lives in this pure presentation module.
pub(super) const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
#[cfg(any(windows, test))]
use crate::model::ThemePalette;

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    TabTitle,
    TabClose,
    TabTool,
    Toolbar,
    PanelLabel,
    PanelAction,
    PanelCategory,
    PanelPrimary,
    PanelIcon,
    Caption,
    CaptionClose,
}
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Flags {
    pub selected: bool,
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub disabled: bool,
}
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Style {
    pub base: u32,
    pub fill: Option<u32>,
    pub text: u32,
    pub outline: bool,
    pub outline_color: u32,
    pub indicator: bool,
    pub flat: bool,
    pub left: bool,
}
#[cfg(any(windows, test))]
pub(super) fn button_style(role: Role, f: Flags, palette: &ThemePalette) -> Style {
    let tab = matches!(role, Role::TabTitle | Role::TabClose);
    let category = role == Role::PanelCategory;
    let primary = role == Role::PanelPrimary;
    let base = if role == Role::Toolbar {
        palette.toolbar().colorref()
    } else {
        palette.background().colorref()
    };
    let active = f.selected && !f.disabled;
    let hover = f.hovered && !f.disabled;
    let pressed = f.pressed && !f.disabled;
    let primary_accent = primary && !f.disabled && !hover && !pressed;
    let close_accent = role == Role::CaptionClose && hover && !pressed;
    let fill = if close_accent {
        Some(palette.close_hover().colorref())
    } else if primary_accent {
        Some(palette.accent().colorref())
    } else if pressed {
        Some(palette.pressed().colorref())
    } else if hover {
        Some(palette.hover().colorref())
    } else if active {
        Some(if tab {
            palette.toolbar().colorref()
        } else {
            palette.active().colorref()
        })
    } else if category {
        Some(palette.toolbar().colorref())
    } else if matches!(
        role,
        Role::PanelLabel | Role::PanelAction | Role::PanelPrimary
    ) {
        Some(palette.control().colorref())
    } else {
        None
    };
    let text = if primary_accent || close_accent {
        palette.background().colorref()
    } else if f.disabled {
        palette.muted().colorref()
    } else if role == Role::TabClose && hover {
        palette.close_hover().colorref()
    } else if (active && !tab) || primary {
        palette.accent().colorref()
    } else if matches!(role, Role::TabTitle | Role::TabClose) && !active {
        palette.secondary().colorref()
    } else {
        palette.text().colorref()
    };
    Style {
        base,
        fill,
        text,
        outline: f.focused && !f.disabled,
        // A primary action has an accent fill; an accent-on-accent ring
        // is invisible. The palette validator guarantees its background
        // contrasts with accent, and accent contrasts with other surfaces.
        outline_color: if primary_accent || close_accent {
            palette.background().colorref()
        } else {
            palette.accent().colorref()
        },
        indicator: active && (tab || category),
        flat: tab,
        left: matches!(role, Role::TabTitle | Role::PanelLabel),
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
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
    MinimizeWindow,
    MaximizeWindow,
    RestoreWindow,
}
type Stroke = &'static [(i32, i32)];
pub(super) fn icon_strokes(icon: Icon) -> &'static [Stroke] {
    match icon {
        Icon::MinimizeWindow => &[&[(3, 8), (13, 8)]],
        Icon::MaximizeWindow => &[&[(3, 3), (13, 3), (13, 13), (3, 13), (3, 3)]],
        Icon::RestoreWindow => &[
            &[(2, 6), (10, 6), (10, 14), (2, 14), (2, 6)],
            &[(6, 6), (6, 2), (14, 2), (14, 10), (10, 10)],
        ],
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

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

// Four-by-four subpixel coverage of vector segments with round caps/joins.
// Colors are blended into the solid button background, so the resulting
// BGRA bitmap is opaque. There is no transparent window or per-frame pen.
const MAX_GLYPH_SIDE: u32 = 96;
const MAX_GLYPH_CACHE: usize = 192;
const STROKE: f64 = 1.35;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GlyphKey {
    icon: Icon,
    side: u32,
    foreground: u32,
    background: u32,
}
#[derive(Default)]
struct GlyphCache {
    values: HashMap<GlyphKey, Rc<[u32]>>,
    fifo: VecDeque<GlyphKey>,
}
thread_local! { static GLYPHS: RefCell<GlyphCache> = RefCell::new(GlyphCache::default()); }

/// Shared native glyph bitmap, in top-down little-endian BGRA (opaque alpha).
/// Foreground/background are Win32 COLORREF values (`rgb` below), so platforms
/// can convert simple R/G/B colors once. Cache keys include size and colors.
pub fn glyph_bitmap(icon: Icon, side: u32, foreground: u32, background: u32) -> Rc<[u32]> {
    let key = GlyphKey {
        icon,
        side: side.clamp(6, MAX_GLYPH_SIDE),
        foreground: foreground & 0x00ff_ffff,
        background: background & 0x00ff_ffff,
    };
    GLYPHS.with(|slot| {
        let mut cache = slot.borrow_mut();
        if let Some(pixels) = cache.values.get(&key) {
            return Rc::clone(pixels);
        }
        let pixels: Rc<[u32]> = rasterize(key).into();
        if cache.values.len() >= MAX_GLYPH_CACHE
            && let Some(old) = cache.fifo.pop_front()
        {
            cache.values.remove(&old);
        }
        cache.fifo.push_back(key);
        cache.values.insert(key, Rc::clone(&pixels));
        pixels
    })
}
fn rasterize(key: GlyphKey) -> Vec<u32> {
    let side = key.side as usize;
    let scale = f64::from(key.side) / 16.;
    let radius = STROKE * scale / 2.;
    let radius_squared = radius * radius;
    let mut coverage = vec![0u16; side * side];
    // Only the bounding box of each segment is sampled; subpixel coverage
    // is unioned before color mixing so overlapping strokes don't darken.
    for path in icon_strokes(key.icon) {
        for pair in path.windows(2) {
            let (ax, ay) = (f64::from(pair[0].0) * scale, f64::from(pair[0].1) * scale);
            let (bx, by) = (f64::from(pair[1].0) * scale, f64::from(pair[1].1) * scale);
            let (dx, dy) = (bx - ax, by - ay);
            let len = dx * dx + dy * dy;
            if len == 0. {
                continue;
            }
            let min_x = (ax.min(bx) - radius).floor().max(0.) as usize;
            let min_y = (ay.min(by) - radius).floor().max(0.) as usize;
            let max_x = ((ax.max(bx) + radius).ceil() as usize).min(side);
            let max_y = ((ay.max(by) + radius).ceil() as usize).min(side);
            for y in min_y..max_y {
                for x in min_x..max_x {
                    let mask = &mut coverage[y * side + x];
                    if *mask == u16::MAX {
                        continue;
                    }
                    for sy in 0..4 {
                        for sx in 0..4 {
                            let bit = 1u16 << (sy * 4 + sx);
                            if *mask & bit != 0 {
                                continue;
                            }
                            let px = x as f64 + (f64::from(sx) + 0.5) / 4. - ax;
                            let py = y as f64 + (f64::from(sy) + 0.5) / 4. - ay;
                            let t = ((px * dx + py * dy) / len).clamp(0., 1.);
                            let (qx, qy) = (px - dx * t, py - dy * t);
                            if qx * qx + qy * qy <= radius_squared {
                                *mask |= bit;
                            }
                        }
                    }
                }
            }
        }
    }
    coverage
        .into_iter()
        .map(|mask| {
            let n = mask.count_ones();
            let channel = |shift: u32| {
                (((key.foreground >> shift) & 255) * n
                    + ((key.background >> shift) & 255) * (16 - n)
                    + 8)
                    / 16
            };
            0xff00_0000 | (channel(0) << 16) | (channel(8) << 8) | channel(16)
        })
        .collect()
}

/// Convert R/G/B to the COLORREF convention used by the shared vector renderer.
pub const fn colorref(r: u8, g: u8, b: u8) -> u32 {
    rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn default_style(role: Role, flags: Flags) -> Style {
        button_style(role, flags, &ThemePalette::default())
    }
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
        assert!(
            contrast(
                ThemePalette::default().accent().colorref(),
                ThemePalette::default().divider().colorref()
            ) >= 3.0
        );
        for role in [
            Role::TabTitle,
            Role::TabClose,
            Role::TabTool,
            Role::Toolbar,
            Role::PanelLabel,
            Role::PanelAction,
            Role::PanelCategory,
            Role::PanelPrimary,
            Role::PanelIcon,
            Role::Caption,
            Role::CaptionClose,
        ] {
            for selected in [false, true] {
                for hovered in [false, true] {
                    for pressed in [false, true] {
                        let s = default_style(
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
                        let d = default_style(
                            role,
                            Flags {
                                selected,
                                hovered,
                                pressed,
                                disabled: true,
                                focused: true,
                            },
                        );
                        assert_eq!(d.text, ThemePalette::default().muted().colorref());
                        assert!(!d.indicator && !d.outline);
                    }
                }
            }
        }
    }
    #[test]
    fn section_and_primary_hierarchy_stays_opaque_legible_in_both_presets() {
        for p in [ThemePalette::default(), ThemePalette::light()] {
            let category = button_style(
                Role::PanelCategory,
                Flags {
                    selected: true,
                    focused: true,
                    ..Flags::default()
                },
                &p,
            );
            let inactive = button_style(Role::PanelCategory, Flags::default(), &p);
            assert!(category.indicator && category.outline && !category.left);
            assert_ne!(category.fill, inactive.fill);
            assert_eq!(
                button_style(Role::PanelIcon, Flags::default(), &p).fill,
                None
            ); // solid chrome base, no extra button tile
            let primary = button_style(Role::PanelPrimary, Flags::default(), &p);
            assert_eq!(primary.fill, Some(p.accent().colorref()));
            assert_eq!(primary.text, p.background().colorref());
            let focused_primary = button_style(
                Role::PanelPrimary,
                Flags {
                    focused: true,
                    ..Flags::default()
                },
                &p,
            );
            assert!(!primary.outline && focused_primary.outline);
            assert!(
                contrast(
                    focused_primary.outline_color,
                    focused_primary.fill.unwrap_or(focused_primary.base)
                ) >= 4.5
            );
            for role in [Role::PanelCategory, Role::PanelPrimary, Role::PanelIcon] {
                for flags in [
                    Flags::default(),
                    Flags {
                        focused: true,
                        ..Flags::default()
                    },
                    Flags {
                        hovered: true,
                        ..Flags::default()
                    },
                    Flags {
                        pressed: true,
                        ..Flags::default()
                    },
                    Flags {
                        selected: true,
                        ..Flags::default()
                    },
                ] {
                    let style = button_style(role, flags, &p);
                    assert!(
                        contrast(style.text, style.fill.unwrap_or(style.base)) >= 4.5,
                        "{role:?} {style:?}"
                    );
                }
            }
        }
    }
    #[test]
    fn tabs_keep_indicator_and_toolbar_distinguishes_states() {
        let active = default_style(
            Role::TabTitle,
            Flags {
                selected: true,
                ..Flags::default()
            },
        );
        assert!(active.indicator && active.flat && active.left);
        assert_eq!(
            active.fill,
            Some(ThemePalette::default().toolbar().colorref())
        );
        let idle = default_style(Role::Toolbar, Flags::default());
        let hover = default_style(
            Role::Toolbar,
            Flags {
                hovered: true,
                ..Flags::default()
            },
        );
        let press = default_style(
            Role::Toolbar,
            Flags {
                pressed: true,
                ..Flags::default()
            },
        );
        let selected = default_style(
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
            Icon::MinimizeWindow,
            Icon::MaximizeWindow,
            Icon::RestoreWindow,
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
    fn antialiasing_is_real_and_cached_at_four_monitor_scales() {
        for size in [20, 25, 30, 40] {
            // DPI 100%, 125%, 150%, 200% at 20 DIP.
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
                Icon::MinimizeWindow,
                Icon::MaximizeWindow,
                Icon::RestoreWindow,
            ] {
                let a = glyph_bitmap(
                    icon,
                    size,
                    ThemePalette::default().text().colorref(),
                    ThemePalette::default().background().colorref(),
                );
                assert_eq!(a.len(), (size * size) as usize);
                assert!(a.iter().all(|p| p >> 24 == 255));
                let solid = glyph_bitmap(
                    icon,
                    size,
                    ThemePalette::default().text().colorref(),
                    ThemePalette::default().text().colorref(),
                );
                let blank = glyph_bitmap(
                    icon,
                    size,
                    ThemePalette::default().background().colorref(),
                    ThemePalette::default().background().colorref(),
                );
                assert!(
                    a.iter()
                        .zip(solid.iter())
                        .zip(blank.iter())
                        .any(|((p, f), b)| p != f && p != b),
                    "no AA edge {icon:?}/{size}"
                );
                assert!(a.iter().zip(blank.iter()).any(|(p, b)| p != b));
                assert!(
                    Rc::ptr_eq(
                        &a,
                        &glyph_bitmap(
                            icon,
                            size,
                            ThemePalette::default().text().colorref(),
                            ThemePalette::default().background().colorref()
                        )
                    ),
                    "hot repaint allocated {icon:?}/{size}"
                );
            }
            let left = glyph_bitmap(
                Icon::Back,
                size,
                ThemePalette::default().text().colorref(),
                ThemePalette::default().background().colorref(),
            );
            let right = glyph_bitmap(
                Icon::Forward,
                size,
                ThemePalette::default().text().colorref(),
                ThemePalette::default().background().colorref(),
            );
            for y in 0..size as usize {
                for x in 0..size as usize {
                    assert_eq!(
                        left[y * size as usize + x],
                        right[y * size as usize + (size as usize - 1 - x)]
                    );
                }
            }
        }
        GLYPHS.with(|slot| assert!(slot.borrow().values.len() <= MAX_GLYPH_CACHE));
    }
    #[test]
    fn glyph_cache_is_bounded_even_across_theme_churn() {
        for i in 0..400u32 {
            let _ = glyph_bitmap(
                Icon::Gear,
                20,
                i,
                ThemePalette::default().background().colorref(),
            );
        }
        GLYPHS.with(|slot| {
            let cache = slot.borrow();
            assert_eq!(cache.values.len(), MAX_GLYPH_CACHE);
            assert_eq!(cache.fifo.len(), MAX_GLYPH_CACHE);
        });
    }
    #[test]
    fn real_caption_close_hover_and_focus_keep_both_solid_presets_readable() {
        for p in [ThemePalette::default(), ThemePalette::light()] {
            for role in [Role::Caption, Role::CaptionClose] {
                for flags in [
                    Flags::default(),
                    Flags {
                        hovered: true,
                        focused: true,
                        ..Flags::default()
                    },
                    Flags {
                        pressed: true,
                        focused: true,
                        ..Flags::default()
                    },
                ] {
                    let style = button_style(role, flags, &p);
                    let surface = style.fill.unwrap_or(style.base);
                    assert!(contrast(style.text, surface) >= 4.5);
                    if style.outline {
                        assert!(contrast(style.outline_color, surface) >= 3.0);
                    }
                }
            }
        }
    }
    #[test]
    fn svg_symbols_match_compiled_vector_strokes() {
        let svg = include_str!("window/icons.svg");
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
            Icon::MinimizeWindow,
            Icon::MaximizeWindow,
            Icon::RestoreWindow,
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

#[cfg(any(windows, test))]
pub(crate) mod brand {
    //! Original simple graphite/C mark, rasterized for the native application icon.
    const PATH: &[(f64, f64)] = &[
        (11.5, 4.4),
        (6., 4.4),
        (4.2, 6.2),
        (4.2, 9.8),
        (6., 11.6),
        (11.5, 11.6),
    ];
    fn sample(x: f64, y: f64) -> [u8; 4] {
        // Rounded square: a neutral frame, angular original C mark, and one blue node.
        let qx = (x - 8.).abs() - 4.;
        let qy = (y - 8.).abs() - 4.;
        let corner = qx.max(0.).hypot(qy.max(0.));
        if corner > 3.1 {
            return [0, 0, 0, 0];
        }
        let distance = |a: (f64, f64), b: (f64, f64)| {
            let vx = b.0 - a.0;
            let vy = b.1 - a.1;
            let t = (((x - a.0) * vx + (y - a.1) * vy) / (vx * vx + vy * vy)).clamp(0., 1.);
            (x - a.0 - t * vx).hypot(y - a.1 - t * vy)
        };
        if (x - 11.7).hypot(y - 8.) <= 1.28 {
            return [145, 186, 255, 255];
        }
        if PATH.windows(2).any(|p| distance(p[0], p[1]) <= 0.82) {
            return [232, 236, 241, 255];
        }
        [36, 43, 52, 255]
    }
    fn pixel(x: u32, y: u32, size: u32) -> [u8; 4] {
        let mut sum = [0u32; 3];
        let mut covered = 0u32;
        for dy in 0..4 {
            for dx in 0..4 {
                let sx = (f64::from(x) + (f64::from(dx) + 0.5) / 4.) * 16. / f64::from(size);
                let sy = (f64::from(y) + (f64::from(dy) + 0.5) / 4.) * 16. / f64::from(size);
                let c = sample(sx, sy);
                if c[3] != 0 {
                    covered += 1;
                    for i in 0..3 {
                        sum[i] += u32::from(c[i]);
                    }
                }
            }
        }
        let averaged = |v: u32| v.checked_div(covered).unwrap_or(0) as u8;
        [
            averaged(sum[2]),
            averaged(sum[1]),
            averaged(sum[0]),
            ((covered * 255 + 8) / 16) as u8,
        ]
    }
    /// RT_ICON DIB payload, 32-bit BGRA bottom-up with aligned AND mask.
    pub(crate) fn icon_resource(size: u32) -> Vec<u8> {
        let size = size.clamp(16, 96);
        let mask_stride = size.div_ceil(32) * 4;
        let image_bytes = size * size * 4;
        let mut data = Vec::with_capacity((40 + image_bytes + mask_stride * size) as usize);
        for n in [40, size, size * 2] {
            data.extend(n.to_le_bytes());
        }
        data.extend(1u16.to_le_bytes());
        data.extend(32u16.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        data.extend(image_bytes.to_le_bytes());
        for _ in 0..4 {
            data.extend(0u32.to_le_bytes());
        }
        let mut mask = vec![0u8; (mask_stride * size) as usize];
        for y in (0..size).rev() {
            let row = size - 1 - y;
            for x in 0..size {
                let p = pixel(x, y, size);
                data.extend(p);
                if p[3] == 0 {
                    mask[(row * mask_stride + x / 8) as usize] |= 1 << (7 - x % 8);
                }
            }
        }
        data.extend(mask);
        data
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn dib_sizes_and_alpha_mask_are_valid() {
            for size in [16, 24, 32, 48, 64, 96] {
                let data = icon_resource(size);
                let stride = size.div_ceil(32) * 4;
                assert_eq!(data.len(), (40 + size * size * 4 + stride * size) as usize);
                assert_eq!(u32::from_le_bytes(data[0..4].try_into().unwrap()), 40);
                assert_eq!(u32::from_le_bytes(data[4..8].try_into().unwrap()), size);
                assert_eq!(
                    u32::from_le_bytes(data[8..12].try_into().unwrap()),
                    size * 2
                );
                let pixels = &data[40..(40 + size * size * 4) as usize];
                assert_eq!(pixels[3], 0);
                assert!(pixels.as_chunks::<4>().0.contains(&[255, 186, 145, 255]));
                assert!(pixels.as_chunks::<4>().0.contains(&[241, 236, 232, 255]));
                let mask = &data[(40 + size * size * 4) as usize..];
                for y in 0..size {
                    for x in 0..size {
                        let a = pixels[((y * size + x) * 4 + 3) as usize];
                        let bit = mask[(y * stride + x / 8) as usize] & (1 << (7 - x % 8));
                        assert_eq!(bit != 0, a == 0);
                    }
                }
            }
        }
        #[test]
        fn bundled_ico_has_exact_generated_dibs() {
            let ico = include_bytes!("window/brand.ico");
            assert_eq!(&ico[..6], &[0, 0, 1, 0, 4, 0]);
            for (i, size) in [16u32, 32, 48, 64].into_iter().enumerate() {
                let pos = 6 + i * 16;
                assert_eq!(ico[pos], size as u8);
                assert_eq!(ico[pos + 1], size as u8);
                let len = u32::from_le_bytes(ico[pos + 8..pos + 12].try_into().unwrap()) as usize;
                let offset =
                    u32::from_le_bytes(ico[pos + 12..pos + 16].try_into().unwrap()) as usize;
                assert_eq!(&ico[offset..offset + len], icon_resource(size));
            }
        }
    }
}

#[cfg(any(windows, test))]
pub(crate) mod feedback {
    //! A visible action/warning and a deferred idle status share one lifetime.
    //! Ordinary idle/loading and passive hover never create a permanent bar.
    use std::time::{Duration, Instant};
    const ACTION_HOLD: Duration = Duration::from_secs(5);

    pub(crate) struct Status {
        message: String,
        until: Option<Instant>,
        deferred_idle: Option<String>,
    }
    impl Default for Status {
        fn default() -> Self {
            Self {
                message: "Готово".into(),
                until: None,
                deferred_idle: None,
            }
        }
    }
    impl Status {
        pub(crate) fn message(&self) -> &str {
            &self.message
        }
        pub(crate) fn visible(&self, now: Instant) -> bool {
            self.until.is_some_and(|end| now < end)
        }
        pub(crate) fn set(&mut self, message: &str, now: Instant) {
            let text = message.trim();
            let idle = text.is_empty()
                || matches!(text, "Готово" | "Готово." | "Загрузка…" | "Загрузка...");
            if idle && self.visible(now) {
                // A navigation can finish while a privacy/action warning is
                // visible. Keep that warning for its full hold, then expose
                // the latest genuine navigation status rather than stale text.
                self.deferred_idle = Some(message.into());
            } else {
                self.message = message.into();
                self.until = (!idle).then_some(now + ACTION_HOLD);
                self.deferred_idle = None;
            }
        }
        pub(crate) fn expire(&mut self, now: Instant) -> bool {
            if !self.until.is_some_and(|end| now >= end) {
                return false;
            }
            self.until = None;
            if let Some(idle) = self.deferred_idle.take() {
                self.message = idle;
            }
            true
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn completed_navigation_cannot_hide_active_warning_but_updates_after_hold() {
            let now = Instant::now();
            let mut s = Status::default();
            s.set("Cookie удалены и сохранены.", now);
            let later = now + Duration::from_secs(2);
            s.set("Загрузка…", later);
            s.set("Готово.", later + Duration::from_millis(100));
            assert_eq!(s.message(), "Cookie удалены и сохранены.");
            assert!(s.visible(later));
            assert!(!s.expire(now + ACTION_HOLD - Duration::from_millis(1)));
            assert!(s.expire(now + ACTION_HOLD));
            assert!(!s.visible(now + ACTION_HOLD));
            assert_eq!(s.message(), "Готово.");
            assert!(!s.expire(now + ACTION_HOLD));
        }
        #[test]
        fn newer_meaningful_action_supersedes_stale_deferred_idle() {
            let now = Instant::now();
            let mut s = Status::default();
            s.set("Закладка добавлена.", now);
            s.set("Готово.", now + Duration::from_secs(1));
            s.set("Ошибка перехода", now + Duration::from_secs(2));
            assert!(!s.expire(now + ACTION_HOLD));
            assert_eq!(s.message(), "Ошибка перехода");
            assert!(s.expire(now + ACTION_HOLD + Duration::from_secs(2)));
            assert_eq!(s.message(), "Ошибка перехода");
            assert!(!s.visible(now + ACTION_HOLD + Duration::from_secs(2)));
        }
        #[test]
        fn feedback_appears_only_for_meaningful_actions_and_expires() {
            let now = Instant::now();
            for idle in ["", "Готово", "Готово.", " Загрузка… ", "Загрузка..."]
            {
                let mut s = Status::default();
                s.set(idle, now);
                assert_eq!(s.message(), idle);
                assert!(!s.visible(now));
            }
            for action in [
                "Ошибка перехода",
                "Закладка добавлена.",
                "Загрузка завершена",
                "Нужен адрес HTTPS",
            ] {
                let mut s = Status::default();
                s.set(action, now);
                assert_eq!(s.message(), action);
                assert!(s.visible(now));
                assert!(s.visible(now + ACTION_HOLD - Duration::from_millis(1)));
                assert!(!s.visible(now + ACTION_HOLD));
                assert!(s.expire(now + ACTION_HOLD));
                assert_eq!(s.message(), action);
            }
        }
    }
}

#[cfg(any(windows, test))]
pub(crate) mod history {
    //! History presentation is derived from already-redacted URLs, never arbitrary page titles.
    const VISIBLE_LIMIT: usize = 200;
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct HistoryRow {
        pub url: String,
        pub caption: String,
    }
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) struct HistoryRows {
        pub total: usize,
        pub rows: Vec<HistoryRow>,
    }
    pub(crate) fn present(rows: &[(String, String)]) -> HistoryRows {
        let mut result = HistoryRows {
            total: 0,
            rows: Vec::new(),
        };
        for (_, raw) in rows {
            let Ok(parsed) = url::Url::parse(raw) else {
                continue;
            };
            // The host model performs full redaction. Reject unexpected unredacted input
            // rather than displaying a query, fragment, credentials or unsupported scheme.
            if !matches!(parsed.scheme(), "http" | "https")
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
            {
                continue;
            }
            let Some(host) = parsed.host_str() else {
                continue;
            };
            result.total += 1;
            if result.rows.len() >= VISIBLE_LIMIT {
                continue;
            }
            let port = parsed.port().map_or_else(String::new, |p| format!(":{p}"));
            let caption = format!("{}://{host}{port}{}", parsed.scheme(), parsed.path());
            result.rows.push(HistoryRow {
                url: raw.clone(),
                caption,
            });
        }
        result
    }
    impl HistoryRows {
        pub(crate) fn summary(&self) -> String {
            if self.total > self.rows.len() {
                format!("Последние {} из {}", self.rows.len(), self.total)
            } else {
                format!("Записей: {}", self.total)
            }
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn history_labels_are_redacted_and_preserve_exact_click_identity() {
            let rows = vec![
                (
                    "private title".into(),
                    "https://example.invalid:8443/path".into(),
                ),
                (
                    "ignored".into(),
                    "https://example.invalid/?query=ignored".into(),
                ),
                ("ignored".into(), "https://example.invalid/#fragment".into()),
                ("ignored".into(), "https://example.invalid/other".into()),
            ];
            let p = present(&rows);
            assert_eq!(p.total, 2);
            assert_eq!(
                p.rows[0],
                HistoryRow {
                    url: rows[0].1.clone(),
                    caption: "https://example.invalid:8443/path".into()
                }
            );
            assert_eq!(p.rows[1].url, rows[3].1);
            assert!(!p.rows[0].caption.contains("private"));
            assert_eq!(p.summary(), "Записей: 2");
        }
        #[test]
        fn history_caps_widget_rows_but_reports_total() {
            let rows = (0..500)
                .map(|i| (String::new(), format!("https://example.invalid/{i}")))
                .collect::<Vec<_>>();
            let p = present(&rows);
            assert_eq!(p.total, 500);
            assert_eq!(p.rows.len(), 200);
            assert_eq!(p.rows[0].url, rows[0].1);
            assert_eq!(p.rows[199].url, rows[199].1);
            assert_eq!(p.summary(), "Последние 200 из 500");
        }
        #[test]
        fn scheme_is_visible_and_action_url_remains_exact() {
            let input = vec![
                (String::new(), "http://example.invalid/a".into()),
                (String::new(), "https://example.invalid/a".into()),
            ];
            let p = present(&input);
            assert_ne!(p.rows[0].caption, p.rows[1].caption);
            assert_ne!(p.rows[0].url, p.rows[1].url);
        }
    }
}
