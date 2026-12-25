//! Device-pixel geometry only. No Win32 calls, so it can be tested independently.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BoxPx {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl BoxPx {
    fn clipped(x: i32, y: i32, w: i32, h: i32, width: i32, height: i32) -> Self {
        let x = x.clamp(0, width);
        let y = y.clamp(0, height);
        Self {
            x,
            y,
            w: w.clamp(0, width - x),
            h: h.clamp(0, height - y),
        }
    }
    pub(super) fn usable(self) -> bool {
        self.w > 0 && self.h > 0
    }
}

pub(super) fn scale(dpi: u32, dip: i32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi.min(768) };
    ((i64::from(dpi) * i64::from(dip) + 48) / 96) as i32
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ChromeLayout {
    pub nav: [BoxPx; 3],
    pub address: BoxPx,
    pub tools: [BoxPx; 8],
    pub viewport: BoxPx,
    pub status: BoxPx,
}

pub(super) fn chrome_layout(
    width: i32,
    height: i32,
    dpi: u32,
    full: bool,
    panel: bool,
) -> ChromeLayout {
    let (width, height) = (width.max(0), height.max(0));
    let s = |n| scale(dpi, n);
    let mut result = ChromeLayout {
        nav: [BoxPx::default(); 3],
        address: BoxPx::default(),
        tools: [BoxPx::default(); 8],
        viewport: BoxPx {
            x: 0,
            y: 0,
            w: width,
            h: height,
        },
        status: BoxPx::default(),
    };
    if full {
        return result;
    }
    let margin = s(6).min(width / 2);
    let inner = (width - 2 * margin).max(0);
    let gap = s(3).min(inner / 12);
    let nominal = s(31).max(1);
    // Reserve a real address field before trying to fit tools on one row.
    let narrow = inner < 11 * nominal + 12 * gap + s(156);
    let nav_budget = if narrow {
        (inner - s(90).min(inner / 2) - 3 * gap).max(0)
    } else {
        3 * nominal
    };
    let nav_w = nominal.min(nav_budget / 3);
    let y = s(39);
    let bh = s(30);
    let mut x = margin;
    for r in &mut result.nav {
        *r = BoxPx::clipped(x, y, nav_w, bh, width, height);
        x += nav_w + gap;
    }
    let tool_w = if narrow {
        nominal.min((inner - 7 * gap).max(0) / 8)
    } else {
        nominal
    };
    let tool_total = 8 * tool_w + 7 * gap;
    let tool_left = (width - margin - tool_total).max(margin);
    let address_end = if narrow {
        width - margin
    } else {
        (tool_left - gap).max(x)
    };
    result.address = BoxPx::clipped(x, y + s(2), (address_end - x).max(0), s(26), width, height);
    let tools_y = if narrow { s(73) } else { y };
    for (i, r) in result.tools.iter_mut().enumerate() {
        *r = BoxPx::clipped(
            tool_left + i as i32 * (tool_w + gap),
            tools_y,
            tool_w,
            bh,
            width,
            height,
        );
    }
    let top = (if narrow { s(109) } else { s(75) }).min(height);
    let bottom = (height - s(25)).max(top);
    let panel_width = if panel {
        s(350).min(width.saturating_mul(55) / 100)
    } else {
        0
    };
    result.viewport = BoxPx {
        x: 0,
        y: top,
        w: width - panel_width,
        h: bottom - top,
    };
    result.status = BoxPx::clipped(
        margin,
        (height - s(21)).max(top),
        (width - 2 * margin).max(0),
        s(18),
        width,
        height,
    );
    result
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TabLayout {
    pub start: usize,
    pub count: usize,
    left: i32,
    tab_w: i32,
    width: i32,
    height: i32,
    dpi: u32,
    pub previous: BoxPx,
    pub next: BoxPx,
    pub new_tab: BoxPx,
}
impl TabLayout {
    pub(super) fn tab(self, index: usize) -> Option<(BoxPx, BoxPx)> {
        if index < self.start || index - self.start >= self.count {
            return None;
        }
        let s = |n| scale(self.dpi, n);
        let x = self.left + (index - self.start) as i32 * self.tab_w;
        let close = s(22).min(self.tab_w / 3);
        let gap = s(2).min(self.tab_w / 5);
        let title = (self.tab_w - close - gap).max(0);
        Some((
            BoxPx::clipped(x, s(3), title, s(31), self.width, self.height),
            BoxPx::clipped(x + title, s(3), close, s(31), self.width, self.height),
        ))
    }
}
pub(super) fn tab_layout(
    width: i32,
    height: i32,
    dpi: u32,
    count: usize,
    active: usize,
) -> TabLayout {
    let (width, height) = (width.max(0), height.max(0));
    let s = |n| scale(dpi, n);
    let margin = s(6).min(width / 2);
    let inner = (width - 2 * margin).max(0);
    let plus = s(29).min(inner);
    let gap = s(3).min(inner / 8);
    let normal = (inner - plus - gap).max(0);
    let min_tab = s(92).max(1);
    let overflow = count > ((normal / min_tab).max(1) as usize);
    let arrow = if overflow {
        s(25).min((inner - plus - 3 * gap).max(0) / 3)
    } else {
        0
    };
    let reserve = plus + gap + if overflow { 2 * (arrow + gap) } else { 0 };
    let avail = (inner - reserve).max(0);
    let shown = if count == 0 || avail < s(34) {
        0
    } else {
        ((avail / min_tab).max(1) as usize).min(count)
    };
    let start = if shown == 0 {
        0
    } else {
        active
            .min(count - 1)
            .saturating_sub(shown - 1)
            .min(count - shown)
    };
    let tab_w = if shown == 0 {
        0
    } else {
        (avail / shown as i32).min(s(230))
    };
    let mut x = margin + tab_w * shown as i32;
    let mut previous = BoxPx::default();
    let mut next = BoxPx::default();
    if overflow {
        previous = BoxPx::clipped(x, s(3), arrow, s(31), width, height);
        x += arrow + gap;
        next = BoxPx::clipped(x, s(3), arrow, s(31), width, height);
        x += arrow + gap;
    }
    let new_tab = BoxPx::clipped(x, s(3), plus, s(31), width, height);
    TabLayout {
        start,
        count: shown,
        left: margin,
        tab_w,
        width,
        height,
        dpi,
        previous,
        next,
        new_tab,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PanelScroll {
    pub start: usize,
    pub end: usize,
    pub max_start: usize,
}
/// Keep the last page filled where possible rather than scrolling all the way to a lone final row.
pub(super) fn panel_scroll(heights: &[i32], room: i32, requested: usize) -> PanelScroll {
    if heights.is_empty() {
        return PanelScroll {
            start: 0,
            end: 0,
            max_start: 0,
        };
    }
    let room = room.max(0);
    let mut max_start = heights.len() - 1;
    let mut used = heights[max_start].max(1);
    while max_start > 0 && used.saturating_add(heights[max_start - 1].max(1)) <= room {
        max_start -= 1;
        used += heights[max_start].max(1);
    }
    let start = requested.min(max_start);
    let mut end = start;
    let mut used = 0i32;
    while end < heights.len() && used.saturating_add(heights[end].max(1)) <= room {
        used += heights[end].max(1);
        end += 1;
    }
    PanelScroll {
        start,
        end,
        max_start,
    }
}

#[cfg(test)]
#[path = "layout/tests.rs"]
mod tests;
