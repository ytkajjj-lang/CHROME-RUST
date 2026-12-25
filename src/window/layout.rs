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

/// Minimized root windows may report icon-sized client rectangles, not a
/// viewport resize. Keep the existing browser geometry and page state intact.
pub(super) fn surface_layout_allowed(iconic: bool, viewport: BoxPx) -> bool {
    !iconic && viewport.usable()
}

pub(super) fn scale(dpi: u32, dip: i32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi.min(768) };
    ((i64::from(dpi) * i64::from(dip) + 48) / 96) as i32
}

/// Last successful placement of a native child HWND. Hidden children retain no
/// trusted rectangle: on reactivation they are positioned for the current DPI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ChildPlacement {
    #[default]
    Unknown,
    Hidden,
    Shown(BoxPx),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ChildChange {
    pub rect: Option<BoxPx>,
    pub visible: Option<bool>,
}
impl ChildPlacement {
    pub(super) fn plan(self, requested: Self) -> Option<ChildChange> {
        if self == requested {
            return None;
        }
        match requested {
            Self::Unknown => None,
            Self::Hidden => Some(ChildChange {
                rect: None,
                visible: Some(false),
            }),
            Self::Shown(rect) => Some(ChildChange {
                rect: Some(rect),
                visible: (!matches!(self, Self::Shown(_))).then_some(true),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ChromeLayout {
    pub nav: [BoxPx; 3],
    pub address: BoxPx,
    pub tools: [BoxPx; 5],
    pub address_shell: BoxPx,
    pub toolbar: BoxPx,
    pub viewport: BoxPx,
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
        tools: [BoxPx::default(); 5],
        address_shell: BoxPx::default(),
        toolbar: BoxPx::default(),
        viewport: BoxPx {
            x: 0,
            y: 0,
            w: width,
            h: height,
        },
    };
    if full {
        return result;
    }
    // One four-DIP grid: 8 outer gutter, 4 adjacent gap, 8 group breaks.
    // Wide windows give every toolbar control an equal 36-DIP square; compact
    // windows keep the proven two-line 32-DIP layout and all five real actions.
    let margin = s(8).min(width / 2);
    let inner = (width - 2 * margin).max(0);
    let gap = s(4).min(inner / 16);
    let group_gap = s(8).min(inner / 12);
    let tool_gaps = 3 * gap + group_gap;
    let narrow = inner < 8 * s(36) + 2 * gap + 2 * group_gap + tool_gaps + s(174);
    let nominal = s(if narrow { 32 } else { 36 }).max(1);
    let nav_budget = if narrow {
        (inner - s(90).min(inner / 2) - 2 * gap - group_gap).max(0)
    } else {
        3 * nominal
    };
    let nav_w = nominal.min(nav_budget / 3);
    let y = s(40);
    let bh = nominal;
    let mut x = margin;
    for (i, r) in result.nav.iter_mut().enumerate() {
        *r = BoxPx::clipped(x, y, nav_w, bh, width, height);
        x += nav_w + if i == 2 { group_gap } else { gap };
    }
    let tool_w = if narrow {
        nominal.min((inner - tool_gaps).max(0) / 5)
    } else {
        nominal
    };
    let tool_total = 5 * tool_w + tool_gaps;
    let tool_left = (width - margin - tool_total).max(margin);
    let address_end = if narrow {
        width - margin
    } else {
        (tool_left - group_gap).max(x)
    };
    let shell = BoxPx::clipped(x, y, (address_end - x).max(0), bh, width, height);
    result.address_shell = shell;
    let inset = s(12).min(shell.w / 4);
    let edit_h = s(24).min(shell.h);
    let vertical = (shell.h - edit_h).max(0) / 2;
    result.address = BoxPx::clipped(
        shell.x + inset,
        shell.y + vertical,
        (shell.w - 2 * inset).max(0),
        edit_h,
        width,
        height,
    );
    let tools_y = if narrow { s(76) } else { y };
    let mut tx = tool_left;
    for (i, r) in result.tools.iter_mut().enumerate() {
        *r = BoxPx::clipped(tx, tools_y, tool_w, bh, width, height);
        tx += tool_w + if i == 3 { group_gap } else { gap };
    }
    let top = (if narrow { s(112) } else { s(80) }).min(height);
    let toolbar_top = s(36).min(top);
    result.toolbar = BoxPx {
        x: 0,
        y: toolbar_top,
        w: width,
        h: top - toolbar_top,
    };
    let bottom = height;
    let panel_width = if panel {
        s(360).min(width.saturating_mul(55) / 100)
    } else {
        0
    };
    result.viewport = BoxPx {
        x: 0,
        y: top,
        w: width - panel_width,
        h: bottom - top,
    };
    result
}

/// Transient native feedback occupies a small rectangle inside the real page
/// viewport but never reserves height or changes browser/scroll geometry.
pub(super) fn feedback_width(view: BoxPx, dpi: u32) -> i32 {
    let margin = scale(dpi, 12);
    scale(dpi, 400).min((view.w - 2 * margin).max(0))
}
pub(super) fn feedback_box(view: BoxPx, dpi: u32, measured_text_px: i32) -> BoxPx {
    let s = |n| scale(dpi, n);
    let margin = s(12);
    let w = feedback_width(view, dpi);
    let room = (view.h - 2 * margin).max(0);
    if w < s(100) || room < s(40) {
        return BoxPx::default();
    }
    let grid = s(4).max(1);
    let h = ((measured_text_px.max(0).min(s(112)) + 2 * margin + grid - 1) / grid * grid)
        .clamp(s(40), s(112))
        .min(room);
    BoxPx {
        x: view.x + view.w - margin - w,
        y: view.y + margin,
        w,
        h,
    }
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
        let close = s(32).min(self.tab_w / 3);
        let gap = s(4).min(self.tab_w / 5);
        let title = (self.tab_w - close - gap).max(0);
        Some((
            BoxPx::clipped(x, s(4), title, s(32), self.width, self.height),
            BoxPx::clipped(x + title, s(4), close, s(32), self.width, self.height),
        ))
    }
}
/// Native caption controls are ordinary HWND buttons in the same row as tabs.
/// Reserve an always-draggable gap immediately before the minimize button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CaptionFrame {
    pub buttons: [BoxPx; 3], // minimize, maximize/restore, close
    pub drag: BoxPx,
    pub tab_right: i32,
}
pub(super) fn caption_frame(width: i32, height: i32, dpi: u32) -> CaptionFrame {
    let (width, height) = (width.max(0), height.max(0));
    let s = |n| scale(dpi, n);
    let margin = s(8).min(width / 2);
    let inner = (width - 2 * margin).max(0);
    let gap = s(4).min(inner / 12);
    let button_w = s(44).min((inner - 2 * gap).max(0) / 3);
    let mut x = (width - margin - 3 * button_w - 2 * gap).max(margin);
    let button_left = x;
    let mut buttons = [BoxPx::default(); 3];
    for button in &mut buttons {
        *button = BoxPx::clipped(x, s(4), button_w, s(32), width, height);
        x += button_w + gap;
    }
    let drag_w = s(32).min((button_left - margin - gap).max(0));
    let drag_x = (button_left - gap - drag_w).max(margin);
    let drag = BoxPx::clipped(drag_x, 0, drag_w, s(36), width, height);
    // No decorative wordmark reserves tab space. Keep only the real
    // window buttons and guaranteed native drag interval.
    let tab_right = (drag_x - gap).max(margin);
    CaptionFrame {
        buttons,
        drag,
        tab_right,
    }
}
fn contains(r: BoxPx, x: i32, y: i32) -> bool {
    r.usable() && x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}
/// A point in empty top-row client space is a real native drag target. Child
/// controls stay HTCLIENT; the host never converts a tab button into a drag.
pub(super) fn caption_drag_point(
    width: i32,
    height: i32,
    dpi: u32,
    count: usize,
    active: usize,
    x: i32,
    y: i32,
) -> bool {
    if x < 0 || x >= width || y < 0 || y >= height.min(scale(dpi, 36)) {
        return false;
    }
    let frame = caption_frame(width, height, dpi);
    if frame.buttons.into_iter().any(|r| contains(r, x, y)) {
        return false;
    }
    let tabs = tab_layout(width, height, dpi, count, active);
    if [tabs.previous, tabs.next, tabs.new_tab]
        .into_iter()
        .any(|r| contains(r, x, y))
    {
        return false;
    }
    for i in tabs.start..tabs.start + tabs.count {
        if let Some((a, b)) = tabs.tab(i)
            && (contains(a, x, y) || contains(b, x, y))
        {
            return false;
        }
    }
    true
}
/// Fallback for an actual nonclient resize-frame point when the stock titlebar
/// hit calculation would have reported a now-removed caption button. Never
/// expands the resize target into the client or browser content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResizeEdge {
    Left,
    Right,
    Top,
    TopLeft,
    TopRight,
    Bottom,
    BottomLeft,
    BottomRight,
}
pub(super) fn resize_edge(
    width: i32,
    height: i32,
    x: i32,
    y: i32,
    corner: i32,
) -> Option<ResizeEdge> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let (left, right, top, bottom) = (x < 0, x >= width, y < 0, y >= height);
    let cx = corner.max(0).min(width / 2);
    let cy = corner.max(0).min(height / 2);
    if top {
        Some(if left || x < cx {
            ResizeEdge::TopLeft
        } else if right || x >= width - cx {
            ResizeEdge::TopRight
        } else {
            ResizeEdge::Top
        })
    } else if bottom {
        Some(if left || x < cx {
            ResizeEdge::BottomLeft
        } else if right || x >= width - cx {
            ResizeEdge::BottomRight
        } else {
            ResizeEdge::Bottom
        })
    } else if left {
        Some(if y < cy {
            ResizeEdge::TopLeft
        } else if y >= height - cy {
            ResizeEdge::BottomLeft
        } else {
            ResizeEdge::Left
        })
    } else if right {
        Some(if y < cy {
            ResizeEdge::TopRight
        } else if y >= height - cy {
            ResizeEdge::BottomRight
        } else {
            ResizeEdge::Right
        })
    } else {
        None
    }
}
/// Keep the native horizontal/bottom resize frame, but make the entire top
/// edge client-owned. A positive nonclient top inset can make Windows paint
/// its standard caption above our tabs on some compositor versions.
pub(super) fn restored_client_area(outer: BoxPx, frame_x: i32, frame_y: i32) -> BoxPx {
    let x = frame_x.clamp(0, outer.w.max(0) / 2);
    let y = frame_y.clamp(0, outer.h.max(0));
    BoxPx {
        x: outer.x.saturating_add(x),
        y: outer.y,
        w: outer.w.max(0) - 2 * x,
        h: outer.h.max(0) - y,
    }
}
/// Only the empty four-DIP top gutter acts as resize frame. The first
/// control row starts at four DIP, so no tab, close or window button loses
/// its hit target even at high DPI. The maximized path never uses this.
pub(super) fn top_resize_edge(
    width: i32,
    height: i32,
    dpi: u32,
    x: i32,
    y: i32,
) -> Option<ResizeEdge> {
    if !(0..width).contains(&x) || !(0..height.min(scale(dpi, 4))).contains(&y) {
        return None;
    }
    resize_edge(width, height, x, -1, scale(dpi, 12))
}
/// Preserve the genuine maximized frame computed by DefWindowProc. Stop
/// at the monitor's usable work area instead of covering the taskbar.
pub(super) fn maximized_caption_top(
    proposed_top: i32,
    native_top: i32,
    frame_height: i32,
    work_top: Option<i32>,
) -> i32 {
    let top = work_top.map_or_else(
        || proposed_top.saturating_add(frame_height.max(0)),
        |work| work.max(proposed_top),
    );
    top.min(native_top)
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
    let margin = s(8).min(width / 2);
    let caption = caption_frame(width, height, dpi);
    let inner = (caption.tab_right - margin).max(0);
    let plus = s(32).min(inner);
    let gap = s(4).min(inner / 8);
    let normal = (inner - plus - gap).max(0);
    let min_tab = s(112).max(1);
    let overflow = count > ((normal / min_tab).max(1) as usize);
    let arrow = if overflow {
        s(32).min((inner - plus - 3 * gap).max(0) / 3)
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
        (avail / shown as i32).min(s(248))
    };
    let mut x = margin + tab_w * shown as i32;
    let mut previous = BoxPx::default();
    let mut next = BoxPx::default();
    if overflow {
        previous = BoxPx::clipped(x, s(4), arrow, s(32), width, height);
        x += arrow + gap;
        next = BoxPx::clipped(x, s(4), arrow, s(32), width, height);
        x += arrow + gap;
    }
    let new_tab = BoxPx::clipped(x, s(4), plus, s(32), width, height);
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

/// The same inset frame is used by the native panel header and its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PanelFrame {
    pub content: BoxPx,
    pub title: BoxPx,
    /// up, down, close, in visual order
    pub actions: [BoxPx; 3],
    pub divider: BoxPx,
}
pub(super) fn panel_frame(view: BoxPx, width: i32, dpi: u32) -> PanelFrame {
    let s = |n| scale(dpi, n);
    let left = view.x + view.w;
    let bottom = view.y + view.h;
    let panel_w = (width - left).max(0);
    let margin = s(12).min(panel_w / 4);
    let content = BoxPx::clipped(
        left + margin,
        view.y,
        (panel_w - 2 * margin).max(0),
        view.h,
        width,
        bottom,
    );
    let gap = s(4).min(content.w / 8);
    let size = s(32).min((content.w - 3 * gap).max(0) / 4);
    let mut x = (content.x + content.w - 3 * size - 2 * gap).max(content.x);
    let title = BoxPx::clipped(
        content.x,
        view.y + s(12),
        (x - content.x - gap).max(0),
        s(28),
        width,
        bottom,
    );
    let mut actions = [BoxPx::default(); 3];
    for action in &mut actions {
        *action = BoxPx::clipped(x, view.y + s(8), size, s(32), width, bottom);
        x += size + gap;
    }
    let divider = BoxPx::clipped(
        content.x,
        view.y + s(44),
        content.w,
        s(1).max(1),
        width,
        bottom,
    );
    PanelFrame {
        content,
        title,
        actions,
        divider,
    }
}
/// Inset one-pixel separators bisect the actual group gaps; they can never
/// overlap a native hitbox, even at noninteger DPI scales.
pub(super) fn tool_separators(chrome: ChromeLayout, dpi: u32) -> [BoxPx; 1] {
    let s = |n| scale(dpi, n);
    [3].map(|i| {
        let a = chrome.tools[i];
        let b = chrome.tools[i + 1];
        let gap = (b.x - a.x - a.w).max(0);
        let w = s(1).max(1).min(gap);
        let inset = s(8).min(a.h / 2);
        if a.usable() && b.usable() && a.y == b.y && w > 0 {
            BoxPx {
                x: a.x + a.w + (gap - w) / 2,
                y: a.y + inset,
                w,
                h: (a.h - 2 * inset).max(0),
            }
        } else {
            BoxPx::default()
        }
    })
}
/// Round measured physical text up to a four-DIP grid, not a string-length
/// estimate. The exact font-dependent measurement occurs in the native UI.
pub(super) fn measured_row_height(
    px: i32,
    dpi: u32,
    min_dip: i32,
    max_dip: i32,
    extra_dip: i32,
    room: i32,
) -> i32 {
    let s = |n| scale(dpi, n);
    let grid = s(4).max(1);
    let px = px.clamp(s(min_dip), s(max_dip).max(s(min_dip)));
    ((px + grid - 1) / grid * grid + s(extra_dip)).min(room.max(1))
}
/// Conservative height estimate for native wrapped Segoe UI text. Limit each
/// panel row to a compact block so keyboard/wheel scrolling remains usable.
pub(super) fn wrapped_text_dip(text: &str, width_px: i32, dpi: u32, max_dip: i32) -> i32 {
    let per_line = (width_px.max(1) / scale(dpi, 8).max(1)).max(8) as usize;
    let lines = text
        .lines()
        .map(|line| line.chars().count().max(1).div_ceil(per_line))
        .sum::<usize>()
        .clamp(1, 12);
    (lines as i32 * 17 + 5).clamp(24, max_dip.max(24))
}
pub(super) const BOOKMARK_PAGE_SIZE: usize = 200;
/// Clamp an arbitrary requested page; every retained entry is reachable.
pub(super) fn bookmark_range(len: usize, page: usize) -> (usize, usize, usize) {
    let last = len.saturating_sub(1) / BOOKMARK_PAGE_SIZE;
    let page = page.min(last);
    let start = page * BOOKMARK_PAGE_SIZE;
    (
        start,
        start.saturating_add(BOOKMARK_PAGE_SIZE).min(len),
        page,
    )
}
pub(super) fn panel_list_top(dpi: u32, history: bool) -> i32 {
    scale(dpi, if history { 108 } else { 48 })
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
