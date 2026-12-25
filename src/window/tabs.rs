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
        if self.state.active.get() == Some(id) {
            self.show_tab_container(id, true);
        }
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

    /// Showing one container always hides all siblings. No focus is taken from
    /// the address editor; the engine's active-browser focus policy runs separately.
    pub fn show_tab_container(&self, id: u64, visible: bool) {
        let Some(hwnd) = self.tab_container(id) else {
            return;
        };
        if visible {
            let siblings: Vec<_> = self
                .state
                .containers
                .borrow()
                .iter()
                .filter(|(other, _)| **other != id)
                .map(|(_, value)| *value)
                .collect();
            // Win32 visibility changes can synchronously re-enter the host.
            for sibling in siblings {
                unsafe {
                    if IsWindow(sibling) != 0 {
                        ShowWindow(sibling, SW_HIDE);
                    }
                }
            }
            self.resize_tab_container(id);
        }
        unsafe {
            ShowWindow(hwnd.0, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    /// Sets the container's physical-pixel client placement. The engine is
    /// responsible for sizing its own child widget to (0,0,width,height).
    pub fn resize_tab_container(&self, id: u64) {
        let Some(hwnd) = self.tab_container(id) else {
            return;
        };
        let r = self.viewport();
        unsafe {
            SetWindowPos(
                hwnd.0,
                NULL,
                r.left,
                r.top,
                (r.right - r.left).max(0),
                (r.bottom - r.top).max(0),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// Release only after the CEF adapter has completed the corresponding
    /// browser's close; never call this while it still owns a live widget.
    pub fn destroy_tab_container(&self, id: u64) {
        let hwnd = self.state.containers.borrow_mut().remove(&id);
        // Drop the map borrow before native destruction; WM_NCDESTROY also
        // clears stale entries and must be able to access the map.
        if let Some(hwnd) = hwnd {
            unsafe {
                if IsWindow(hwnd) != 0 && DestroyWindow(hwnd) == 0 && IsWindow(hwnd) != 0 {
                    self.state.containers.borrow_mut().insert(id, hwnd);
                }
            }
        }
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
                    .all(|(t, v)| t.id == v.id && t.title == v.title && t.audible == v.audible)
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
                if old.audible != view.audible {
                    old.audible = view.audible;
                    unsafe {
                        InvalidateRect(old.hwnd, ptr::null(), 0);
                    }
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
                    audible: view.audible,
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
