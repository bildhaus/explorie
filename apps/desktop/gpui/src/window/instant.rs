//! Keyboard navigation across explicitly indexed folders.
use crate::*;
use explorie_native_services::search::{InstantAction, InstantResults};

#[derive(Default)]
pub(crate) struct InstantUi {
    pub(crate) results: InstantResults,
    pub(crate) task: Option<Task<()>>,
    busy: bool,
    pending: bool,
    error: Option<String>,
}

impl DirectoryWindow {
    /// Load the shared catalog once so changes are tracked even before the
    /// search palette opens. An empty query never scans folders.
    pub(crate) fn resume_instant_watches(&self, cx: &mut Context<Self>) {
        let load = self
            .services
            .search
            .instant_search(InstantAction::Query, String::new());
        cx.spawn(async move |_, _| {
            // An unreadable cache is surfaced when the palette opens.
            let _ = load.await;
        })
        .detach();
    }

    pub(crate) fn instant_count(&self) -> usize {
        let results = &self.search.instant.results;
        if self.overlay.query.trim().is_empty() {
            results.history.len()
        } else {
            results.paths.len()
        }
    }

    pub(crate) fn update_instant_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.overlay.query = query;
        self.overlay.selected = 0;
        self.search.instant.results.paths.clear();
        self.run_instant(InstantAction::Query, false, cx);
    }

    pub(crate) fn refresh_instant_results(&mut self, cx: &mut Context<Self>) {
        if self.overlay.surface != ControlSurface::InstantSearch {
            return;
        }
        if self.search.instant.task.is_some() {
            self.search.instant.pending = true;
        } else {
            self.run_instant(InstantAction::Query, false, cx);
        }
    }

    fn run_instant(&mut self, action: InstantAction, reveal: bool, cx: &mut Context<Self>) {
        if self.search.instant.busy {
            return;
        }
        let query = self.overlay.query.clone();
        let ui = &mut self.search.instant;
        ui.error = None;
        ui.busy = !matches!(action, InstantAction::Query);
        let task = self.services.search.instant_search(action, query.clone());
        ui.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                if view.overlay.surface != ControlSurface::InstantSearch {
                    return;
                }
                let ui = &mut view.search.instant;
                ui.task = None;
                ui.busy = false;
                let selected = ui.results.paths.get(view.overlay.selected);
                view.overlay.selected = 0;
                match result {
                    Err(error) => ui.error = Some(error.message),
                    Ok(_) if query != view.overlay.query => {
                        view.run_instant(InstantAction::Query, false, cx)
                    }
                    Ok(mut results) => {
                        if let Some((path, is_dir)) = results.target.take() {
                            view.close_control_surface_unchecked(cx);
                            let select = reveal || !is_dir;
                            let folder = if select {
                                path.parent().unwrap_or(&path)
                            } else {
                                &path
                            };
                            if folder == view.browser.path() {
                                view.folder_did_change(cx);
                            } else {
                                view.navigate_to(folder.to_path_buf(), cx);
                            }
                            if select {
                                view.column_view.pending_selection = None;
                                view.search.reveal = Some(path);
                            }
                        } else {
                            // Keep the same file selected when a live update changes ranking.
                            if let Some(path) = selected
                                && let Some(index) =
                                    results.paths.iter().position(|item| item == path)
                            {
                                view.overlay.selected = index;
                            }
                            ui.results = results;
                            view.text_input.focus_pending = true;
                        }
                    }
                }
                if std::mem::take(&mut view.search.instant.pending) {
                    view.refresh_instant_results(cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn reveal_instant_result(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.search.reveal.take() else {
            return;
        };
        let Some(index) = self
            .browser
            .visible_entries()
            .iter()
            .position(|entry| entry.path == path)
        else {
            self.show_toast(
                "Item no longer visible. Check filters or refresh the index.",
                ToastKind::Warning,
                cx,
            );
            return;
        };
        self.browser.select(path.clone());
        if self.browser.view_mode() == ViewMode::Column {
            self.set_column_selection(path);
        }
        self.reveal_selected(index);
    }

    pub(crate) fn accept_instant(&mut self, index: usize, reveal: bool, cx: &mut Context<Self>) {
        let results = &self.search.instant.results;
        if self.overlay.query.trim().is_empty() {
            if let Some(query) = results.history.get(index).cloned() {
                self.sync_native_text_input(query.clone(), cx);
                self.update_instant_query(query, cx);
            }
        } else if let Some(path) = results.paths.get(index).cloned() {
            self.run_instant(InstantAction::Resolve(path), reveal, cx);
        }
    }

    pub(crate) fn render_instant(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.palette;
        let ui = &self.search.instant;
        let results = &ui.results;
        let empty = self.overlay.query.trim().is_empty();
        let count = self.instant_count();
        let selected = self.overlay.selected;
        let first = selected.saturating_sub(3).min(count.saturating_sub(6));
        let rows = (first..count.min(first + 6)).map(|index| {
            let label = if empty {
                results.history[index].clone()
            } else {
                path_label(&results.paths[index])
            };
            let details = if empty {
                "Recent search".to_string()
            } else {
                results.paths[index]
                    .parent()
                    .unwrap_or(Path::new(""))
                    .display()
                    .to_string()
            };
            div()
                .id(("instant-row", index))
                .debug_selector(move || format!("instant-row-{index}"))
                .role(Role::ListBoxOption)
                .aria_selected(index == selected)
                .aria_label(format!("{label} {details}"))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if index == selected {
                    palette.selected
                } else {
                    palette.surface
                })
                .hover(move |row| row.bg(palette.hover))
                .cursor_pointer()
                .child(div().flex_1().min_w_0().truncate().text_sm().child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .text_color(palette.muted)
                        .child(details),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.accept_instant(index, false, cx)))
        });
        let roots = results.roots.iter().enumerate().map(|(index, root)| {
            let path = root.path.clone();
            let remove = path.clone();
            let timestamp = chrono::DateTime::from_timestamp_millis(root.indexed as i64)
                .map(|time| {
                    time.with_timezone(&chrono::Local)
                        .format("%b %e, %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            div()
                .flex()
                .items_center()
                .gap_2()
                .py_1()
                .text_xs()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(path.display().to_string()),
                )
                .child(div().text_color(palette.muted).child(format!(
                    "{}{} · {timestamp}",
                    root.count,
                    if root.partial {
                        " · Refresh needed"
                    } else if root.watching {
                        " · Live"
                    } else {
                        " · Manual"
                    }
                )))
                .child(
                    toolbar_button(("instant-refresh", index), "Refresh", palette.control)
                        .debug_selector(move || format!("instant-refresh-{index}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run_instant(InstantAction::Index(path.clone()), false, cx)
                        })),
                )
                .child(
                    toolbar_button(("instant-remove", index), "Remove", palette.control)
                        .debug_selector(move || format!("instant-remove-{index}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.run_instant(InstantAction::Remove(remove.clone()), false, cx)
                        })),
                )
        });
        let status = if let Some(error) = &ui.error {
            error.clone()
        } else if ui.busy {
            "Updating… Esc cancels".into()
        } else if ui.task.is_some() {
            "Searching…".into()
        } else if results.roots.is_empty() {
            "Choose a folder to index. Filenames and recent searches stay on this device.".into()
        } else if empty {
            "Live updates while open · Refresh for changes made while away".into()
        } else if count == 0 {
            "No matches. Clear the query to manage indexed folders.".into()
        } else {
            format!(
                "{} of {}{} · ↑ ↓ select · Enter go · Shift+Enter reveal",
                selected + 1,
                count,
                if count == 100 { " best matches" } else { "" }
            )
        };
        let indexed = results
            .roots
            .iter()
            .any(|root| self.browser.path().starts_with(&root.path));
        let controls = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .text_xs()
            .when(!indexed, |bar| {
                bar.child(
                    toolbar_button("instant-index", "Index current folder", palette.selected)
                        .debug_selector(|| "instant-index".to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            let path = this.browser.path().to_path_buf();
                            this.run_instant(InstantAction::Index(path), false, cx)
                        })),
                )
            })
            .when(!results.history.is_empty(), |bar| {
                bar.child(
                    toolbar_button("instant-history", "Clear history", palette.control)
                        .debug_selector(|| "instant-history".to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_instant(InstantAction::ClearHistory, false, cx)
                        })),
                )
            })
            .when(!results.roots.is_empty() || ui.error.is_some(), |bar| {
                bar.child(
                    toolbar_button("instant-clear", "Clear index and history", palette.control)
                        .debug_selector(|| "instant-clear".to_string())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_instant(InstantAction::Clear, false, cx)
                        })),
                )
            });
        div()
            .id("instant-search")
            .debug_selector(|| "instant-search".to_string())
            .role(Role::Dialog)
            .aria_label("Instant Search")
            .on_action(
                cx.listener(|this, _: &SelectNext, _, cx| this.move_control_selection(1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectPrevious, _, cx| this.move_control_selection(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ClearSelection, _, cx| this.close_control_surface(cx)),
            )
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(680.0 * palette.scale))
            .max_h(px((self
                .layout
                .last_window_bounds
                .height
                .unwrap_or(DEFAULT_WINDOW_HEIGHT)
                - 36.0)
                .max(240.0)))
            .rounded_lg()
            .border_1()
            .border_color(palette.border)
            .bg(palette.panel)
            .p_4()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Instant Search"),
                    )
                    .child(
                        toolbar_button("instant-close", "Close", palette.control)
                            .on_click(cx.listener(|this, _, _, cx| this.close_control_surface(cx))),
                    ),
            )
            .children(self.native_text_input_element(TextInputTarget::ControlQuery))
            .child(div().text_xs().text_color(palette.muted).child(status))
            .child(
                div()
                    .id("instant-results")
                    .overflow_y_scroll()
                    .min_h_0()
                    .child(
                        div()
                            .id("instant-options")
                            .role(Role::ListBox)
                            .children(rows),
                    )
                    .when(empty, |list| list.children(roots)),
            )
            .when(
                empty || results.roots.is_empty() || ui.error.is_some(),
                |panel| panel.child(controls),
            )
            .into_any_element()
    }
}
