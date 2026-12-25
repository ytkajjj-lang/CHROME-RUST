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
        self.state.bookmark_page.set(0);
        self.state.bookmark_entries.borrow_mut().clear();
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
    pub fn set_downloads(&self, views: &[Rc<DownloadView>]) {
        if self.state.panel.get() != Panel::Downloads {
            return;
        }
        let s = &self.state;
        // The common case is progress on one transfer while many completed
        // rows retain their native identity and captions. Do not reconcile
        // every HWND, allocate two maps/sets or touch the viewport for this.
        let same_topology = {
            let rows = s.panel_rows.borrow();
            rows.len() == views.len()
                && rows
                    .iter()
                    .zip(views)
                    .all(|(r, v)| r.key == v.control_key())
        };
        if same_topology {
            let mut changed = Vec::new();
            {
                let mut rows = s.panel_rows.borrow_mut();
                for (row, view) in rows.iter_mut().zip(views) {
                    if row
                        .download_view
                        .as_ref()
                        .is_some_and(|v| Rc::ptr_eq(v, view))
                    {
                        continue;
                    }
                    if row
                        .download_view
                        .as_ref()
                        .is_none_or(|v| v.caption != view.caption)
                    {
                        changed.push((row.controls[0], view.clone()));
                    }
                    row.download_view = Some(view.clone());
                }
            }
            // No borrow of panel state while changing real native captions.
            for (h, view) in changed {
                set_text(h, &view.caption);
            }
            return;
        }
        let previous = mem::take(&mut *s.panel_rows.borrow_mut());
        let mut reusable: BTreeMap<_, _> = previous.into_iter().map(|row| (row.key, row)).collect();
        // Drop only changed/retired rows before creating their replacements;
        // stable rows retain native identity and ordering by exact item/action key.
        let wanted: std::collections::BTreeSet<_> =
            views.iter().map(|view| view.control_key()).collect();
        reusable.retain(|key, row| {
            if wanted.contains(key) {
                true
            } else {
                for &h in &row.controls {
                    s.remove(h);
                }
                false
            }
        });
        let mut rows = Vec::with_capacity(views.len());
        for view in views {
            let key = view.control_key();
            if let Some(mut row) = reusable.remove(&key) {
                if row
                    .download_view
                    .as_ref()
                    .is_none_or(|v| !Rc::ptr_eq(v, view) && v.caption != view.caption)
                {
                    set_text(row.controls[0], &view.caption);
                }
                row.download_view = Some(view.clone());
                rows.push(row);
                continue;
            }
            let Ok(h) = s.dynamic(&view.caption, Command::OpenDownloadFolder(view.id)) else {
                break;
            };
            let mut controls = vec![h];
            for (enabled, text, cmd) in [
                (view.can_pause, "Пауза", Command::PauseDownload(view.id)),
                (
                    view.can_resume,
                    "Продолжить",
                    Command::ResumeDownload(view.id),
                ),
                (view.can_cancel, "Отмена", Command::CancelDownload(view.id)),
                (
                    !view.active && view.folder_available,
                    "Папка",
                    Command::OpenDownloadFolder(view.id),
                ),
            ] {
                if enabled && let Ok(h) = s.dynamic(text, cmd) {
                    controls.push(h);
                }
            }
            rows.push(PanelRow {
                key,
                controls,
                stable_url: None,
                download_view: Some(view.clone()),
            });
        }
        for row in reusable.into_values() {
            for h in row.controls {
                s.remove(h);
            }
        }
        s.panel_offset
            .set(s.panel_offset.get().min(rows.len().saturating_sub(1)));
        *s.panel_rows.borrow_mut() = rows;
        s.relayout();
    }
    pub fn set_bookmarks(&self, views: &[(String, String)]) {
        let s = &self.state;
        if s.panel.get() != Panel::Bookmarks {
            return;
        }
        if s.bookmark_entries.borrow().as_slice() != views {
            s.bookmark_entries.replace(views.to_vec());
        }
        s.render_bookmarks();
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
                    .all(|(r, d)| r.stable_url.as_ref() == Some(&d.url))
        };
        if unchanged {
            return;
        }
        // A background navigation can reorder the history concurrently with a queued click.
        // Reuse widgets by URL, never by mutable row position or visible caption.
        let old = mem::take(&mut *s.panel_rows.borrow_mut());
        let mut by_url: BTreeMap<String, Vec<PanelRow>> = BTreeMap::new();
        for mut row in old {
            if let Some(url) = row.stable_url.take() {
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
                row.stable_url = Some(entry.url);
                rows.push(row);
            } else if let Ok(h) = s.dynamic(&entry.caption, Command::OpenHistory(entry.url.clone()))
            {
                rows.push(PanelRow {
                    key: (i as u64, 0),
                    controls: vec![h],
                    stable_url: Some(entry.url),
                    download_view: None,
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

impl State {
    pub(super) fn change_bookmark_page(&self, next: bool) {
        let before = self.bookmark_page.get();
        let len = self.bookmark_entries.borrow().len();
        let (_, _, page) = layout::bookmark_range(
            len,
            if next {
                before.saturating_add(1)
            } else {
                before.saturating_sub(1)
            },
        );
        if before == page {
            return;
        }
        self.bookmark_page.set(page);
        self.panel_offset.set(0);
        self.render_bookmarks();
        let focused = unsafe { GetFocus() };
        if (focused == self.h(ID_BOOKMARK_PAGE_PREV) || focused == self.h(ID_BOOKMARK_PAGE_NEXT))
            && unsafe { IsWindowEnabled(focused) } == 0
        {
            let target = self.h(if next {
                ID_BOOKMARK_PAGE_PREV
            } else {
                ID_BOOKMARK_PAGE_NEXT
            });
            if unsafe { IsWindowEnabled(target) } != 0 {
                unsafe {
                    SetFocus(target);
                }
            }
        }
    }
    fn render_bookmarks(&self) {
        let (desired, total, start, end, page) = {
            let entries = self.bookmark_entries.borrow();
            let (start, end, page) =
                layout::bookmark_range(entries.len(), self.bookmark_page.get());
            (
                entries[start..end].to_vec(),
                entries.len(),
                start,
                end,
                page,
            )
        };
        self.bookmark_page.set(page);
        let unchanged = {
            let rows = self.panel_rows.borrow();
            rows.len() == desired.len()
                && rows.iter().zip(&desired).all(|(r, (title, url))| {
                    r.stable_url.as_ref() == Some(url)
                        && get_text(r.controls[0])
                            == if title.is_empty() {
                                url.as_str()
                            } else {
                                title.as_str()
                            }
                })
        };
        if !unchanged {
            let old = mem::take(&mut *self.panel_rows.borrow_mut());
            // Release old-page HWNDs before allocating replacements. At no point
            // does the bookmark panel own more rows than the selected page cap.
            let mut wanted: BTreeMap<&str, usize> = BTreeMap::new();
            for (_, url) in &desired {
                *wanted.entry(url.as_str()).or_default() += 1;
            }
            let mut by_url: BTreeMap<String, Vec<PanelRow>> = BTreeMap::new();
            for mut row in old {
                if let Some(url) = row.stable_url.take()
                    && let Some(remaining) = wanted.get_mut(url.as_str())
                    && *remaining > 0
                {
                    *remaining -= 1;
                    by_url.entry(url).or_default().push(row);
                    continue;
                }
                for h in row.controls {
                    self.remove(h);
                }
            }
            drop(wanted);
            let mut rows = Vec::new();
            for (i, (title, url)) in desired.into_iter().enumerate() {
                let caption = if title.is_empty() { url.clone() } else { title };
                if let Some(mut row) = by_url.get_mut(&url).and_then(|rows| rows.pop()) {
                    if get_text(row.controls[0]) != caption {
                        set_text(row.controls[0], &caption);
                    }
                    row.key = ((start + i) as u64, 0);
                    row.stable_url = Some(url);
                    rows.push(row);
                } else if let Ok(h) = self.dynamic(&caption, Command::OpenBookmarkUrl(url.clone()))
                {
                    rows.push(PanelRow {
                        key: ((start + i) as u64, 0),
                        controls: vec![h],
                        stable_url: Some(url),
                        download_view: None,
                    });
                }
            }
            for row in by_url.into_values().flatten() {
                for h in row.controls {
                    self.remove(h);
                }
            }
            self.panel_offset
                .set(self.panel_offset.get().min(rows.len().saturating_sub(1)));
            self.panel_rows.replace(rows);
        }
        let visible = self.panel_rows.borrow().len();
        let info = if total == 0 {
            "0 закладок".to_owned()
        } else if visible == end - start {
            format!("{}–{} из {}", start + 1, end, total)
        } else {
            format!("Показано {} из {} (всего {})", visible, end - start, total)
        };
        let h = self.h(ID_BOOKMARK_PAGE_INFO);
        if get_text(h) != info {
            set_text(h, &info);
        }
        unsafe {
            EnableWindow(self.h(ID_BOOKMARK_PAGE_PREV), i32::from(start > 0));
            EnableWindow(self.h(ID_BOOKMARK_PAGE_NEXT), i32::from(end < total));
        }
        if !unchanged {
            self.relayout();
        }
    }
}
