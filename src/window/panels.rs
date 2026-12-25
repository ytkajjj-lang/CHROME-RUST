//! Download and bookmark rows; preserve callback identity and update in place.
use super::*;

impl Window {
    fn clear_panel(&self) {
        let rows = mem::take(&mut *self.state.panel_rows.borrow_mut());
        for row in rows {
            for h in row.controls {
                self.state.remove(h);
            }
        }
    }
    pub fn set_panel(&self, panel: Panel) {
        if self.state.panel.replace(panel) == panel {
            return;
        }
        self.state.panel_offset.set(0);
        self.clear_panel();
        set_text(
            self.state.h(ID_PANEL_HEADER),
            match panel {
                Panel::None => "",
                Panel::Downloads => "Загрузки",
                Panel::Bookmarks => "Закладки",
            },
        );
        self.state.relayout();
    }
    pub fn set_downloads(&self, views: &[DownloadView]) {
        if self.state.panel.get() != Panel::Downloads {
            return;
        }
        let s = &self.state;
        let mask = |v: &DownloadView| {
            u8::from(v.can_pause)
                | u8::from(v.can_resume) << 1
                | u8::from(v.can_cancel) << 2
                | u8::from(!v.active && !v.path.is_empty()) << 3
        };
        let desired: Vec<_> = views
            .iter()
            .map(|v| ((v.id, mask(v)), format!("{} · {}", v.label, v.detail)))
            .collect();
        {
            let rows = s.panel_rows.borrow();
            if rows.len() == desired.len() && rows.iter().zip(&desired).all(|(r, d)| r.key == d.0) {
                let updates: Vec<_> = rows
                    .iter()
                    .zip(&desired)
                    .map(|(r, d)| (r.controls[0], d.1.clone()))
                    .collect();
                drop(rows);
                for (h, t) in updates {
                    if get_text(h) != t {
                        set_text(h, &t);
                    }
                }
                return;
            }
        }
        self.clear_panel();
        let mut rows = Vec::new();
        for (v, (key, title)) in views.iter().zip(desired) {
            let Ok(h) = s.dynamic(&title, Command::OpenDownloadFolder(v.id)) else {
                break;
            };
            let mut controls = vec![h];
            for (enabled, text, cmd) in [
                (v.can_pause, "Пауза", Command::PauseDownload(v.id)),
                (v.can_resume, "Продолжить", Command::ResumeDownload(v.id)),
                (v.can_cancel, "Отмена", Command::CancelDownload(v.id)),
                (
                    !v.active && !v.path.is_empty(),
                    "Папка",
                    Command::OpenDownloadFolder(v.id),
                ),
            ] {
                if enabled && let Ok(h) = s.dynamic(text, cmd) {
                    controls.push(h);
                }
            }
            rows.push(PanelRow { key, controls });
        }
        s.panel_offset
            .set(s.panel_offset.get().min(rows.len().saturating_sub(1)));
        *s.panel_rows.borrow_mut() = rows;
        s.relayout();
    }
    pub fn set_bookmarks(&self, views: &[(String, String)]) {
        if self.state.panel.get() != Panel::Bookmarks {
            return;
        }
        let s = &self.state;
        let desired: Vec<_> = views
            .iter()
            .map(|(title, url)| if title.is_empty() { url } else { title })
            .collect();
        {
            let rows = s.panel_rows.borrow();
            if rows.len() == desired.len()
                && rows
                    .iter()
                    .zip(&desired)
                    .all(|(r, t)| get_text(r.controls[0]) == t.as_str())
            {
                return;
            }
        }
        self.clear_panel();
        let mut rows = Vec::new();
        for (i, title) in desired.iter().enumerate() {
            if let Ok(h) = s.dynamic(title, Command::OpenBookmark(i)) {
                rows.push(PanelRow {
                    key: (i as u64, 0),
                    controls: vec![h],
                });
            }
        }
        s.panel_offset
            .set(s.panel_offset.get().min(rows.len().saturating_sub(1)));
        *s.panel_rows.borrow_mut() = rows;
        s.relayout();
    }
}
