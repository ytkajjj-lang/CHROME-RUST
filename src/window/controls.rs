//! Creation, identity and accessibility labels for native controls.
use super::*;

impl State {
    pub(super) fn create(
        &self,
        id: usize,
        class: &str,
        title: &str,
        style: u32,
        action: Option<Command>,
    ) -> Result<Handle> {
        let h = unsafe {
            CreateWindowExW(
                0,
                wide(class).as_ptr(),
                wide(title).as_ptr(),
                WS_CHILD | WS_CLIPSIBLINGS | style,
                0,
                0,
                1,
                1,
                self.hwnd.get(),
                id as Handle,
                self.instance,
                NULL,
            )
        };
        if h.is_null() {
            return Err(Error::from_thread());
        }
        unsafe {
            SendMessageW(h, WM_SETFONT, self.font_for_control(id) as usize, 1);
            // The original procedure is per control, not per class. Store it before
            // installing the subclass so even destruction can forward native messages.
            let old = GetWindowLongPtrW(h, GWLP_WNDPROC);
            SetWindowLongPtrW(h, GWLP_USERDATA, old);
            SetWindowLongPtrW(h, GWLP_WNDPROC, child_proc as *const () as isize);
        }
        self.forget_placement(h);
        self.controls.borrow_mut().insert(
            id,
            Control {
                hwnd: h,
                action,
                selected: false,
                display: None,
            },
        );
        Ok(h)
    }
    pub(super) fn button(&self, id: usize, text: &str, action: Command) -> Result<Handle> {
        self.create(id, "BUTTON", text, WS_TABSTOP | BS_OWNERDRAW, Some(action))
    }
    pub(super) fn named_button(
        &self,
        id: usize,
        label: &str,
        glyph: &str,
        action: Option<Command>,
    ) -> Result<Handle> {
        let h = self.create(id, "BUTTON", label, WS_TABSTOP | BS_OWNERDRAW, action)?;
        self.set_button_visual(h, glyph);
        Ok(h)
    }
    pub(super) fn set_button_visual(&self, h: Handle, glyph: &str) {
        let changed = {
            let mut controls = self.controls.borrow_mut();
            if let Some(c) = controls.values_mut().find(|c| c.hwnd == h) {
                if c.display.as_deref() == Some(glyph) {
                    false
                } else {
                    c.display = Some(glyph.to_owned());
                    true
                }
            } else {
                false
            }
        };
        if changed {
            unsafe {
                InvalidateRect(h, ptr::null(), 0);
            }
        }
    }
    pub(super) fn dynamic(&self, text: &str, action: Command) -> Result<Handle> {
        let id = self.next_id.get();
        // WM_COMMAND IDs fit in 16 bits. Reuse an ID only after its control is removed.
        let id = (FIRST_DYNAMIC..=65534)
            .cycle()
            .skip(id.saturating_sub(FIRST_DYNAMIC) % (65535 - FIRST_DYNAMIC))
            .take(65535 - FIRST_DYNAMIC)
            .find(|id| !self.controls.borrow().contains_key(id))
            .ok_or_else(Error::from_thread)?;
        self.next_id.set(id + 1);
        self.button(id, text, action)
    }
    pub(super) fn remove(&self, h: Handle) {
        self.clear_hover(h);
        self.forget_placement(h);
        unsafe {
            DestroyWindow(h);
        }
        self.controls.borrow_mut().retain(|_, c| c.hwnd != h);
    }
    pub(super) fn select_control(&self, h: Handle, selected: bool) {
        let changed = {
            let mut controls = self.controls.borrow_mut();
            if let Some(c) = controls.values_mut().find(|c| c.hwnd == h) {
                let changed = c.selected != selected;
                c.selected = selected;
                changed
            } else {
                false
            }
        };
        if changed {
            unsafe {
                InvalidateRect(h, ptr::null(), 0);
            }
        }
    }
}
impl Window {
    pub fn set_adblock(&self, enabled: bool, excepted: bool) {
        let s = &self.state;
        s.select_control(s.h(ID_ADBLOCK), enabled);
        s.select_control(s.h(ID_EXCEPTION), excepted);
        let ad = s.h(ID_ADBLOCK);
        let ex = s.h(ID_EXCEPTION);
        let ad_label = if enabled {
            "Блокировка рекламы: включена"
        } else {
            "Блокировка рекламы: выключена"
        };
        let ex_label = if excepted {
            "Исключение для текущего сайта: включено"
        } else {
            "Исключение для текущего сайта: выключено"
        };
        if get_text(ad) != ad_label {
            set_text(ad, ad_label);
        }
        if get_text(ex) != ex_label {
            set_text(ex, ex_label);
        }
        s.set_button_visual(
            ad,
            if enabled {
                "Блокировка рекламы: вкл."
            } else {
                "Блокировка рекламы: выкл."
            },
        );
        s.set_button_visual(
            ex,
            if excepted {
                "Исключение сайта: вкл."
            } else {
                "Исключение сайта: выкл."
            },
        );
        if s.hover.get() == ad || s.hover.get() == ex {
            s.render_status();
        }
    }
    pub fn set_bookmarked(&self, bookmarked: bool) {
        let s = &self.state;
        let h = s.h(ID_MARK);
        let label = if bookmarked {
            "Убрать закладку (Ctrl+D)"
        } else {
            "Добавить закладку (Ctrl+D)"
        };
        if get_text(h) != label {
            set_text(h, label);
        }
        s.select_control(h, bookmarked);
        if s.hover.get() == h {
            s.render_status();
        }
    }
    pub fn set_nav(&self, back: bool, forward: bool) {
        unsafe {
            EnableWindow(self.state.h(ID_BACK), i32::from(back));
            EnableWindow(self.state.h(ID_FORWARD), i32::from(forward));
        }
    }
    pub fn focus_address(&self) {
        let h = self.state.h(ID_EDIT);
        unsafe {
            SetFocus(h);
            SendMessageW(h, EM_SETSEL, 0, -1);
        }
    }
    pub fn set_address(&self, value: &str) {
        let h = self.state.h(ID_EDIT);
        if self.state.address_dirty.get() && unsafe { GetFocus() } == h {
            return;
        }
        self.force_address(value);
    }
    pub fn force_address(&self, value: &str) {
        let h = self.state.h(ID_EDIT);
        self.state.address_dirty.set(false);
        if get_text(h) == value {
            return;
        }
        self.state.setting_address.set(true);
        set_text(h, value);
        self.state.setting_address.set(false);
        self.state.address_dirty.set(false);
    }
    pub fn set_status(&self, value: &str) {
        let now = Instant::now();
        let next = feedback::deadline(value, now);
        if feedback::replace(self.state.action_until.get(), next, now) {
            self.state.status_base.replace(value.to_owned());
            self.state.action_until.set(next);
        }
        self.state.render_status();
    }
}
