//! One-way sync between the two pane roots. The read-only plan stays fixed
//! until dismissed. Applying it rechecks both sides on a native worker.
use crate::*;
use explorie_native_services::folder_sync::{FolderSyncKind, FolderSyncPlan, scan_folder_sync};

mod profiles;
use profiles::{Edit, Profile};

pub(crate) struct FolderSyncUi {
    pair: Option<Profile>,
    profiles: Vec<Profile>,
    profile_pending: bool,
    phase: Phase,
    selected: BTreeSet<usize>,
    cursor: usize,
    scroll: UniformListScrollHandle,
    cancelled: Arc<AtomicBool>,
    progress: Arc<AtomicUsize>,
    ticker: Option<Task<()>>,
}

enum Phase {
    Profiles,
    Scanning,
    Preview(Arc<FolderSyncPlan>),
    Confirm(Arc<FolderSyncPlan>),
    Applying,
    Finished(String),
}

impl Drop for FolderSyncUi {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl FolderSyncUi {
    fn toggle(&mut self, index: usize) {
        if let Phase::Preview(plan) = &self.phase
            && let Some(entry) = plan.entries.get(index)
        {
            self.cursor = index;
            if entry.kind.selectable() && !self.selected.remove(&index) {
                self.selected.insert(index);
            }
        }
    }

    fn summary(&self, plan: &FolderSyncPlan) -> String {
        let mut replacements = 0;
        let mut bytes = 0u64;
        for &i in &self.selected {
            replacements += usize::from(plan.entries[i].kind == FolderSyncKind::Replace);
            bytes = bytes.saturating_add(plan.entries[i].bytes);
        }
        format!(
            "{} selected · {} · {replacements} to replace",
            self.selected.len(),
            format_size(bytes)
        )
    }
}

impl DirectoryWindow {
    fn sync_blocked(&mut self, cx: &mut Context<Self>) -> bool {
        if self.mutation.in_progress
            || self.process_active_operation_count() > 0
            || self.services.mutations.active_count() > 0
        {
            self.show_toast(
                "Finish the active file operation before syncing",
                ToastKind::Warning,
                cx,
            );
            return true;
        }
        false
    }

    pub(super) fn preview_folder_sync(&mut self, destination: PathBuf, cx: &mut Context<Self>) {
        if self.sync_blocked(cx) || self.listing_shows_search_results() {
            return;
        }
        let source = self.browser.path().to_owned();
        if source == destination {
            self.show_toast(
                "Open a different folder in the other pane",
                ToastKind::Warning,
                cx,
            );
            return;
        }
        self.open_sync_dialog(
            Some(Profile {
                source,
                destination,
            }),
            cx,
        );
    }

    pub(super) fn show_sync_profiles(&mut self, cx: &mut Context<Self>) {
        self.open_sync_dialog(None, cx);
    }

    fn open_sync_dialog(&mut self, pair: Option<Profile>, cx: &mut Context<Self>) {
        self.open_control_surface(ControlSurface::FolderSync, cx);
        if self.overlay.surface != ControlSurface::FolderSync {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        self.folder_sync = Some(FolderSyncUi {
            pair: pair.clone(),
            profiles: Vec::new(),
            profile_pending: false,
            phase: if pair.is_some() {
                Phase::Scanning
            } else {
                Phase::Profiles
            },
            selected: BTreeSet::new(),
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
            cancelled: cancelled.clone(),
            progress: progress.clone(),
            ticker: None,
        });
        self.edit_profiles(Edit::List, cx);
        let Some(Profile {
            source,
            destination,
        }) = pair
        else {
            return;
        };
        self.watch_sync_progress(cx);
        let token = cancelled.clone();
        let task = self.services.context.spawn_blocking(move || {
            scan_folder_sync(&source, &destination, &token, |n| {
                progress.store(n, Ordering::Relaxed)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let Some(dialog) = view.folder_sync.as_mut() else {
                    return;
                };
                if !Arc::ptr_eq(&dialog.cancelled, &cancelled) {
                    return;
                }
                dialog.ticker = None;
                dialog.phase = match result {
                    Ok(plan) => Phase::Preview(Arc::new(plan)),
                    Err(error) => Phase::Finished(format!("Scan stopped. {error}")),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn edit_profiles(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let Some(dialog) = self.folder_sync.as_mut() else {
            return;
        };
        if dialog.profile_pending {
            return;
        }
        dialog.profile_pending = true;
        let identity = dialog.cancelled.clone();
        let config = self.services.resources().config_dir.clone();
        let task = self
            .services
            .context
            .spawn_blocking(move || profiles::update(&config, edit).map_err(ServiceError::from));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                if let Some(dialog) = &mut view.folder_sync
                    && Arc::ptr_eq(&dialog.cancelled, &identity)
                {
                    dialog.profile_pending = false;
                    match result {
                        Ok(profiles) => {
                            dialog.profiles = profiles;
                            if matches!(dialog.phase, Phase::Profiles) {
                                dialog.cursor =
                                    dialog.cursor.min(dialog.profiles.len().saturating_sub(1));
                            }
                        }
                        Err(error) => {
                            view.show_toast(
                                format!("Could not access sync profiles. {error}"),
                                ToastKind::Warning,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn preview_saved_profile(&mut self, pair: Profile, cx: &mut Context<Self>) {
        if !self.sync_blocked(cx) {
            self.open_sync_dialog(Some(pair), cx);
        }
    }

    fn watch_sync_progress(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.folder_sync.as_mut() else {
            return;
        };
        let progress = dialog.progress.clone();
        dialog.ticker = Some(cx.spawn(async move |this, cx| {
            let mut previous = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let n = progress.load(Ordering::Relaxed);
                if n != previous {
                    previous = n;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }
        }));
    }

    pub(super) fn dismiss_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.folder_sync.as_mut() {
            match &dialog.phase {
                Phase::Confirm(plan) => {
                    dialog.phase = Phase::Preview(plan.clone());
                    dialog
                        .scroll
                        .scroll_to_item(dialog.cursor, ScrollStrategy::Nearest);
                }
                Phase::Applying => dialog.cancelled.store(true, Ordering::Release),
                _ => self.close_control_surface(cx),
            }
            cx.notify();
        }
    }

    fn apply_sync_selection(&mut self, cx: &mut Context<Self>) {
        if self.sync_blocked(cx) {
            return;
        }
        let Some(dialog) = self.folder_sync.as_mut() else {
            return;
        };
        if dialog.selected.is_empty() {
            return;
        }
        let plan = match &dialog.phase {
            Phase::Preview(plan) => {
                dialog.phase = Phase::Confirm(plan.clone());
                dialog.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
                return;
            }
            Phase::Confirm(plan) => plan.clone(),
            _ => return,
        };
        let selected = dialog.selected.iter().copied().collect();
        dialog.progress.store(0, Ordering::Relaxed);
        dialog.phase = Phase::Applying;
        let task = self.services.mutations.sync_files(
            plan,
            selected,
            dialog.cancelled.clone(),
            dialog.progress.clone(),
        );
        self.watch_sync_progress(cx);
        self.mutation.in_progress = true;
        self.push_mutation_task(cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                view.mutation.in_progress = false;
                let message = match result {
                    Ok(outcome) => {
                        let mut message = match (&outcome.error, outcome.receipt.len()) {
                            (Some(error), _) => format!("Sync stopped. {error}"),
                            (None, 1) => "Sync finished. Copied 1 file.".to_string(),
                            (None, count) => format!("Sync finished. Copied {count} files."),
                        };
                        if !outcome.receipt.undoable() {
                            // Never let Undo fall through to an older operation.
                            view.undo_ledger.clear();
                            message.push_str(" Replaced versions are in the system Trash.");
                        } else if !outcome.receipt.is_empty() {
                            view.undo_ledger.push(UndoRecord::synced(outcome.receipt));
                            message.push_str(" Undo can put things back.");
                        }
                        message
                    }
                    Err(error) => format!("Sync stopped. {error}"),
                };
                if let Some(dialog) = view.folder_sync.as_mut() {
                    dialog.ticker = None;
                    dialog.phase = Phase::Finished(message.clone());
                }
                view.refresh(cx);
                view.status_message = Some(message);
                view.finish_waiting_exit(cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn handle_sync_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(dialog) = self.folder_sync.as_mut() else {
            return;
        };
        let key = event.keystroke.key.as_str();
        let rows = match &dialog.phase {
            Phase::Profiles => dialog.profiles.len(),
            Phase::Preview(plan) => plan.entries.len(),
            _ => 0,
        };
        match key {
            "escape" => self.dismiss_sync(cx),
            "up" | "down" if rows != 0 => {
                dialog.cursor = dialog
                    .cursor
                    .saturating_add_signed(if key == "up" { -1 } else { 1 })
                    .min(rows - 1);
                dialog
                    .scroll
                    .scroll_to_item(dialog.cursor, ScrollStrategy::Nearest);
                cx.notify();
            }
            "enter" if !event.is_held && matches!(dialog.phase, Phase::Profiles) => {
                if let Some(pair) = dialog.profiles.get(dialog.cursor).cloned() {
                    self.preview_saved_profile(pair, cx);
                }
            }
            "space" if !event.is_held => {
                dialog.toggle(dialog.cursor);
                cx.notify();
            }
            _ => {}
        }
        cx.stop_propagation();
    }
}

impl DirectoryWindow {
    fn render_sync_rows(
        &self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(dialog) = &self.folder_sync else {
            return Vec::new();
        };
        if matches!(dialog.phase, Phase::Profiles) {
            let palette = self.palette;
            return range
                .filter_map(|i| {
                    let pair = dialog.profiles.get(i)?.clone();
                    let remove = pair.clone();
                    Some(
                        div()
                            .id(("sync-profile", i))
                            .w_full()
                            .role(Role::ListItem)
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_4()
                            .h(px(64. * palette.scale))
                            .border_b_1()
                            .border_color(palette.border)
                            .when(i == dialog.cursor, |row| row.bg(palette.selected))
                            .child(self.sync_paths(&pair).flex_1())
                            .child(
                                toolbar_button(("profile-preview", i), "Preview", palette.control)
                                    .debug_selector(move || format!("profile-preview-{i}"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.preview_saved_profile(pair.clone(), cx)
                                    })),
                            )
                            .child(
                                toolbar_button_enabled(
                                    ("profile-remove", i),
                                    "Remove",
                                    palette.control,
                                    !dialog.profile_pending,
                                )
                                .debug_selector(move || format!("profile-remove-{i}"))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.edit_profiles(Edit::Remove(remove.clone()), cx)
                                    },
                                )),
                            )
                            .into_any_element(),
                    )
                })
                .collect();
        }
        let (plan, confirm) = match &dialog.phase {
            Phase::Preview(plan) => (plan, false),
            Phase::Confirm(plan) => (plan, true),
            _ => return Vec::new(),
        };
        let palette = self.palette;
        let indices: Vec<usize> = if confirm {
            dialog
                .selected
                .iter()
                .skip(range.start)
                .take(range.len())
                .copied()
                .collect()
        } else {
            range.collect()
        };
        indices
            .into_iter()
            .filter_map(|i| {
                let item = plan.entries.get(i)?;
                let marked = dialog.selected.contains(&i);
                let selectable = item.kind.selectable() && !confirm;
                let label = match item.kind {
                    FolderSyncKind::Copy => "New",
                    FolderSyncKind::Replace => "Replace",
                    FolderSyncKind::DestinationOnly => "Keep",
                    FolderSyncKind::Skipped => "Skipped",
                    FolderSyncKind::Error => "Error",
                };
                let path = item.relative.display().to_string();
                let note = if item.detail.is_empty() {
                    format_size(item.bytes)
                } else {
                    item.detail.clone()
                };
                let color = match item.kind {
                    FolderSyncKind::Replace | FolderSyncKind::Error => rgb(0xe7a04a),
                    FolderSyncKind::Copy => palette.accent,
                    _ => palette.muted,
                };
                Some(
                    div()
                        .id(("sync-row", i))
                        .w_full()
                        .debug_selector(move || format!("sync-row-{i}"))
                        .role(Role::ListItem)
                        .aria_label(format!("{label} {path} {note}"))
                        .aria_selected(marked)
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .h(px(48.0 * palette.scale))
                        .border_b_1()
                        .border_color(palette.border)
                        .when(marked, |row| row.bg(palette.selected))
                        .when(!confirm && i == dialog.cursor, |row| {
                            row.border_l_2().border_color(palette.accent)
                        })
                        .when(selectable, |row| {
                            row.cursor_pointer()
                                .hover(move |row| row.bg(palette.hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(dialog) = &mut this.folder_sync {
                                        dialog.toggle(i);
                                        cx.notify();
                                    }
                                }))
                        })
                        .child(
                            div()
                                .w(px(20.))
                                .text_color(palette.accent)
                                .child(if marked {
                                    "✓"
                                } else if selectable {
                                    "□"
                                } else {
                                    ""
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(div().truncate().text_ellipsis_start().child(path))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(palette.muted)
                                        .truncate()
                                        .child(note),
                                ),
                        )
                        .child(div().text_xs().text_color(color).child(label))
                        .into_any_element(),
                )
            })
            .collect()
    }

    fn sync_paths(&self, pair: &Profile) -> gpui::Div {
        let palette = self.palette;
        let path = |label: &'static str, value: &Path| {
            div()
                .flex()
                .gap_2()
                .text_xs()
                .child(div().w(px(44.0)).text_color(palette.muted).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_start()
                        .child(value.display().to_string()),
                )
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .min_w_0()
            .child(path("From", &pair.source))
            .child(path("To", &pair.destination))
    }

    pub(super) fn render_folder_sync(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(dialog) = &self.folder_sync else {
            return div().into_any_element();
        };
        let palette = self.palette;
        let count = dialog.progress.load(Ordering::Relaxed);
        let mut footer = div()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(palette.border);
        let message = |text: String| div().flex_1().min_w_0().text_sm().child(text);
        let close = |label| {
            toolbar_button("sync-close", label, palette.control)
                .debug_selector(|| "sync-close".to_owned())
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_sync(cx)))
        };
        let mut rows = 0;
        let title = match &dialog.phase {
            Phase::Profiles => {
                rows = dialog.profiles.len();
                let help = if dialog.profile_pending {
                    "Updating profiles…"
                } else if rows == 0 {
                    "Save a profile from a sync preview to reuse its folders and direction."
                } else {
                    "Preview scans both folders again. Removing a profile leaves files untouched."
                };
                footer = footer.child(message(help.to_owned())).child(close("Close"));
                "Sync profiles"
            }
            Phase::Scanning => {
                footer = footer
                    .child(message(format!(
                        "Checking file contents · {count} entries visited"
                    )))
                    .child(close("Cancel"));
                "Scanning folders"
            }
            Phase::Preview(plan) | Phase::Confirm(plan) => {
                let confirm = matches!(dialog.phase, Phase::Confirm(_));
                let selected = dialog.selected.len();
                rows = if confirm {
                    selected
                } else {
                    plan.entries.len()
                };
                if !confirm {
                    footer = footer
                        .child(
                            toolbar_button("sync-new", "Select new", palette.control)
                                .debug_selector(|| "sync-new".to_owned())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(dialog) = &mut this.folder_sync
                                        && let Phase::Preview(plan) = &dialog.phase
                                    {
                                        dialog.selected.clear();
                                        dialog.selected.extend(
                                            plan.entries.iter().enumerate().filter_map(
                                                |(i, entry)| {
                                                    (entry.kind == FolderSyncKind::Copy)
                                                        .then_some(i)
                                                },
                                            ),
                                        );
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            toolbar_button("sync-clear", "Clear", palette.control)
                                .debug_selector(|| "sync-clear".to_owned())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(dialog) = &mut this.folder_sync {
                                        dialog.selected.clear();
                                        cx.notify();
                                    }
                                })),
                        );
                }
                footer = footer
                    .child(message(dialog.summary(plan)))
                    .child(close(if confirm { "Back" } else { "Close" }))
                    .child(
                        toolbar_button_enabled(
                            "sync-apply",
                            if confirm { "Apply changes" } else { "Review" },
                            palette.selected,
                            selected > 0,
                        )
                        .debug_selector(|| "sync-apply".to_owned())
                        .when(selected > 0, |b| {
                            b.on_click(cx.listener(|this, _, _, cx| this.apply_sync_selection(cx)))
                        }),
                    );
                if confirm {
                    "Confirm one-way sync"
                } else {
                    "Sync preview"
                }
            }
            Phase::Applying => {
                let status = if dialog.cancelled.load(Ordering::Acquire) {
                    "Stopping"
                } else {
                    "Syncing"
                };
                footer = footer
                    .child(message(format!(
                        "{status} · {count} of {} copied",
                        dialog.selected.len()
                    )))
                    .child(close("Stop"));
                "Applying changes"
            }
            Phase::Finished(result) => {
                footer = footer.child(message(result.clone())).child(close("Close"));
                "Sync result"
            }
        };
        let list = (rows != 0).then(|| {
            uniform_list(
                "sync-entries",
                rows,
                cx.processor(|view, range, _, cx| view.render_sync_rows(range, cx)),
            )
            .flex_1()
            .min_h_0()
            .w_full()
            .track_scroll(&dialog.scroll)
            .into_any_element()
        });
        let save_profile = dialog
            .pair
            .as_ref()
            .filter(|_| matches!(dialog.phase, Phase::Preview(_)))
            .map(|pair| {
                let saved = dialog.profiles.contains(pair);
                let enabled = !saved && !dialog.profile_pending;
                let label = if saved {
                    "Profile saved"
                } else {
                    "Save profile"
                };
                let pair = pair.clone();
                toolbar_button_enabled("sync-profile-save", label, palette.control, enabled)
                    .debug_selector(|| "sync-profile-save".to_owned())
                    .when(enabled, |button| {
                        button.on_click(cx.listener(move |this, _, _, cx| {
                            this.edit_profiles(Edit::Save(pair.clone()), cx)
                        }))
                    })
            });
        let hint = match &dialog.phase {
            Phase::Preview(plan) if plan.entries.is_empty() => Some(format!("No file differences · {} unchanged", plan.identical)),
            Phase::Preview(plan) => Some(format!("Dry run · {} unchanged · Destination-only files stay in place. Use ↑ ↓ and Space to select.", plan.identical)),
            Phase::Confirm(_) => Some("Replaced files go to Trash. Applying clears Undo history in this window. Stopping keeps completed copies.".to_owned()),
            _ => None,
        };
        div()
            .id("folder-sync")
            .debug_selector(|| "folder-sync".to_string())
            .role(Role::Dialog)
            .aria_label(title)
            .rounded_lg()
            .overflow_hidden()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(800.0 * palette.scale))
            .max_h_full()
            .when(list.is_some(), |panel| panel.h(px(580.0 * palette.scale)))
            .bg(palette.panel)
            .border_1()
            .border_color(palette.border)
            .text_sm()
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_lg().child(title))
                            .children(save_profile),
                    )
                    .when_some(dialog.pair.as_ref(), |header, pair| {
                        header.child(self.sync_paths(pair))
                    })
                    .when_some(hint, |header, hint| {
                        header.child(div().pt_2().text_xs().text_color(palette.muted).child(hint))
                    }),
            )
            .children(list)
            .child(footer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_perf_tests::wait_for;
    use crate::tests::{fixture_dir, remove_fixture};
    use explorie_native_services::ResourcePaths;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use std::fs;

    fn click(window: &mut VisualTestContext, selector: &'static str) {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        window.simulate_click(bounds.center(), Modifiers::default());
        window.run_until_parked();
    }

    #[test]
    fn sync_profiles_keep_directions_distinct_and_preserve_malformed_data() {
        let root = fixture_dir();
        let forward = Profile {
            source: root.join("one"),
            destination: root.join("two"),
        };
        let reverse = Profile {
            source: forward.destination.clone(),
            destination: forward.source.clone(),
        };
        for pair in [&forward, &reverse, &forward] {
            profiles::update(&root, Edit::Save(pair.clone())).unwrap();
        }
        assert_eq!(
            profiles::update(&root, Edit::List).unwrap(),
            [reverse.clone(), forward.clone()]
        );
        assert_eq!(
            profiles::update(&root, Edit::Remove(forward.clone())).unwrap(),
            [reverse]
        );
        let path = root.join("sync-profiles-v1.json");
        fs::write(&path, "{broken").unwrap();
        assert!(profiles::update(&root, Edit::Save(forward)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{broken");
        remove_fixture(&root);
    }

    #[gpui::test]
    fn sync_profiles_rescan_saved_direction_without_previous_selection(cx: &mut TestAppContext) {
        let root = fixture_dir();
        let left = root.join("left");
        let right = root.join("right");
        fs::create_dir(&left).unwrap();
        fs::create_dir(&right).unwrap();
        fs::write(left.join("one"), "before").unwrap();
        let services = NativeServices::new(ResourcePaths::test(&root));
        let (view, window) = cx.add_window_view(|_, cx| {
            let mut view = DirectoryWindow::new(right.clone(), services, cx);
            view.install_shortcut_bindings(cx);
            view.browser.new_tab();
            view.navigate_to(left.clone(), cx);
            view
        });
        window.simulate_resize(gpui::size(px(1100.), px(720.)));
        view.update(window, |v, cx| v.toggle_split(cx));
        wait_for(window, &view, "split", |v, _| v.sync_ready());
        let preview = |v: &DirectoryWindow, _: &App| {
            v.folder_sync.as_ref().is_some_and(|dialog| {
                !dialog.profile_pending && matches!(dialog.phase, Phase::Preview(_))
            })
        };
        click(window, "pane-sync");
        wait_for(window, &view, "first preview", preview);
        click(window, "sync-new");
        click(window, "sync-profile-save");
        let saved = |v: &DirectoryWindow, _: &App| {
            v.folder_sync
                .as_ref()
                .is_some_and(|dialog| !dialog.profile_pending && dialog.profiles.len() == 1)
        };
        wait_for(window, &view, "saved pair", saved);
        click(window, "sync-close");
        fs::write(left.join("two"), "after").unwrap();
        click(window, "pane-focus");
        click(window, "pane-sync-profiles");
        wait_for(window, &view, "saved list", saved);
        let bounds = window.debug_bounds("profile-preview-0");
        click(window, "profile-preview-0");
        wait_for(window, &view, "profile preview", |v, cx| {
            match &v.folder_sync.as_ref().unwrap().phase {
                Phase::Finished(error) => panic!("preview failed: {error}"),
                Phase::Profiles => panic!("preview click missed at {bounds:?}"),
                _ => preview(v, cx),
            }
        });
        view.update(window, |view, _| {
            let dialog = view.folder_sync.as_ref().unwrap();
            let Phase::Preview(plan) = &dialog.phase else {
                panic!()
            };
            assert_eq!(plan.entries.len(), 2);
            assert!(
                plan.entries
                    .iter()
                    .all(|entry| entry.kind == FolderSyncKind::Copy)
            );
            assert!(dialog.selected.is_empty());
            assert_eq!(view.browser.path(), right.as_path());
        });
        click(window, "sync-close");
        click(window, "pane-sync-profiles");
        wait_for(window, &view, "saved list", saved);
        click(window, "profile-remove-0");
        wait_for(window, &view, "removal", |v, _| {
            v.folder_sync
                .as_ref()
                .is_some_and(|dialog| !dialog.profile_pending && dialog.profiles.is_empty())
        });
        assert!(
            profiles::update(&root.join("config"), Edit::List)
                .unwrap()
                .is_empty()
        );
        assert_eq!(fs::read_dir(&right).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&left).unwrap().count(), 2);
        remove_fixture(&root);
    }

    #[gpui::test]
    fn folder_sync_previews_both_sides_then_applies_only_selected_files(cx: &mut TestAppContext) {
        let root = fixture_dir();
        let left = root.join("left");
        let right = root.join("right");
        fs::create_dir_all(left.join("nested")).unwrap();
        fs::create_dir(&right).unwrap();
        fs::write(left.join("existing"), b"left").unwrap();
        fs::write(right.join("existing"), b"keep").unwrap();
        fs::write(right.join("extra"), b"destination only").unwrap();
        fs::write(left.join("nested/new"), b"copy").unwrap();
        let services = NativeServices::new(ResourcePaths::test(&root));
        let (view, window) = cx.add_window_view(|_, cx| {
            let mut view = DirectoryWindow::new(right.clone(), services, cx);
            view.install_shortcut_bindings(cx);
            view.browser.new_tab();
            view.navigate_to(left.clone(), cx);
            view
        });
        window.simulate_resize(gpui::size(px(1100.), px(720.)));
        view.update(window, |v, cx| v.toggle_split(cx));
        wait_for(window, &view, "pane listings", |v, _| v.sync_ready());
        click(window, "pane-sync");
        wait_for(window, &view, "dry run", |v, _| {
            matches!(
                v.folder_sync.as_ref().map(|s| &s.phase),
                Some(Phase::Preview(_))
            )
        });
        view.update(window, |v, _| {
            let dialog = v.folder_sync.as_ref().unwrap();
            let Phase::Preview(plan) = &dialog.phase else {
                panic!()
            };
            assert_eq!(plan.entries.len(), 3);
            assert!(dialog.selected.is_empty());
            assert!(
                plan.entries
                    .iter()
                    .any(|entry| entry.kind == FolderSyncKind::Replace)
            );
        });
        window.simulate_keystrokes("space");
        view.update(window, |v, _| {
            assert_eq!(v.folder_sync.as_ref().unwrap().selected.len(), 1)
        });
        click(window, "sync-new");
        view.update(window, |v, _| {
            let dialog = v.folder_sync.as_ref().unwrap();
            assert_eq!(dialog.selected.iter().copied().collect::<Vec<_>>(), vec![2]);
        });
        click(window, "sync-clear");
        view.update(window, |v, _| {
            assert!(v.folder_sync.as_ref().unwrap().selected.is_empty())
        });
        click(window, "sync-new");
        click(window, "sync-apply");
        view.update(window, |v, _| {
            let dialog = v.folder_sync.as_ref().unwrap();
            assert!(matches!(dialog.phase, Phase::Confirm(_)));
            assert_eq!(dialog.selected.len(), 1);
        });
        assert!(!right.join("nested").exists());
        window.simulate_keystrokes("escape");
        click(window, "sync-apply");
        click(window, "sync-apply");
        wait_for(window, &view, "copy completion", |v, _| {
            matches!(
                v.folder_sync.as_ref().map(|s| &s.phase),
                Some(Phase::Finished(_))
            )
        });
        assert_eq!(fs::read(right.join("nested/new")).unwrap(), b"copy");
        assert_eq!(fs::read(right.join("existing")).unwrap(), b"keep");
        assert_eq!(fs::read(right.join("extra")).unwrap(), b"destination only");
        view.update(window, |v, _| {
            assert_eq!(
                v.undo_ledger.undo_label(SystemTime::now()),
                "Undo Sync “new” to “right”"
            );
        });
        click(window, "sync-close");
        view.update(window, |v, _| {
            assert!(v.folder_sync.is_none() && !v.mutation.in_progress)
        });
        remove_fixture(&root);
    }
}
