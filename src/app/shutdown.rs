//! Shutdown orchestration.
use super::*;

impl App {
    pub(super) fn request_exit(&mut self) {
        if self.life.is_shutting_down() {
            return;
        }
        if self.model.tabs.len() == 1 && !self.downloads.has_active() {
            self.close_browser(self.current_id(), Reason::Tab, false);
            return;
        }
        if !ask(
            self.window.hwnd(),
            "Закрыть браузер? Активные загрузки будут отменены; несохранённые данные страниц могут быть потеряны. Сессия вкладок сохраняется.",
        ) {
            return;
        }
        self.begin_shutdown();
    }

    pub(super) fn begin_shutdown(&mut self) {
        if self.life.is_shutting_down() {
            return;
        }
        for item in self.downloads.poll() {
            if item.can_cancel {
                let _ = self.downloads.cancel(item.id);
            }
        }
        for (_, browser_id) in self.life.begin_shutdown() {
            if let Some(v) = self.views.get(&browser_id) {
                v.close(true);
            }
        }
        self.status("Закрытие браузерных процессов…");
    }

    pub(super) fn finish(&mut self) {
        debug_assert!(self.life.ready_to_shutdown());
        self.views.clear();
        self.creating_urls.clear();
        self.events.borrow_mut().clear();
        self.writer.finish(&self.model);
        for result in self.writer.reports.try_iter() {
            if let Err(e) = result {
                show_error(
                    Some(self.window.hwnd()),
                    &format!("Не удалось сохранить сессию: {e}"),
                );
            }
        }
        self.window.destroy();
    }

    pub(super) fn pump(&mut self) {
        loop {
            let mut msg = MSG::default();
            // The browser and its UI share this thread; never pump while a RefCell
            // borrow is held by a caller.
            for _ in 0..128 {
                // SAFETY: msg is a valid out parameter; this reads our own thread queue.
                if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                    break;
                }
                if msg.message == WM_QUIT {
                    self.begin_shutdown();
                    break;
                }
                // SAFETY: the message originated from the current thread queue.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            cef::do_message_loop_work();
            for _ in 0..256 {
                let cmd = { self.commands.borrow_mut().pop_front() };
                let evt = { self.events.borrow_mut().pop_front() };
                if cmd.is_none() && evt.is_none() {
                    break;
                }
                if let Some(cmd) = cmd
                    && !self.life.is_shutting_down()
                {
                    self.command(cmd);
                }
                if let Some(evt) = evt {
                    self.event(evt);
                }
            }
            if self.life.ready_to_shutdown() {
                self.finish();
                return;
            }
            // SAFETY: no handle array is supplied (0 handles); waits for the UI queue
            // or the next CEF pump tick without busy-spinning.
            unsafe {
                let _ = MsgWaitForMultipleObjectsEx(None, 15, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
    }
}
