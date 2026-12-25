//! Tab control identity and separate HWND containers for the engine.
use super::*;

impl Window {
    /// Creates a native parent dedicated to one tab. The browser widget is parented
    /// inside it at local (0,0), never directly to the top-level chrome window.
    pub fn create_tab_container(&self, id: u64) -> Result<HWND> {
        if let Some(existing) = self.tab_container(id) {
            return Ok(existing);
        }
        let parent = self.state.hwnd.get();
        let bounds = self.viewport();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                wide(TAB_CONTAINER_CLASS).as_ptr(),
                wide("").as_ptr(),
                WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                bounds.left,
                bounds.top,
                (bounds.right - bounds.left).max(0),
                (bounds.bottom - bounds.top).max(0),
                parent,
                NULL,
                self.state.instance,
                NULL,
            )
        };
        if hwnd.is_null() {
            return Err(Error::from_thread());
        }
        self.state.containers.borrow_mut().insert(id, hwnd);
        // Created without WS_VISIBLE. Attach it only after the exact CEF
        // generation has completed creation. Never show an empty container.
        self.state.forget_placement(hwnd);
        self.state
            .placements
            .borrow_mut()
            .insert(hwnd, layout::ChildPlacement::Hidden);
        Ok(HWND(hwnd))
    }

    pub fn tab_container(&self, id: u64) -> Option<HWND> {
        let hwnd = self.state.containers.borrow().get(&id).copied()?;
        if unsafe { IsWindow(hwnd) } != 0 {
            Some(HWND(hwnd))
        } else {
            None
        }
    }

    /// Bind one exact engine child only after the App has accepted its live
    /// generation. No enumeration or arbitrary HWND resizing.
    pub fn bind_engine_child(&self, id: u64, child: HWND) {
        if let Some(parent) = self.tab_container(id)
            && !child.0.is_null()
            && unsafe { IsWindow(child.0) != 0 && GetParent(child.0) == parent.0 }
        {
            self.state
                .engine_children
                .borrow_mut()
                .insert(parent.0, child.0);
            self.state.resize_engine_child(parent.0);
        }
    }

    /// Showing one container always hides all siblings. No focus is taken from
    /// the address editor; the engine's active-browser focus policy runs separately.
    pub fn show_tab_container(&self, id: u64, visible: bool) -> bool {
        let Some(hwnd) = self.tab_container(id) else {
            return false;
        };
        if visible {
            if !self.can_layout_surface() {
                return false;
            }
            self.hide_tab_containers_except(Some(id));
            let viewport = self.state.geometry().viewport;
            if self.tab_container(id) != Some(hwnd)
                || !layout::surface_layout_allowed(
                    unsafe { IsIconic(self.state.hwnd.get()) != 0 },
                    viewport,
                )
            {
                return false;
            }
            self.state
                .apply_placement(hwnd.0, layout::ChildPlacement::Shown(viewport));
            self.state.resize_engine_child(hwnd.0)
        } else {
            self.state
                .apply_placement(hwnd.0, layout::ChildPlacement::Hidden);
            false
        }
    }

    pub fn hide_tab_containers_except(&self, except: Option<u64>) {
        // Copy only current handles; callbacks may re-enter destruction during
        // placement. Already-hidden siblings require no Win32 call whatsoever.
        let siblings: Vec<_> = {
            let placements = self.state.placements.borrow();
            self.state
                .containers
                .borrow()
                .iter()
                .filter_map(|(&id, &h)| {
                    (Some(id) != except
                        && placements.get(&h) != Some(&layout::ChildPlacement::Hidden))
                    .then_some((id, h))
                })
                .collect()
        };
        for (id, h) in siblings {
            if self.tab_container(id) == Some(HWND(h)) {
                self.state
                    .apply_placement(h, layout::ChildPlacement::Hidden);
            }
        }
    }

    /// Release only after the CEF adapter has completed the corresponding
    /// browser's close; never call this while it still owns a live widget.
    pub fn destroy_tab_container(&self, id: u64) {
        let hwnd = self.state.containers.borrow_mut().remove(&id);
        // Drop the map borrow before native destruction; WM_NCDESTROY also
        // clears stale entries and must be able to access the map.
        if let Some(hwnd) = hwnd {
            self.state.forget_placement(hwnd);
            self.state.engine_children.borrow_mut().remove(&hwnd);
            unsafe {
                if IsWindow(hwnd) != 0 && DestroyWindow(hwnd) == 0 && IsWindow(hwnd) != 0 {
                    self.state.containers.borrow_mut().insert(id, hwnd);
                }
            }
        }
    }
    /// Update the exact native title and its accessible close label without
    /// reconciling all tab rows for a title-only event.
    pub fn patch_tab_title(&self, id: u64, title: &str) -> bool {
        let handles = {
            let mut rows = self.state.tabs.borrow_mut();
            let Some(row) = rows.iter_mut().find(|row| row.id == id) else {
                return false;
            };
            if row.title == title {
                return true;
            }
            row.title = title.to_owned();
            (row.hwnd, row.close)
        };
        // Native text updates can re-enter Win32 message handlers.
        set_text(handles.0, title);
        set_text(handles.1, &format!("Закрыть вкладку: {title}"));
        true
    }

    pub fn set_tabs(&self, tabs: &[TabView], active: Option<u64>) {
        let s = &self.state;
        let previous_active = s.active.replace(active);
        let changed = previous_active != active;
        if changed {
            s.address_dirty.set(false);
        }
        if !changed {
            let old = s.tabs.borrow();
            if old.len() == tabs.len()
                && old
                    .iter()
                    .zip(tabs)
                    .all(|(t, v)| t.id == v.id && t.title == v.title)
            {
                return;
            }
        }
        let previous_rows = mem::take(&mut *s.tabs.borrow_mut());
        let relayout = changed
            || previous_rows.len() != tabs.len()
            || previous_rows
                .iter()
                .zip(tabs)
                .any(|(old, new)| old.id != new.id);
        let mut previous: BTreeMap<_, _> =
            previous_rows.into_iter().map(|tab| (tab.id, tab)).collect();
        let mut new = Vec::with_capacity(tabs.len());
        for view in tabs {
            let title = view.title.clone();
            let is_new = !previous.contains_key(&view.id);
            let t = if let Some(mut old) = previous.remove(&view.id) {
                if old.title != title {
                    set_text(old.hwnd, &title);
                    set_text(old.close, &format!("Закрыть вкладку: {title}"));
                    old.title = title;
                }
                old
            } else {
                let Ok(hwnd) = s.dynamic(&title, Command::SelectTab(view.id)) else {
                    break;
                };
                let Ok(close) = s.dynamic(
                    &format!("Закрыть вкладку: {title}"),
                    Command::CloseTab(view.id),
                ) else {
                    s.remove(hwnd);
                    break;
                };
                s.set_button_visual(close, "×");
                TabControl {
                    id: view.id,
                    title,
                    hwnd,
                    close,
                }
            };
            if is_new || (changed && (Some(t.id) == active || Some(t.id) == previous_active)) {
                s.select_control(t.hwnd, Some(t.id) == active);
                s.select_control(t.close, Some(t.id) == active);
            }
            new.push(t);
        }
        for t in previous.into_values() {
            s.remove(t.hwnd);
            s.remove(t.close);
        }
        *s.tabs.borrow_mut() = new;
        if relayout {
            s.relayout();
        }
    }
}
