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
        for (id, kind) in [
            (ID_DOWNLOADS, Panel::Downloads),
            (ID_BOOKMARKS, Panel::Bookmarks),
            (ID_HISTORY, Panel::History),
            (ID_SETTINGS_GEAR, Panel::Settings),
        ] {
            self.state.select_control(self.state.h(id), panel == kind);
        }
        set_text(
            self.state.h(ID_PANEL_HEADER),
            match panel {
                Panel::None => "",
                Panel::Downloads => "Загрузки",
                Panel::Bookmarks => "Закладки",
                Panel::History => "История",
                Panel::Settings => "Настройки",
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
            rows.push(PanelRow {
                key,
                controls,
                history_url: None,
            });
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
                    history_url: None,
                });
            }
        }
        s.panel_offset
            .set(s.panel_offset.get().min(rows.len().saturating_sub(1)));
        *s.panel_rows.borrow_mut() = rows;
        s.relayout();
    }
    pub fn set_history(&self, enabled: bool, records: &[(String, String)]) {
        let s = &self.state;
        if s.panel.get() != Panel::History {
            return;
        }
        let record = s.h(ID_HISTORY_RECORD);
        let clear = s.h(ID_HISTORY_CLEAR);
        let label = if enabled {
            "Запись истории включена"
        } else {
            "Запись истории выключена"
        };
        if get_text(record) != label {
            set_text(record, label);
        }
        s.set_button_visual(
            record,
            if enabled {
                "Запись: вкл."
            } else {
                "Запись: выкл."
            },
        );
        s.select_control(record, enabled);
        if s.hover.get() == record {
            s.render_status();
        }
        // Clear is an explicit, independently confirmed action even if recording is off
        // or no rows are in memory: users may need to retry a previous disk-clear error.
        unsafe {
            EnableWindow(clear, 1);
        }
        let presented = history::present(records);
        let summary = presented.summary();
        let info = s.h(ID_HISTORY_INFO);
        if get_text(info) != summary {
            set_text(info, &summary);
        }
        let unchanged = {
            let rows = s.panel_rows.borrow();
            rows.len() == presented.rows.len()
                && rows
                    .iter()
                    .zip(&presented.rows)
                    .all(|(r, d)| r.history_url.as_ref() == Some(&d.url))
        };
        if unchanged {
            return;
        }
        // A background navigation can reorder the history concurrently with a queued click.
        // Reuse widgets by URL, never by mutable row position or visible caption.
        let old = mem::take(&mut *s.panel_rows.borrow_mut());
        let mut by_url: BTreeMap<String, Vec<PanelRow>> = BTreeMap::new();
        for mut row in old {
            if let Some(url) = row.history_url.take() {
                by_url.entry(url).or_default().push(row);
            } else {
                for h in row.controls {
                    s.remove(h);
                }
            }
        }
        let mut rows = Vec::new();
        let total = presented.total;
        for (i, entry) in presented.rows.into_iter().enumerate() {
            if let Some(mut row) = by_url.get_mut(&entry.url).and_then(|v| v.pop()) {
                row.key = (i as u64, 0);
                row.history_url = Some(entry.url);
                rows.push(row);
            } else if let Ok(h) = s.dynamic(&entry.caption, Command::OpenHistory(entry.url.clone()))
            {
                rows.push(PanelRow {
                    key: (i as u64, 0),
                    controls: vec![h],
                    history_url: Some(entry.url),
                });
            }
        }
        if rows.len() != total {
            let shown = format!("Последние {} из {}", rows.len(), total);
            if get_text(info) != shown {
                set_text(info, &shown);
            }
        }
        for row in by_url.into_values().flatten() {
            for h in row.controls {
                s.remove(h);
            }
        }
        s.panel_offset
            .set(s.panel_offset.get().min(rows.len().saturating_sub(1)));
        *s.panel_rows.borrow_mut() = rows;
        s.relayout();
    }
}
