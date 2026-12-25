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
                    assert_eq!(
                        p.viewport.y + p.viewport.h,
                        h,
                        "no reserved footer at {w}x{h}/{dpi}"
                    );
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

#[test]
fn native_desktop_geometry_has_aligned_hitboxes_panel_edges_and_caption() {
    // Exact client coordinate systems, not synthetic GPU or desktop captures.
    for (width, height) in [(1004, 700), (1920, 1080)] {
        let dpi = 96;
        let p = chrome_layout(width, height, dpi, false, true);
        assert_eq!(p.address_shell.y, 40);
        assert_eq!(p.address_shell.h, 36);
        assert_eq!(p.toolbar.y, 36);
        assert_eq!(p.viewport.y, 80);
        for hit in p.nav.into_iter().chain(p.tools) {
            assert_eq!(hit.y, 40);
            assert_eq!((hit.w, hit.h), (36, 36));
        }
        assert_eq!(
            p.address.y * 2 + p.address.h,
            p.address_shell.y * 2 + p.address_shell.h
        );
        for sep in tool_separators(p, dpi) {
            assert!(sep.usable());
            for tool in p.tools {
                disjoint(sep, tool);
            }
        }
        let frame = panel_frame(p.viewport, width, dpi);
        assert_eq!(frame.content.x, p.viewport.w + 12);
        assert_eq!(frame.content.w, 336);
        assert_eq!(frame.title.x, frame.content.x);
        assert_eq!(frame.actions[2].x + frame.actions[2].w, width - 12);
        for a in frame.actions {
            assert_eq!(a.y, 88);
            assert_eq!((a.w, a.h), (32, 32));
            disjoint(a, frame.title);
        }
        assert_eq!(frame.divider.x, frame.content.x);
        assert_eq!(frame.divider.w, frame.content.w);
        let caption = caption_frame(width, height, dpi);
        assert_eq!(caption.tab_right, caption.drag.x - scale(dpi, 4));
        for count in [1, 3, 20, 256] {
            let tabs = tab_layout(width, height, dpi, count, count - 1);
            disjoint(caption.drag, tabs.new_tab);
            disjoint(caption.drag, tabs.previous);
            disjoint(caption.drag, tabs.next);
            for i in tabs.start..tabs.start + tabs.count {
                let (a, b) = tabs.tab(i).unwrap();
                disjoint(caption.drag, a);
                disjoint(caption.drag, b);
                assert_eq!(a.y, tabs.new_tab.y);
                assert_eq!(b.y, tabs.new_tab.y);
            }
        }
    }
}
#[test]
fn compact_and_mixed_dpi_panel_header_and_group_gutters_never_overlap() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        for dip in [420, 480, 610, 720, 854, 1004, 1280, 1920] {
            let width = scale(dpi, dip);
            let height = scale(dpi, 370);
            let p = chrome_layout(width, height, dpi, false, true);
            let frame = panel_frame(p.viewport, width, dpi);
            let items = [
                frame.title,
                frame.actions[0],
                frame.actions[1],
                frame.actions[2],
                frame.divider,
            ];
            for (i, &item) in items.iter().enumerate() {
                inside(item, width, height);
                assert!(item.x >= frame.content.x);
                assert!(item.x + item.w <= frame.content.x + frame.content.w);
                for &other in &items[i + 1..] {
                    disjoint(item, other);
                }
            }
            for sep in tool_separators(p, dpi) {
                inside(sep, width, height);
                for tool in p.tools {
                    disjoint(sep, tool);
                }
            }
        }
    }
}
#[test]
fn real_measured_height_uses_grid_without_old_blank_line_guess() {
    assert_eq!(measured_row_height(17, 96, 16, 96, 4, 500), 24);
    assert_eq!(measured_row_height(34, 96, 16, 96, 4, 500), 40);
    assert_eq!(measured_row_height(51, 96, 16, 96, 4, 500), 56);
    assert_eq!(measured_row_height(1000, 96, 16, 96, 4, 500), 100);
    assert_eq!(measured_row_height(1000, 96, 16, 96, 4, 60), 60);
    assert_eq!(measured_row_height(34, 192, 16, 96, 4, 1000), 48);
}

#[test]
fn actual_caption_buttons_and_drag_gap_share_one_tab_row_at_all_supported_scales() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        for dip in [404, 420, 480, 610, 854, 1004, 1920] {
            let w = scale(dpi, dip);
            let h = scale(dpi, 370);
            let frame = caption_frame(w, h, dpi);
            assert_eq!(frame.buttons[2].x + frame.buttons[2].w, w - scale(dpi, 8));
            assert_eq!(frame.drag.w, scale(dpi, 32));
            assert_eq!(frame.tab_right, frame.drag.x - scale(dpi, 4));
            assert!(frame.drag.x + frame.drag.w <= frame.buttons[0].x);
            for (i, &r) in frame.buttons.iter().enumerate() {
                inside(r, w, h);
                assert_eq!((r.w, r.h), (scale(dpi, 44), scale(dpi, 32)));
                assert_eq!(r.y, scale(dpi, 4));
                disjoint(r, frame.drag);
                for &other in &frame.buttons[i + 1..] {
                    disjoint(r, other);
                }
            }
            for count in [0usize, 1, 3, 7, 256] {
                let active = count.saturating_sub(1);
                let t = tab_layout(w, h, dpi, count, active);
                assert!(t.new_tab.usable());
                if count > 0 {
                    assert!(t.tab(active).is_some());
                }
                let mut boxes = vec![t.previous, t.next, t.new_tab];
                for i in t.start..t.start + t.count {
                    let (a, b) = t.tab(i).unwrap();
                    boxes.extend([a, b]);
                }
                boxes.extend(frame.buttons);
                for r in boxes {
                    if r.usable() {
                        disjoint(r, frame.drag);
                        assert!(!caption_drag_point(
                            w,
                            h,
                            dpi,
                            count,
                            active,
                            r.x + r.w / 2,
                            r.y + r.h / 2
                        ));
                    }
                }
                assert!(caption_drag_point(
                    w,
                    h,
                    dpi,
                    count,
                    active,
                    frame.drag.x + frame.drag.w / 2,
                    frame.drag.y + frame.drag.h / 2
                ));
                assert!(!caption_drag_point(
                    w,
                    h,
                    dpi,
                    count,
                    active,
                    frame.drag.x,
                    scale(dpi, 40)
                ));
            }
            assert_eq!(
                chrome_layout(w, h, dpi, false, false).toolbar.y,
                scale(dpi, 36)
            );
        }
    }
}
#[test]
fn maximized_caption_keeps_work_area_top_and_native_frame_fallback() {
    assert_eq!(maximized_caption_top(100, 136, 8, None), 108);
    assert_eq!(maximized_caption_top(-500, -428, 16, None), -484);
    // Maximized outer frame starts outside the work area on a monitor with a top taskbar.
    assert_eq!(maximized_caption_top(32, 68, 8, Some(40)), 40);
    assert_eq!(maximized_caption_top(-728, -680, 8, Some(-720)), -720);
    // Never expand beyond the proposed window or above an already smaller default client.
    assert_eq!(maximized_caption_top(100, 108, 8, Some(0)), 100);
    assert_eq!(maximized_caption_top(100, 105, 8, None), 105);
}
#[test]
fn fallback_resize_is_only_outside_the_actual_client_and_keeps_corners() {
    use ResizeEdge::*;
    for dpi in [96, 144, 192] {
        let w = scale(dpi, 1004);
        let h = scale(dpi, 700);
        let corner = scale(dpi, 12);
        assert_eq!(resize_edge(w, h, -1, h / 2, corner), Some(Left));
        assert_eq!(resize_edge(w, h, w, h / 2, corner), Some(Right));
        assert_eq!(resize_edge(w, h, w / 2, -1, corner), Some(Top));
        assert_eq!(resize_edge(w, h, w / 2, h, corner), Some(Bottom));
        assert_eq!(resize_edge(w, h, 1, -1, corner), Some(TopLeft));
        assert_eq!(resize_edge(w, h, w - 1, -1, corner), Some(TopRight));
        assert_eq!(resize_edge(w, h, -1, h - 1, corner), Some(BottomLeft));
        assert_eq!(resize_edge(w, h, w, h - 1, corner), Some(BottomRight));
        for (x, y) in [
            (0, 0),
            (w - 1, 0),
            (0, h - 1),
            (w - 1, h - 1),
            (w / 2, h / 2),
        ] {
            assert_eq!(resize_edge(w, h, x, y, corner), None);
        }
    }
}

#[test]
fn minimized_icon_geometry_never_becomes_a_real_engine_viewport() {
    // Native c4 Win32 receipts measured 988x580 -> 14x14 -> 988x580
    // with an irreversible scroll reset. An iconic non-zero client is no
    // more usable than zero dimensions; restored real geometry is allowed.
    let normal = BoxPx {
        x: 0,
        y: 80,
        w: 988,
        h: 580,
    };
    for (w, h) in [(0, 0), (1, 1), (14, 14), (160, 30), (988, 580)] {
        let viewport = BoxPx { x: 0, y: 0, w, h };
        assert!(!surface_layout_allowed(true, viewport));
    }
    assert!(!surface_layout_allowed(false, BoxPx::default()));
    assert!(!surface_layout_allowed(false, BoxPx { w: 0, ..normal }));
    assert!(!surface_layout_allowed(false, BoxPx { h: 0, ..normal }));
    assert!(surface_layout_allowed(false, normal));
}

#[test]
fn five_tools_and_full_height_page_with_or_without_temporary_feedback() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        for (dip_w, dip_h) in [(420, 370), (854, 480), (1004, 700), (1920, 1080)] {
            let (w, h) = (scale(dpi, dip_w), scale(dpi, dip_h));
            for panel in [false, true] {
                let c = chrome_layout(w, h, dpi, false, panel);
                assert_eq!(c.tools.len(), 5);
                assert_eq!(c.viewport.y + c.viewport.h, h);
                assert!(c.tools.iter().all(|r| r.usable()));
                // Toast is genuine overlay: it stays inside the page viewport,
                // never reserves a footer, never overlaps toolbar controls or panel.
                for measured in [scale(dpi, 16), scale(dpi, 48), scale(dpi, 180)] {
                    let toast = feedback_box(c.viewport, dpi, measured);
                    assert!(toast.usable());
                    inside(toast, w, h);
                    assert!(toast.x >= c.viewport.x && toast.y >= c.viewport.y);
                    assert!(toast.x + toast.w <= c.viewport.x + c.viewport.w);
                    assert!(toast.y + toast.h <= c.viewport.y + c.viewport.h);
                    assert!(toast.w <= scale(dpi, 400));
                    assert!(toast.h <= scale(dpi, 112));
                    for r in c.nav.into_iter().chain(c.tools).chain([c.address_shell]) {
                        disjoint(toast, r);
                    }
                    assert_eq!(c.viewport, chrome_layout(w, h, dpi, false, panel).viewport);
                }
            }
        }
    }
    assert!(
        !feedback_box(
            BoxPx {
                x: 0,
                y: 0,
                w: 50,
                h: 50
            },
            96,
            16
        )
        .usable()
    );
}

#[test]
fn restored_caption_has_no_native_top_band_at_any_scale() {
    for dpi in [96, 120, 144, 168, 192, 240] {
        let border_x = scale(dpi, 8);
        let border_y = scale(dpi, 9);
        let outer = BoxPx {
            x: -1130,
            y: -640,
            w: scale(dpi, 1120),
            h: scale(dpi, 760),
        };
        let actual = restored_client_area(outer, border_x, border_y);
        assert_eq!(actual.y, outer.y);
        assert_eq!(actual.x, outer.x + border_x);
        assert_eq!(actual.x + actual.w, outer.x + outer.w - border_x);
        assert_eq!(actual.y + actual.h, outer.y + outer.h - border_y);
        let frame = caption_frame(actual.w, actual.h, dpi);
        let top = scale(dpi, 4);
        assert_eq!(
            top_resize_edge(actual.w, actual.h, dpi, actual.w / 2, 0),
            Some(ResizeEdge::Top)
        );
        assert_eq!(
            top_resize_edge(actual.w, actual.h, dpi, 0, top - 1),
            Some(ResizeEdge::TopLeft)
        );
        assert_eq!(
            top_resize_edge(actual.w, actual.h, dpi, actual.w - 1, top - 1),
            Some(ResizeEdge::TopRight)
        );
        for b in frame.buttons {
            assert_eq!(b.y, top);
            assert_eq!(
                top_resize_edge(actual.w, actual.h, dpi, b.x + b.w / 2, b.y),
                None
            );
        }
        assert_eq!(
            top_resize_edge(actual.w, actual.h, dpi, frame.drag.x, top),
            None
        );
    }
    let tiny = restored_client_area(
        BoxPx {
            x: 1,
            y: 2,
            w: 1,
            h: 1,
        },
        9,
        9,
    );
    assert_eq!(
        tiny,
        BoxPx {
            x: 1,
            y: 2,
            w: 1,
            h: 0
        }
    );
}
