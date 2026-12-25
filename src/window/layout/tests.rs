use super::*;
fn inside(r: BoxPx, w: i32, h: i32) {
    assert!(
        r.x >= 0 && r.y >= 0 && r.w >= 0 && r.h >= 0 && r.x + r.w <= w && r.y + r.h <= h,
        "{r:?} outside {w}x{h}"
    );
}
fn disjoint(a: BoxPx, b: BoxPx) {
    if a.usable() && b.usable() {
        assert!(
            a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y,
            "overlap {a:?} {b:?}"
        );
    }
}
#[test]
fn desktop_and_narrow_toolbar_never_overlaps_or_leaves_bounds() {
    for dpi in [72, 96, 120, 144, 168, 192, 240, 288] {
        for w in [
            0, 1, 99, 360, 480, 610, 720, 854, 1024, 1280, 1920, 2560, 3840,
        ] {
            for h in [0, 1, 90, 370, 480, 720, 1080] {
                for panel in [false, true] {
                    let p = chrome_layout(w, h, dpi, false, panel);
                    let mut items = p.nav.to_vec();
                    items.push(p.address_shell);
                    inside(p.address, w, h);
                    assert!(
                        p.address.x >= p.address_shell.x
                            && p.address.y >= p.address_shell.y
                            && p.address.x + p.address.w <= p.address_shell.x + p.address_shell.w
                            && p.address.y + p.address.h <= p.address_shell.y + p.address_shell.h
                    );
                    inside(p.toolbar, w, h);
                    items.extend(p.tools);
                    items.push(p.viewport);
                    for (i, &item) in items.iter().enumerate() {
                        inside(item, w, h);
                        for &other in &items[i + 1..] {
                            disjoint(item, other);
                        }
                    }
                    inside(p.status, w, h);
                }
            }
        }
    }
}
#[test]
fn readable_address_in_compact_and_full_width() {
    for dpi in [96, 120, 144, 192, 240] {
        for dip in [420, 480, 610, 900, 1440] {
            let w = scale(dpi, dip);
            let h = scale(dpi, 370);
            let p = chrome_layout(w, h, dpi, false, false);
            assert!(
                p.address.w >= scale(dpi, 156),
                "dpi={dpi} dip={dip} address={:?}",
                p.address
            );
            assert!(p.address.h >= scale(dpi, 24));
            assert!(
                p.tools
                    .iter()
                    .all(|r| r.usable() && r.w >= scale(dpi, 28) && r.h >= scale(dpi, 32))
            );
            assert!(p.viewport.h >= scale(dpi, 230));
        }
    }
}
#[test]
fn fullscreen_has_no_chrome() {
    let p = chrome_layout(800, 600, 192, true, true);
    assert_eq!(
        p.viewport,
        BoxPx {
            x: 0,
            y: 0,
            w: 800,
            h: 600
        }
    );
    assert!(!p.address.usable());
    assert!(p.nav.into_iter().chain(p.tools).all(|r| !r.usable()));
}
#[test]
fn overflow_keeps_active_tab_and_new_button_reachable() {
    for dpi in [96, 144, 192, 240] {
        for dip in [420, 610, 1280, 1920] {
            let w = scale(dpi, dip);
            let h = scale(dpi, 600);
            for count in [0, 1, 2, 7, 20, 100] {
                for active in 0..count.max(1) {
                    let l = tab_layout(w, h, dpi, count, active);
                    assert!(l.new_tab.usable());
                    inside(l.new_tab, w, h);
                    if count > 0 {
                        assert!(l.tab(active).is_some());
                    }
                    let mut boxes = vec![l.new_tab, l.previous, l.next];
                    for i in l.start..l.start + l.count {
                        let (a, b) = l.tab(i).unwrap();
                        boxes.push(a);
                        boxes.push(b);
                    }
                    for (i, &a) in boxes.iter().enumerate() {
                        inside(a, w, h);
                        for &b in &boxes[i + 1..] {
                            disjoint(a, b);
                        }
                    }
                    if l.count < count {
                        assert!(l.previous.usable() && l.next.usable());
                    }
                }
            }
        }
    }
}
#[test]
fn panel_keyboard_and_wheel_offsets_clamp_to_last_full_page() {
    let rows = [30, 57, 30, 57, 30, 57];
    assert_eq!(
        panel_scroll(&rows, 87, 0),
        PanelScroll {
            start: 0,
            end: 2,
            max_start: 4
        }
    );
    assert_eq!(
        panel_scroll(&rows, 87, 999),
        PanelScroll {
            start: 4,
            end: 6,
            max_start: 4
        }
    );
    assert_eq!(
        panel_scroll(&rows, 300, 999),
        PanelScroll {
            start: 0,
            end: 6,
            max_start: 0
        }
    );
    assert_eq!(
        panel_scroll(&[], 100, 999),
        PanelScroll {
            start: 0,
            end: 0,
            max_start: 0
        }
    );
}

#[test]
fn history_header_reserves_controls_and_rows() {
    for dpi in [96, 120, 144, 192, 240] {
        assert!(panel_list_top(dpi, true) >= scale(dpi, 91));
        assert!(panel_list_top(dpi, true) > panel_list_top(dpi, false));
        let h = scale(dpi, 370);
        let p = chrome_layout(scale(dpi, 420), h, dpi, false, true);
        assert!(p.viewport.h - panel_list_top(dpi, true) >= scale(dpi, 100));
    }
}

#[test]
fn settings_wrapped_status_is_bounded_and_responsive() {
    let t = "Обновление проверено. Доступен проверенный релиз браузера, файл открывается только по вашему запросу.";
    for dpi in [96, 120, 144, 192, 240] {
        let narrow = wrapped_text_dip(t, scale(dpi, 160), dpi, 96);
        let wide = wrapped_text_dip(t, scale(dpi, 320), dpi, 96);
        assert!(narrow >= wide);
        assert!((24..=96).contains(&wide));
        assert!((24..=96).contains(&narrow));
        assert_eq!(wrapped_text_dip("", scale(dpi, 200), dpi, 96), 24);
    }
}

#[test]
fn bookmark_pages_reach_all_entries_and_clamp_after_removal() {
    for len in [0usize, 1, 199, 200, 201, 4096] {
        let mut next = 0;
        for page in 0..len.div_ceil(BOOKMARK_PAGE_SIZE).max(1) {
            let (start, end, actual) = bookmark_range(len, page);
            assert_eq!(actual, page);
            assert_eq!(start, next);
            assert!(end - start <= BOOKMARK_PAGE_SIZE);
            next = end;
        }
        assert_eq!(next, len);
        let (_, end, _) = bookmark_range(len, usize::MAX);
        assert_eq!(end, len);
    }
}

#[test]
fn placement_plan_preserves_hide_show_resize_and_retry() {
    use ChildPlacement::*;
    let small = BoxPx {
        x: 0,
        y: 78,
        w: 800,
        h: 500,
    };
    let wide = BoxPx { w: 1280, ..small };
    assert_eq!(
        Unknown.plan(Hidden),
        Some(ChildChange {
            rect: None,
            visible: Some(false)
        })
    );
    assert_eq!(Hidden.plan(Hidden), None);
    assert_eq!(
        Hidden.plan(Shown(small)),
        Some(ChildChange {
            rect: Some(small),
            visible: Some(true)
        })
    );
    assert_eq!(Shown(small).plan(Shown(small)), None);
    assert_eq!(
        Shown(small).plan(Shown(wide)),
        Some(ChildChange {
            rect: Some(wide),
            visible: None
        })
    );
    assert_eq!(
        Shown(wide).plan(Hidden),
        Some(ChildChange {
            rect: None,
            visible: Some(false)
        })
    );
    // New HWND / failed operation / DPI transition starts unknown and must
    // retry even when the previous generation requested identical dimensions.
    assert_eq!(Unknown.plan(Shown(small)), Hidden.plan(Shown(small)));
}

#[test]
fn actual_placement_planner_suppresses_redundant_native_writes() {
    use ChildPlacement::*;
    // 30 loaded native tab containers. Only the exact active one is visible.
    // Seed them as after successful construction and first layout. Count *plans*,
    // not Windows time or FPS. Hidden sibling rectangles remain deliberately unknown.
    let initial = BoxPx {
        x: 0,
        y: 78,
        w: 800,
        h: 500,
    };
    let mut placements = [Hidden; 30];
    placements[0] = Shown(initial);
    let mut plans = 0;
    for _ in 0..120 {
        for (i, state) in placements.iter_mut().enumerate() {
            let desired = if i == 0 { Shown(initial) } else { Hidden };
            if state.plan(desired).is_some() {
                plans += 1;
                *state = desired;
            }
        }
    }
    assert_eq!(plans, 0); // previous path issued 120*(29 + 1 + 1) native parent writes
    // 120 distinct active dimensions: only 120 position writes; no hide/show.
    for step in 1..=120 {
        let next = BoxPx {
            w: initial.w + step,
            ..initial
        };
        for (i, state) in placements.iter_mut().enumerate() {
            let desired = if i == 0 { Shown(next) } else { Hidden };
            if let Some(change) = state.plan(desired) {
                assert_eq!(change.visible, None);
                plans += 1;
                *state = desired;
            }
        }
    }
    assert_eq!(plans, 120);
    // Switch to a previously hidden browser. Exactly one previous hide and one
    // current show/position, and the 28 other loaded tabs remain untouched.
    let next = BoxPx {
        w: initial.w + 120,
        ..initial
    };
    let changes: Vec<_> = placements
        .iter()
        .enumerate()
        .filter_map(|(i, state)| state.plan(if i == 17 { Shown(next) } else { Hidden }))
        .collect();
    assert_eq!(
        changes,
        [
            ChildChange {
                rect: None,
                visible: Some(false)
            },
            ChildChange {
                rect: Some(next),
                visible: Some(true)
            }
        ]
    );
}
