//! A split pairs ordinary tabs. Only the focused tab owns the window's
//! commands, preview and search. The peer uses its own lightweight list.
use crate::*;

pub(crate) struct SplitView {
    active: TabId,
    peer: TabId,
    pub(super) peer_left: bool,
    roots: Option<(PathBuf, PathBuf)>,
    compare: bool,
    state: ListingState,
    scroll: UniformListScrollHandle,
    listing: Option<Task<()>>,
    watcher: Option<Task<()>>,
    refresh_pending: bool,
}

impl DirectoryWindow {
    pub(crate) fn toggle_split(&mut self, cx: &mut Context<Self>) {
        if self.split.take().is_some() {
            cx.notify();
            return;
        }
        self.sync_active_tab_view_state();
        let active = self.browser.active_tab_id();
        let tabs = self.browser.tabs();
        let index = tabs.iter().position(|t| t.id() == active).unwrap();
        let peer = if tabs.len() > 1 {
            tabs[(index + 1) % tabs.len()].id()
        } else {
            let id = self.browser.new_tab();
            self.browser.activate(active);
            self.browser.tab_browser_mut(id).unwrap().clear_search();
            self.save_session_snapshot();
            id
        };
        self.split = Some(SplitView {
            active,
            peer,
            peer_left: false,
            roots: None,
            compare: false,
            state: ListingState::Loading,
            scroll: UniformListScrollHandle::new(),
            listing: None,
            watcher: None,
            refresh_pending: false,
        });
        self.load_peer(cx);
        cx.notify();
    }

    pub(crate) fn focus_peer(&mut self, cx: &mut Context<Self>) {
        if let Some(split) = &self.split {
            self.activate_tab(split.peer, cx);
        }
    }

    /// Switching sides leaves both folders in place. Selecting a third
    /// tab replaces just the focused side and ends any navigation link.
    pub(crate) fn reconcile_split(&mut self, cx: &mut Context<Self>) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        if self.browser.tab_browser(split.peer).is_none()
            || self.browser.tab_browser(split.active).is_none()
        {
            self.split = None;
            return;
        }
        let active = self.browser.active_tab_id();
        if active == split.peer {
            std::mem::swap(&mut split.active, &mut split.peer);
            split.peer_left = !split.peer_left;
            split.roots = split.roots.take().map(|(a, b)| (b, a));
            std::mem::swap(&mut self.listing.scroll_handle, &mut split.scroll);
            self.load_peer(cx);
        } else if active != split.active {
            split.active = active;
            split.roots = None;
        } else if let Some((root, peer_root)) = &split.roots {
            let Ok(relative) = self.browser.path().strip_prefix(root) else {
                split.roots = None;
                self.show_toast(
                    "Navigation unlinked outside the paired folders",
                    ToastKind::Warning,
                    cx,
                );
                return;
            };
            if relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
            {
                split.roots = None;
                return;
            }
            let target = peer_root.join(relative);
            let peer = self.browser.tab_browser_mut(split.peer).unwrap();
            if peer.navigate(target) {
                peer.clear_search();
                self.load_peer(cx);
            }
        }
    }

    fn load_peer(&mut self, cx: &mut Context<Self>) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        let Some(peer) = self.browser.tab_browser_mut(split.peer) else {
            return;
        };
        peer.show_search_results(false);
        let path = peer.path().to_owned();
        split.listing = None;
        split.refresh_pending = false;
        split.state = ListingState::Loading;
        let watcher = self.services.watcher.clone();
        split.watcher = Some(cx.spawn(async move |this, cx| {
            let Ok(subscription) = watcher.watch_task(vec![path]).await else {
                return;
            };
            while let Some(event) = subscription.next().await {
                if event.state != WatcherState::Changed
                    || this.update(cx, |view, cx| view.refresh_peer(cx)).is_err()
                {
                    break;
                }
            }
        }));
        self.refresh_peer(cx);
    }

    pub(crate) fn refresh_peer(&mut self, cx: &mut Context<Self>) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        if split.listing.is_some() {
            split.refresh_pending = true;
            return;
        }
        let id = split.peer;
        let Some(peer) = self.browser.tab_browser(id) else {
            return;
        };
        let request = ListRequest {
            path: peer.path().to_owned(),
            calc_dir_size: false,
        };
        let services = self.services.clone();
        split.listing = Some(cx.spawn(async move |this, cx| {
            let result = list_directory_task(services, id.value(), request).await;
            let _ = this.update(cx, |view, cx| {
                let Some(split) = view.split.as_mut().filter(|s| s.peer == id) else {
                    return;
                };
                let Some(peer) = view.browser.tab_browser_mut(id) else {
                    return;
                };
                match result {
                    DirectoryEvent::Listed {
                        request, entries, ..
                    } if request.path == peer.path() => {
                        peer.replace_entries(entries);
                        split.state = ListingState::Ready;
                    }
                    DirectoryEvent::Failed { request, error, .. }
                        if request.path == peer.path() =>
                    {
                        split.state = ListingState::Failed(error.to_string());
                        split.roots = None;
                    }
                    _ => return,
                }
                split.listing = None;
                if std::mem::take(&mut split.refresh_pending) {
                    view.refresh_peer(cx);
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn transfer_to_peer(&mut self, kind: FileOperationKind, cx: &mut Context<Self>) {
        let Some(split) = &self.split else { return };
        let Some(peer) = self.browser.tab_browser(split.peer) else {
            return;
        };
        if !matches!(split.state, ListingState::Ready) {
            self.show_toast(
                "Wait for the destination folder to load",
                ToastKind::Warning,
                cx,
            );
            return;
        }
        let target = peer.path().to_owned();
        let sources = self.effective_selected_paths();
        if sources.is_empty() {
            self.show_toast("Select files to transfer", ToastKind::Warning, cx);
            return;
        }
        let conflict_policy = self.operation_ui.conflict_policy;
        let plan = cx.background_spawn(async move {
            let destination = super::drag_drop::operation_destination(&target);
            let parents: BTreeSet<_> = sources.iter().filter_map(|p| p.parent()).collect();
            if parents
                .iter()
                .any(|p| explorie_core::same_directory(p, &destination))
                || sources.iter().any(|source| destination.starts_with(source))
            {
                return None;
            }
            Some(FileOperationRequest {
                kind,
                sources,
                destination: Some(destination),
                conflict_policy,
            })
        });
        cx.spawn(async move |this, cx| {
            let request = plan.await;
            let _ = this.update(cx, |view, cx| match request {
                Some(request) => view.start_file_operation(request, cx),
                None => view.show_toast(
                    "Choose a different destination folder",
                    ToastKind::Warning,
                    cx,
                ),
            });
        })
        .detach();
    }

    fn toggle_link(&mut self, cx: &mut Context<Self>) {
        let Some(split) = self.split.as_mut() else {
            return;
        };
        if split.roots.take().is_none()
            && let Some(peer) = self.browser.tab_browser(split.peer)
        {
            split.roots = Some((self.browser.path().to_owned(), peer.path().to_owned()));
        }
        cx.notify();
    }

    pub(super) fn comparison_badge(&self, entry: &FileEntry, active: bool) -> Option<gpui::Div> {
        let split = self.split.as_ref()?;
        if !split.compare
            || self.listing_shows_search_results()
            || !matches!(split.state, ListingState::Ready)
            || !matches!(self.listing.state, ListingState::Ready)
        {
            return None;
        }
        let peer = self.browser.tab_browser(split.peer)?;
        let (here, there) = if active {
            (&*self.browser, peer)
        } else {
            (peer, &*self.browser)
        };
        if entry.path.parent()? != here.path() {
            return None;
        }
        let label = difference(entry, there.named_entry(entry.path.file_name()?))?;
        Some(
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(self.palette.accent)
                .child(label),
        )
    }
}

fn difference(item: &FileEntry, other: Option<&FileEntry>) -> Option<&'static str> {
    let Some(other) = other else {
        return Some("Only here");
    };
    if (
        item.is_dir,
        item.is_symlink,
        item.is_junction,
        item.is_package,
    ) != (
        other.is_dir,
        other.is_symlink,
        other.is_junction,
        other.is_package,
    ) {
        return Some("Type differs");
    }
    if item.is_symlink || item.is_junction {
        return (item.link_target != other.link_target).then_some("Link differs");
    }
    if item.is_dir {
        return None;
    }
    if item.modified > other.modified {
        Some("Newer")
    } else if item.modified < other.modified {
        Some("Older")
    } else {
        (item.size != other.size).then_some("Size differs")
    }
}

impl DirectoryWindow {
    pub(super) fn sync_ready(&self) -> bool {
        self.split
            .as_ref()
            .is_some_and(|s| matches!(s.state, ListingState::Ready))
            && !self.listing_shows_search_results()
            && matches!(self.listing.state, ListingState::Ready)
    }

    pub(super) fn render_split_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let split = self.split.as_ref().unwrap();
        let palette = self.palette;
        let arrow = if split.peer_left { "←" } else { "→" };
        let enabled = matches!(split.state, ListingState::Ready);
        let selected = enabled && self.effective_selection_count() > 0;
        let can_sync = self.sync_ready();
        let compare = split.compare && !self.listing_shows_search_results();
        let button = |id: &'static str, label: &str, active, enabled| {
            toolbar_button_enabled(id, label, selected_control_color(active, palette), enabled)
                .debug_selector(move || id.to_string())
                .px_2()
                .text_xs()
        };
        div()
            .id("split-actions")
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .overflow_x_scroll()
            .bg(palette.surface)
            .child(
                button("pane-focus", "Switch", false, true).on_click(cx.listener(
                    |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.focus_peer(cx)
                    },
                )),
            )
            .child(
                button("pane-copy", &format!("Copy {arrow}"), false, selected).when(
                    selected,
                    |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            this.transfer_to_peer(FileOperationKind::Copy, cx)
                        }))
                    },
                ),
            )
            .child(
                button("pane-move", &format!("Move {arrow}"), false, selected).when(
                    selected,
                    |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            this.transfer_to_peer(FileOperationKind::Move, cx)
                        }))
                    },
                ),
            )
            .child(
                button(
                    "pane-compare",
                    "Compare",
                    compare,
                    !self.listing_shows_search_results(),
                )
                .aria_selected(compare)
                .when(!self.listing_shows_search_results(), |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        if let Some(split) = this.split.as_mut() {
                            split.compare = !split.compare;
                            cx.notify();
                        }
                    }))
                }),
            )
            .child(
                button(
                    "pane-link",
                    "Link navigation",
                    split.roots.is_some(),
                    enabled,
                )
                .aria_selected(split.roots.is_some())
                .when(enabled, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| this.toggle_link(cx)))
                }),
            )
            .child(
                button("pane-sync", &format!("Sync {arrow}…"), false, can_sync)
                    .aria_label("Preview one-way folder sync")
                    .when(can_sync, |b| {
                        b.on_click(cx.listener(|this, _, _, cx| {
                            if let Some(peer) = this
                                .split
                                .as_ref()
                                .and_then(|s| this.browser.tab_browser(s.peer))
                            {
                                this.preview_folder_sync(peer.path().to_owned(), cx);
                            }
                        }))
                    }),
            )
            .child(
                button("pane-sync-profiles", "Sync profiles…", false, true)
                    .on_click(cx.listener(|this, _, _, cx| this.show_sync_profiles(cx))),
            )
            .when(compare, |bar| {
                bar.child(
                    div()
                        .text_xs()
                        .text_color(palette.muted)
                        .whitespace_nowrap()
                        .child("Top level · name, type, size & date"),
                )
            })
            .into_any_element()
    }

    pub(super) fn pane_heading(
        &self,
        path: &Path,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.palette;
        let id = if active {
            "active-heading"
        } else {
            "peer-heading"
        };
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .role(Role::Button)
            .aria_label(path.display().to_string())
            .flex()
            .items_center()
            .h(px(30.0 * palette.scale))
            .flex_none()
            .px_3()
            .bg(if active {
                palette.selected
            } else {
                palette.surface
            })
            .border_b_1()
            .border_color(if active {
                palette.accent
            } else {
                palette.border
            })
            .text_xs()
            .text_color(if active { palette.text } else { palette.muted })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_ellipsis_start()
                    .child(path.display().to_string()),
            )
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                if !active {
                    this.focus_peer(cx);
                }
            }))
            .into_any_element()
    }

    pub(super) fn render_peer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let split = self.split.as_ref()?;
        let peer = self.browser.tab_browser(split.peer)?;
        let count = peer.visible_entries().len();
        let row_count = count + self.list_groups(peer).len();
        let palette = self.palette;
        let message = match &split.state {
            ListingState::Loading => Some("Loading files…".to_string()),
            ListingState::Failed(error) => Some(format!("Couldn’t load folder · {error}")),
            ListingState::Ready if count == 0 => Some("No visible items".to_string()),
            _ => None,
        };
        let body = if let Some(message) = message {
            div()
                .p_3()
                .text_sm()
                .text_color(palette.muted)
                .child(message)
                .into_any_element()
        } else {
            uniform_list(
                "peer-list",
                row_count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    let Some(id) = this.split.as_ref().map(|s| s.peer) else {
                        return Vec::new();
                    };
                    this.reserve_entry_visuals(range.len());
                    range
                        .filter_map(|row| {
                            let peer = this.browser.tab_browser(id)?;
                            let groups = this.list_groups(peer);
                            let index = match list_row(groups, row) {
                                ListRow::Heading(group) => {
                                    let heading = &groups[group];
                                    return Some(this.render_list_heading(
                                        "peer-group",
                                        group,
                                        heading,
                                    ));
                                }
                                ListRow::Entry(index) => index,
                            };
                            let entry = peer.visible_entries().get(index)?.clone();
                            let path = entry.path.clone();
                            let name = file_name(&entry);
                            let folder = is_folder_like(&entry);
                            let selected = peer.is_selected(&path);
                            let native_icon = this.cached_entry_icon(&entry, cx);
                            let size =
                                (this.settings.appearance.icon_size as f32 + 4.0).clamp(16.0, 28.0);
                            Some(
                                div()
                                    .id(("peer-row", index))
                                    .debug_selector(move || format!("peer-row-{index}"))
                                    .role(Role::ListItem)
                                    .aria_label(name.clone())
                                    .aria_selected(selected)
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .w_full()
                                    .h(px(this.settings.appearance.list_row_height as f32))
                                    .bg(if selected {
                                        palette.selected
                                    } else {
                                        palette.window
                                    })
                                    .hover(move |row| row.bg(palette.hover))
                                    .cursor_pointer()
                                    .child(entry_icon_visual(&entry, native_icon, size, palette))
                                    .child(div().flex_1().min_w_0().truncate().child(name))
                                    .children(this.comparison_badge(&entry, false))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(palette.muted)
                                            .child(entry_detail(&entry, false, false)),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |view,
                                                  event: &gpui::MouseDownEvent,
                                                  window,
                                                  cx| {
                                                window.focus(&view.focus_handle, cx);
                                                view.focus_peer(cx);
                                                view.select_from_pointer(path.clone(), event, cx);
                                                view.sync_column_selection_from_browser();
                                                if event.click_count >= 2 {
                                                    view.open_entry(path.clone(), folder, cx);
                                                }
                                                cx.stop_propagation();
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .into_any_element(),
                            )
                        })
                        .collect()
                }),
            )
            .flex_1()
            .w_full()
            .track_scroll(&split.scroll)
            .into_any_element()
        };
        let drop_target = peer.path().to_owned();
        Some(
            div()
                .id("peer-surface")
                .debug_selector(|| "peer-surface".to_string())
                .role(Role::Region)
                .aria_label("Other folder")
                .flex()
                .flex_col()
                .flex_1()
                .w(px(0.0))
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(self.pane_heading(peer.path(), false, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(30.0 * palette.scale))
                        .border_b_1()
                        .border_color(palette.border)
                        .bg(palette.surface)
                        .px_3()
                        .text_xs()
                        .text_color(palette.muted)
                        .child(sort_label(peer, &SortKey::Name))
                        .child(div().flex_1())
                        .child(sort_label(peer, &SortKey::Size)),
                )
                .child(body)
                .when(matches!(split.state, ListingState::Ready), |area| {
                    area.drag_over::<FileDrag>(move |style, _, _, _| {
                        style.border_1().border_color(palette.accent)
                    })
                    .on_drop(cx.listener(
                        move |this, drag: &FileDrag, window, cx| {
                            cx.stop_propagation();
                            this.drop_files_to(drag, drop_target.clone(), false, window, cx);
                        },
                    ))
                })
                .into_any_element(),
        )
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

    fn click(window: &mut VisualTestContext, id: &'static str) {
        let bounds = window
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        window.simulate_click(bounds.center(), Modifiers::default());
        window.run_until_parked();
    }

    fn ready(view: &DirectoryWindow, _: &App) -> bool {
        matches!(view.listing.state, ListingState::Ready)
            && view
                .split
                .as_ref()
                .is_some_and(|split| matches!(split.state, ListingState::Ready))
    }

    #[gpui::test]
    fn split_navigation_and_keyboard_transfers(cx: &mut TestAppContext) {
        let root = fixture_dir();
        let left = root.join("left");
        let right = root.join("right");
        for dir in [&left, &right] {
            fs::create_dir_all(dir.join("nested")).unwrap();
        }
        fs::write(left.join("copy.txt"), b"copy").unwrap();
        fs::write(left.join("move.txt"), b"move").unwrap();
        fs::write(
            left.join(".explorie.json"),
            r#"{"move.txt":{"status":"review"}}"#,
        )
        .unwrap();
        let services = NativeServices::new(ResourcePaths::test(&root));
        let (view, window) = cx.add_window_view(|_, cx| {
            let view = DirectoryWindow::new(left.clone(), services, cx);
            view.install_shortcut_bindings(cx);
            view
        });
        window.simulate_resize(gpui::size(px(1200.), px(720.)));
        let focus = view.update(window, |view, cx| {
            view.browser.set_view_mode(ViewMode::List);
            view.start_service_events(cx);
            view.start_listing(cx);
            view.focus_handle.clone()
        });
        window.update(|w, cx| w.focus(&focus, cx));
        wait_for(window, &view, "left listing", |v, _| {
            v.browser.entries().len() == 3
        });
        click(window, "toggle-split");
        wait_for(window, &view, "split", ready);
        let a = window.debug_bounds("file-surface").unwrap();
        let b = window.debug_bounds("peer-surface").unwrap();
        assert!(a.size.width > px(200.) && a.right() <= b.left());
        click(window, "peer-heading");
        view.update(window, |v, cx| {
            assert!(v.split.as_ref().unwrap().peer_left);
            v.navigate_to(right.clone(), cx);
        });
        wait_for(window, &view, "right listing", ready);
        window.simulate_keystrokes("f6");
        wait_for(window, &view, "focus left", ready);
        click(window, "pane-compare");
        view.update(window, |v, cx| {
            assert_eq!(v.browser.path(), left);
            let only = v.browser.named_entry("copy.txt".as_ref()).unwrap();
            assert!(v.comparison_badge(only, true).is_some());
            v.browser.select(left.join("copy.txt"));
            cx.notify();
        });
        window.simulate_keystrokes("f7");
        wait_for(window, &view, "copy to peer", |v, _| {
            let peer = v
                .browser
                .tab_browser(v.split.as_ref().unwrap().peer)
                .unwrap();
            peer.named_entry("copy.txt".as_ref()).is_some()
                && v.process_active_operation_count() == 0
        });
        assert_eq!(fs::read(right.join("copy.txt")).unwrap(), b"copy");
        assert!(left.join("copy.txt").exists());
        view.update(window, |v, cx| {
            v.browser.select(left.join("move.txt"));
            cx.notify();
        });
        window.simulate_keystrokes("shift-f7");
        wait_for(window, &view, "move to peer", |v, _| {
            !left.join("move.txt").exists()
                && right.join("move.txt").exists()
                && v.process_active_operation_count() == 0
        });
        assert_eq!(fs::read(right.join("move.txt")).unwrap(), b"move");
        assert_eq!(
            explorie_core::entry_for_path(&right.join("move.txt"))
                .unwrap()
                .custom["status"],
            "review"
        );
        view.update(window, |v, cx| {
            assert!(
                v.undo_ledger
                    .undo_label(SystemTime::now())
                    .contains("move.txt")
            );
            v.undo(cx);
        });
        wait_for(window, &view, "undo move", |v, _| {
            !v.undo_ledger.is_processing() && left.join("move.txt").exists()
        });
        assert_eq!(
            explorie_core::entry_for_path(&left.join("move.txt"))
                .unwrap()
                .custom["status"],
            "review"
        );
        click(window, "pane-link");
        view.update(window, |v, cx| v.navigate_to(left.join("nested"), cx));
        wait_for(window, &view, "linked child", ready);
        view.update(window, |v, cx| {
            assert_eq!(
                v.browser
                    .tab_browser(v.split.as_ref().unwrap().peer)
                    .unwrap()
                    .path(),
                right.join("nested")
            );
            v.go_up(cx);
        });
        wait_for(window, &view, "linked parent", ready);
        view.update(window, |v, cx| {
            let peer = v.split.as_ref().unwrap().peer;
            assert_eq!(v.browser.tab_browser(peer).unwrap().path(), right);
            v.go_up(cx);
            assert!(v.split.as_ref().unwrap().roots.is_none());
            assert_eq!(v.browser.tab_browser(peer).unwrap().path(), right);
            v.close_tab(peer, cx);
            assert!(v.split.is_none());
        });
        remove_fixture(&root);
    }

    #[test]
    fn split_comparison_is_shallow_and_updates_after_refresh() {
        let root = fixture_dir();
        let path = root.join("test");
        fs::write(&path, "sample").unwrap();
        let file = explorie_core::entry_for_path(&path).unwrap();
        let mut peer = BrowserState::new(root.clone());
        let name = path.file_name().unwrap();
        assert_eq!(difference(&file, peer.named_entry(name)), Some("Only here"));
        let mut edited = file.clone();
        edited.size += 1;
        peer.replace_entries(vec![edited.clone()]);
        assert_eq!(
            difference(&file, peer.named_entry(name)),
            Some("Size differs")
        );
        edited.modified += Duration::from_secs(1);
        assert_eq!(difference(&file, Some(&edited)), Some("Older"));
        edited.is_dir = true;
        assert_eq!(difference(&file, Some(&edited)), Some("Type differs"));
        peer.replace_entries(vec![file.clone()]);
        assert_eq!(difference(&file, peer.named_entry(name)), None);
        remove_fixture(&root);
    }
}
