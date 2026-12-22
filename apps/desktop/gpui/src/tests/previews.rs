use super::*;

fn minimal_pdf(page_count: usize) -> Vec<u8> {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut objects = Vec::with_capacity(page_count + 2);
    objects.push("<</Type/Catalog/Pages 2 0 R>>".to_string());
    let kids = (0..page_count)
        .map(|index| format!("{} 0 R", index + 3))
        .collect::<Vec<_>>()
        .join(" ");
    objects.push(format!("<</Type/Pages/Kids[{kids}]/Count {page_count}>>"));
    for _ in 0..page_count {
        objects.push("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]>>".to_string());
    }
    let mut offsets = Vec::with_capacity(objects.len());
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj{object}endobj\n", index + 1).as_bytes());
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
    bytes.extend_from_slice(b"0000000000 65535 f \n");
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(
        format!(
            "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF",
            objects.len() + 1
        )
        .as_bytes(),
    );
    bytes
}

fn minimal_psd(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"8BPS");
    bytes.extend_from_slice(&1_u16.to_be_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&4_u16.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&8_u16.to_be_bytes());
    bytes.extend_from_slice(&3_u16.to_be_bytes());
    bytes.extend_from_slice(&0_u32.to_be_bytes());
    bytes.extend_from_slice(&0_u32.to_be_bytes());
    bytes.extend_from_slice(&0_u32.to_be_bytes());
    bytes.extend_from_slice(&0_u16.to_be_bytes());
    let pixel_count = usize::try_from(u64::from(width) * u64::from(height)).unwrap();
    for channel in color {
        bytes.extend(std::iter::repeat_n(channel, pixel_count));
    }
    bytes
}

#[derive(Debug)]
struct FakeGpuiAudioState {
    position: Duration,
    paused: bool,
    stopped: bool,
    volume: f32,
}

impl Default for FakeGpuiAudioState {
    fn default() -> Self {
        Self {
            position: Duration::ZERO,
            paused: true,
            stopped: false,
            volume: 0.8,
        }
    }
}

#[derive(Default)]
struct FakeGpuiAudioPlayback {
    state: Mutex<FakeGpuiAudioState>,
}

impl AudioPlayback for FakeGpuiAudioPlayback {
    fn duration(&self) -> Option<Duration> {
        Some(Duration::from_secs(80))
    }

    fn position(&self) -> Duration {
        self.state.lock().unwrap().position
    }

    fn is_paused(&self) -> bool {
        self.state.lock().unwrap().paused
    }

    fn is_empty(&self) -> bool {
        self.state.lock().unwrap().stopped
    }

    fn play(&self) {
        let mut state = self.state.lock().unwrap();
        state.paused = false;
        state.stopped = false;
    }

    fn pause(&self) {
        self.state.lock().unwrap().paused = true;
    }

    fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.paused = true;
        state.stopped = true;
    }

    fn seek(&self, position: Duration) -> ServiceResult<()> {
        let mut state = self.state.lock().unwrap();
        state.position = position;
        state.stopped = false;
        Ok(())
    }

    fn volume(&self) -> f32 {
        self.state.lock().unwrap().volume
    }

    fn set_volume(&self, volume: f32) {
        self.state.lock().unwrap().volume = volume;
    }
}

struct FakeGpuiAudioBackend {
    playback: Arc<FakeGpuiAudioPlayback>,
}

impl AudioBackend for FakeGpuiAudioBackend {
    fn open(&self, _path: &Path) -> ServiceResult<Arc<dyn AudioPlayback>> {
        *self.playback.state.lock().unwrap() = FakeGpuiAudioState::default();
        Ok(self.playback.clone())
    }
}

struct FakeGpuiVideoPlayback {
    status: Mutex<VideoStatus>,
    frame: Mutex<Option<VideoFrame>>,
    stopped: Mutex<bool>,
}

impl FakeGpuiVideoPlayback {
    fn new(path: PathBuf) -> Self {
        Self {
            status: Mutex::new(VideoStatus {
                path,
                duration_ms: Some(80_000),
                position_ms: 0,
                width: 640,
                height: 360,
                playing: false,
                finished: false,
                has_audio: true,
                volume: 0.8,
            }),
            frame: Mutex::new(Some(VideoFrame {
                width: 2,
                height: 2,
                position_ms: 0,
                bgra: vec![
                    0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255,
                ]
                .into(),
            })),
            stopped: Mutex::new(false),
        }
    }
}

impl VideoPlayback for FakeGpuiVideoPlayback {
    fn status(&self) -> VideoStatus {
        self.status.lock().unwrap().clone()
    }

    fn take_frame(&self) -> Option<VideoFrame> {
        self.frame.lock().unwrap().clone()
    }

    fn play(&self) -> ServiceResult<VideoStatus> {
        let mut status = self.status.lock().unwrap();
        status.playing = true;
        status.finished = false;
        *self.stopped.lock().unwrap() = false;
        Ok(status.clone())
    }

    fn pause(&self) -> ServiceResult<VideoStatus> {
        let mut status = self.status.lock().unwrap();
        status.playing = false;
        Ok(status.clone())
    }

    fn seek(&self, position: Duration) -> ServiceResult<VideoStatus> {
        let mut status = self.status.lock().unwrap();
        status.position_ms = u64::try_from(position.as_millis()).unwrap();
        self.frame.lock().unwrap().as_mut().unwrap().position_ms = status.position_ms;
        Ok(status.clone())
    }

    fn set_volume(&self, volume: f32) -> ServiceResult<VideoStatus> {
        let mut status = self.status.lock().unwrap();
        status.volume = volume.clamp(0.0, 1.0);
        Ok(status.clone())
    }

    fn stop(&self) {
        let mut status = self.status.lock().unwrap();
        status.playing = false;
        *self.stopped.lock().unwrap() = true;
    }
}

struct FakeGpuiVideoBackend {
    playback: Arc<FakeGpuiVideoPlayback>,
}

impl VideoBackend for FakeGpuiVideoBackend {
    fn open(&self, _path: &Path) -> ServiceResult<Arc<dyn VideoPlayback>> {
        *self.playback.stopped.lock().unwrap() = false;
        Ok(self.playback.clone())
    }
}

#[derive(Default)]
struct FakeFinderTagsState {
    tags: Vec<String>,
    get_calls: usize,
    set_calls: usize,
    fail_next_set: bool,
}

#[derive(Clone, Default)]
struct FakeFinderTagsBackend {
    state: Arc<Mutex<FakeFinderTagsState>>,
}

impl FinderTagsBackend for FakeFinderTagsBackend {
    fn supported(&self) -> bool {
        true
    }

    fn get(&self, _path: &Path) -> std::io::Result<Vec<String>> {
        let mut state = self.state.lock().unwrap();
        state.get_calls += 1;
        Ok(state.tags.clone())
    }

    fn set(&self, _path: &Path, tags: &[String]) -> std::io::Result<()> {
        let mut state = self.state.lock().unwrap();
        state.set_calls += 1;
        if state.fail_next_set {
            state.fail_next_set = false;
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "fake Finder tag write denied",
            ));
        }
        state.tags = tags.to_vec();
        Ok(())
    }
}

#[gpui::test]
fn native_text_preview_is_bounded_generation_safe_and_recovers_from_failure(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let first = directory.join("first.txt");
    let second = directory.join("second.txt");
    let image_path = directory.join("pixel.png");
    let missing = directory.join("missing.txt");
    fs::write(&first, vec![b'a'; 600 * 1024]).unwrap();
    fs::write(&second, "second preview wins").unwrap();
    fs::write(
        &image_path,
        [
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1,
            8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 8, 215, 99, 248, 207,
            192, 240, 31, 0, 5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66,
            96, 130,
        ],
    )
    .unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    let entry = |path: PathBuf| FileEntry {
        id: Uuid::new_v4(),
        path,
        size: 600 * 1024,
        modified: SystemTime::UNIX_EPOCH,
        created: None,
        permissions: None,
        hidden: false,
        is_dir: false,
        custom: std::collections::HashMap::new(),
        is_symlink: false,
        is_junction: false,
        link_target: None,
        has_xattrs: false,
        is_package: false,
        link_target_is_dir: false,
        is_cloud_placeholder: false,
        tags: Vec::new(),
    };

    view.update(cx, |view, cx| {
        view.browser
            .replace_entries(vec![entry(first.clone()), entry(second.clone())]);
        view.browser.select(first.clone());
        view.preview_selected(cx);
        view.browser.select(second.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(view.preview.state, PreviewState::Ready { .. })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, _| match &view.preview.state {
        PreviewState::Ready {
            path,
            content: PreviewContent::Text(preview),
        } => {
            assert_eq!(path, &second);
            assert_eq!(&*preview.text, "second preview wins");
            assert!(!preview.truncated);
        }
        state => panic!("unexpected preview state: {state:?}"),
    });

    view.update(cx, |view, cx| {
        view.select_previous(cx);
        assert_eq!(view.browser.selected_path(), Some(first.as_path()));
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(view.preview.state, PreviewState::Ready { .. })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, _| match &view.preview.state {
        PreviewState::Ready {
            content: PreviewContent::Text(preview),
            ..
        } => {
            assert_eq!(
                preview.text.len(),
                preview_panel::text_preview_bytes() as usize
            );
            assert!(preview.truncated);
        }
        state => panic!("unexpected preview state: {state:?}"),
    });

    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(cx, |view, cx| {
        view.browser
            .replace_entries(vec![entry(image_path.clone())]);
        view.browser.select(image_path.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                &view.preview.state,
                PreviewState::Ready {
                    path,
                    content: PreviewContent::Image(render_path),
                } if path == &image_path && render_path == &image_path
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, _| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready {
                path,
                content: PreviewContent::Image(render_path),
            } if path == &image_path && render_path == &image_path
        ));
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                view.preview.photo_metadata,
                PhotoMetadataState::Ready { .. }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, _| {
        assert!(matches!(
            &view.preview.photo_metadata,
            PhotoMetadataState::Ready { path, metadata }
                if path == &image_path
                    && metadata.width == Some(1)
                    && metadata.height == Some(1)
        ));
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![entry(missing.clone())]);
        view.browser.select(missing.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(view.preview.state, PreviewState::Failed { .. })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Failed { path, error }
                if path == &missing && error.code == ErrorCode::NotFound
        ));
        view.close_preview(cx);
        assert!(matches!(view.preview.state, PreviewState::Closed));
    });

    assert_eq!(fs::metadata(&first).unwrap().len(), 600 * 1024);
    remove_fixture(&directory);
}

#[gpui::test]
fn native_code_preview_highlights_wraps_and_honors_script_safety(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let rust_path = directory.join("preview.rs");
    let markdown_path = directory.join("notes.md");
    let script_path = directory.join("cleanup.ps1");
    fs::write(
        &rust_path,
        "// stays local\npub fn answer() -> u32 { 42 }\nlet label = \"explorie\";\n",
    )
    .unwrap();
    fs::write(
        &markdown_path,
        "# Preview parity\n\nThis paragraph wraps instead of forcing horizontal scrolling.",
    )
    .unwrap();
    fs::write(&script_path, "Write-Output \"local\"\n").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![
            absolute_entry(rust_path.clone()),
            absolute_entry(markdown_path.clone()),
            absolute_entry(script_path.clone()),
        ]);
        view.browser.select(rust_path.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                &view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Text(preview),
                    ..
                } if preview.language.as_deref() == Some("Rust")
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, _| {
        let PreviewState::Ready {
            content: PreviewContent::Text(preview),
            ..
        } = &view.preview.state
        else {
            panic!("Rust preview should be ready");
        };
        assert!(!preview.wrapped);
        assert!((0..preview.line_count()).any(|line| {
            preview
                .line_syntax_spans(line)
                .iter()
                .any(|(_, kind)| *kind == TextHighlightKind::Keyword)
        }));
        let service_highlights = view
            .services
            .previews
            .read_text(rust_path.clone(), preview_panel::text_preview_bytes())
            .wait()
            .unwrap()
            .highlights
            .len();
        assert_eq!(preview.highlight_count(), service_highlights);
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(cx, |view, cx| {
        assert!(!view.settings.behavior.preview_executable_scripts);
        view.browser.select(script_path.clone());
        view.preview_selected(cx);
        assert!(matches!(
            view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::BlockedScript,
                ..
            }
        ));
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| view.toggle_script_preview(cx));
    wait_for_view(&view, cx, "the allowed script's text preview", |view| {
        matches!(
            view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Text(_),
                ..
            }
        )
    });
    view.update(cx, |view, cx| {
        assert!(view.settings.behavior.preview_executable_scripts);
        assert!(matches!(
            view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Text(_),
                ..
            }
        ));
        view.toggle_script_preview(cx);
        assert!(matches!(
            view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::BlockedScript,
                ..
            }
        ));
        view.browser.select(markdown_path.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                &view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Rich(_),
                    ..
                }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, _| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Rich(preview),
                ..
            } if preview.subtitle.contains("Rendered Markdown")
                && preview.blocks.iter().any(|block| block.text.contains("wraps"))
        ));
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(cx, |view, cx| view.close_preview(cx));
    remove_fixture(&directory);
}

#[gpui::test]
fn native_pdf_preview_renders_pages_navigates_and_recovers(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let pdf_path = directory.join("document.pdf");
    let malformed_path = directory.join("malformed.pdf");
    fs::write(&pdf_path, minimal_pdf(2)).unwrap();
    fs::write(&malformed_path, b"not a PDF").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services.clone(), cx));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![
            absolute_entry(pdf_path.clone()),
            absolute_entry(malformed_path.clone()),
        ]);
        view.browser.select(pdf_path.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                &view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Pdf { page, .. },
                    ..
                } if page.page_index == 0
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        let PreviewState::Ready {
            path,
            content: PreviewContent::Pdf { page, tool },
        } = &view.preview.state
        else {
            panic!("PDF preview should be ready: {:?}", view.preview.state);
        };
        assert_eq!(path, &pdf_path);
        assert_eq!(page.page_count, 2);
        assert_eq!(page.page_index, 0);
        assert!(page.image_path.is_file());
        assert!(tool.is_none());
        assert!(view.preview.pdf_fit);
        view.adjust_pdf_zoom(25, cx);
        assert_eq!(view.preview.pdf_zoom_percent, 125);
        assert!(!view.preview.pdf_fit);
        view.fit_pdf_page(cx);
        assert!(view.preview.pdf_fit);
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(cx, |view, cx| view.move_pdf_page(1, cx));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                &view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Pdf { page, .. },
                    ..
                } if page.page_index == 1
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Pdf { page, .. },
                ..
            } if page.page_index == 1
        ));
        view.browser.select(malformed_path.clone());
        view.preview_selected(cx);
    });
    wait_for_view(&view, cx, "the malformed PDF's fallback", |view| {
        matches!(
            &view.preview.state,
            PreviewState::Ready {
                path,
                content: PreviewContent::Fallback { .. },
            } if path == &malformed_path
        )
    });
    view.update(cx, |view, cx| {
        assert!(
            matches!(
                &view.preview.state,
                PreviewState::Ready {
                    path,
                    content: PreviewContent::Fallback {
                        error: Some(error),
                        ..
                    },
                } if path == &malformed_path && error.code == ErrorCode::InvalidInput
            ),
            "unexpected malformed PDF preview state: {:?}",
            view.preview.state
        );
        fs::write(&malformed_path, minimal_pdf(1)).unwrap();
        view.retry_preview(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                &view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Pdf { page, .. },
                    ..
                } if page.page_count == 1
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Pdf { page, .. },
                ..
            } if page.page_count == 1
        ));
        view.close_preview(cx);
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn clearing_preview_cache_refreshes_the_open_cached_preview(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let pdf_path = directory.join("cached.pdf");
    fs::write(&pdf_path, minimal_pdf(1)).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let cache_dir = services.previews.cache_dir().to_path_buf();
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services.clone(), cx));

    view.update(cx, |view, cx| {
        view.browser
            .replace_entries(vec![absolute_entry(pdf_path.clone())]);
        view.browser.select(pdf_path.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                &view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Pdf { page, .. },
                    ..
                } if page.image_path.is_file()
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    fs::create_dir_all(&cache_dir).unwrap();
    let sentinel = cache_dir.join("stale-preview-sentinel");
    fs::write(&sentinel, b"stale").unwrap();
    let generation = view.update(cx, |view, cx| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready {
                path,
                content: PreviewContent::Pdf { page, .. },
            } if path == &pdf_path && page.image_path.is_file()
        ));
        let generation = view.preview.generation;
        view.clear_preview_cache(cx);
        generation
    });

    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            view.preview.generation > generation
                && !sentinel.exists()
                && matches!(
                    &view.preview.state,
                    PreviewState::Ready {
                        path,
                        content: PreviewContent::Pdf { page, .. },
                    } if path == &pdf_path && page.image_path.is_file()
                )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    view.update(cx, |view, _| {
        assert_eq!(view.preview.generation, generation.wrapping_add(1));
        assert!(!sentinel.exists());
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready {
                path,
                content: PreviewContent::Pdf { page, .. },
            } if path == &pdf_path && page.image_path.is_file()
        ));
        assert_eq!(
            view.status_message.as_deref(),
            Some("Preview cache cleared; refreshing preview…")
        );
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );

    remove_fixture(&directory);
}

#[gpui::test]
fn native_audio_preview_renders_controls_and_owns_playback_lifecycle(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let audio_path = directory.join("local-track.mp3");
    let text_path = directory.join("notes.txt");
    fs::write(&audio_path, b"fake decoder input").unwrap();
    fs::write(&text_path, "next preview").unwrap();
    let playback = Arc::new(FakeGpuiAudioPlayback::default());
    let services = NativeServices::with_audio_backend(
        ResourcePaths::test(&directory),
        Arc::new(FakeGpuiAudioBackend {
            playback: Arc::clone(&playback),
        }),
    );
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services.clone(), cx));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![
            absolute_entry(audio_path.clone()),
            absolute_entry(text_path.clone()),
        ]);
        view.browser.select(audio_path.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Audio,
                    ..
                }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready {
                path,
                content: PreviewContent::Audio,
            } if path == &audio_path
        ));
        let status = view
            .media
            .read(cx)
            .audio_status
            .as_ref()
            .expect("audio status");
        assert_eq!(status.duration_ms, Some(80_000));
        assert!(!status.playing, "audio previews must not autoplay");
        view.media
            .update(cx, |media, cx| media.toggle_audio_playback(cx));
        assert!(view.media.read(cx).audio_status.as_ref().unwrap().playing);
        view.media
            .update(cx, |media, cx| media.seek_audio_fraction(0.5, cx));
        assert_eq!(
            view.media
                .read(cx)
                .audio_status
                .as_ref()
                .unwrap()
                .position_ms,
            40_000
        );
        view.media
            .update(cx, |media, cx| media.adjust_audio_volume(-0.3, cx));
        assert!(
            (view.media.read(cx).audio_status.as_ref().unwrap().volume - 0.5).abs() < f32::EPSILON
        );
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(cx, |view, cx| {
        playback.state.lock().unwrap().stopped = true;
        view.media
            .update(cx, |media, _| media.refresh_audio_status());
        assert!(view.media.read(cx).audio_status.as_ref().unwrap().finished);
        view.media
            .update(cx, |media, cx| media.toggle_audio_playback(cx));
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, cx| {
            view.media
                .read(cx)
                .audio_status
                .as_ref()
                .is_some_and(|status| status.playing)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(view.media.read(cx).audio_status.as_ref().unwrap().playing);
    });

    view.update(cx, |view, cx| {
        view.set_preview_tab(PreviewTab::Metadata, cx);
        assert!(playback.state.lock().unwrap().paused);
        view.set_preview_tab(PreviewTab::Preview, cx);
        view.media
            .update(cx, |media, cx| media.toggle_audio_playback(cx));
        view.browser.select(text_path.clone());
        view.preview_selected(cx);
        assert!(playback.state.lock().unwrap().stopped);
        assert!(view.media.read(cx).audio_status.is_none());
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Text(_),
                    ..
                }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, _| {
        assert!(matches!(
            view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Text(_),
                ..
            }
        ));
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn native_video_preview_renders_controls_and_owns_decoder_lifecycle(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let video_path = directory.join("local-clip.mp4");
    let text_path = directory.join("notes.txt");
    fs::write(&video_path, b"fake decoder input").unwrap();
    fs::write(&text_path, "next preview").unwrap();
    let playback = Arc::new(FakeGpuiVideoPlayback::new(video_path.clone()));
    let services = NativeServices::with_video_backend(
        ResourcePaths::test(&directory),
        Arc::new(FakeGpuiVideoBackend {
            playback: Arc::clone(&playback),
        }),
    );
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services.clone(), cx));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![
            absolute_entry(video_path.clone()),
            absolute_entry(text_path.clone()),
        ]);
        view.browser.select(video_path.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Video,
                    ..
                }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready {
                path,
                content: PreviewContent::Video,
            } if path == &video_path
        ));
        assert!(!view.media.read(cx).video_status.as_ref().unwrap().playing);
        assert_eq!(
            view.media
                .read(cx)
                .video_status
                .as_ref()
                .unwrap()
                .duration_ms,
            Some(80_000)
        );
        assert!(view.media.read(cx).video_frame.is_some());
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(cx, |view, cx| {
        view.media
            .update(cx, |media, cx| media.toggle_video_playback(cx));
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, cx| {
            view.media
                .read(cx)
                .video_status
                .as_ref()
                .is_some_and(|status| status.playing)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(view.media.read(cx).video_status.as_ref().unwrap().playing);
        view.media
            .update(cx, |media, cx| media.seek_video_fraction(0.5, cx));
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, cx| {
            view.media
                .read(cx)
                .video_status
                .as_ref()
                .is_some_and(|status| status.position_ms == 40_000)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert_eq!(
            view.media
                .read(cx)
                .video_status
                .as_ref()
                .unwrap()
                .position_ms,
            40_000
        );
        assert_eq!(view.media.read(cx).video_frame_position_ms, Some(40_000));
        view.media
            .update(cx, |media, cx| media.adjust_video_volume(-0.3, cx));
        assert!(
            (view.media.read(cx).video_status.as_ref().unwrap().volume - 0.5).abs() < f32::EPSILON
        );
        view.set_preview_tab(PreviewTab::Metadata, cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, cx| {
            view.media
                .read(cx)
                .video_status
                .as_ref()
                .is_some_and(|status| !status.playing)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(!view.media.read(cx).video_status.as_ref().unwrap().playing);
        view.set_preview_tab(PreviewTab::Preview, cx);
        view.browser.select(text_path.clone());
        view.preview_selected(cx);
        assert!(*playback.stopped.lock().unwrap());
        assert!(view.media.read(cx).video_status.is_none());
        assert!(view.media.read(cx).video_frame.is_none());
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Text(_),
                    ..
                }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    services.video.stop();
    remove_fixture(&directory);
}

#[gpui::test]
fn real_ffmpeg_video_preview_recovers_renders_and_plays(cx: &mut TestAppContext) {
    let available = std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
        && std::process::Command::new("ffprobe")
            .arg("-version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
    if !available {
        eprintln!("skipping rendered FFmpeg video test: helpers unavailable");
        return;
    }

    let directory = fixture_dir();
    let video_path = directory.join("real-clip.mp4");
    fs::write(&video_path, b"malformed video").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services.clone(), cx));
    view.update(cx, |view, cx| {
        view.browser
            .replace_entries(vec![absolute_entry(video_path.clone())]);
        view.browser.select(video_path.clone());
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(
                view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Fallback { .. },
                    ..
                }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, _| {
        assert!(matches!(
            view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Fallback {
                    error: Some(ServiceError {
                        code: ErrorCode::InvalidInput,
                        ..
                    }),
                    ..
                },
                ..
            }
        ));
    });

    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=15",
            "-t",
            "1",
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
            "-y",
        ])
        .arg(&video_path)
        .status()
        .unwrap();
    assert!(generated.success());
    view.update(cx, |view, cx| view.retry_preview(cx));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, cx| {
            matches!(
                view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Video,
                    ..
                }
            ) && view.media.read(cx).video_frame.is_some()
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(matches!(
            view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Video,
                ..
            }
        ));
        assert_eq!(
            view.media
                .read(cx)
                .video_status
                .as_ref()
                .map(|status| (status.width, status.height)),
            Some((160, 90))
        );
        assert!(view.media.read(cx).video_frame.is_some());
        view.media
            .update(cx, |media, cx| media.toggle_video_playback(cx));
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, cx| {
            view.media
                .update(cx, |media, cx| media.refresh_video_frame(cx));
            view.media
                .read(cx)
                .video_status
                .as_ref()
                .is_some_and(|status| status.playing && status.position_ms > 0)
                && view
                    .media
                    .read(cx)
                    .video_frame_position_ms
                    .is_some_and(|position| position > 0)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert!(
            view.media
                .read(cx)
                .video_status
                .as_ref()
                .is_some_and(|status| status.position_ms > 0)
        );
        assert!(
            view.media
                .read(cx)
                .video_frame_position_ms
                .is_some_and(|position| position > 0)
        );
        view.close_preview(cx);
        assert!(view.media.read(cx).video_status.is_none());
    });
    services.video.stop();
    remove_fixture(&directory);
}

#[gpui::test]
fn native_preview_inspector_renders_tabs_and_persists_custom_fields(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let file = directory.join("report.txt");
    fs::write(&file, "preview inspector proof").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    let mut entry = absolute_entry(file.clone());
    entry.size = fs::metadata(&file).unwrap().len();
    entry
        .custom
        .insert("status".to_string(), serde_json::json!("Todo"));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![entry]);
        view.browser.select(file.clone());
        view.preview_selected(cx);
        view.set_preview_tab(PreviewTab::Metadata, cx);
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| {
        assert_eq!(view.preview.tab, PreviewTab::Metadata);
        view.set_preview_tab(PreviewTab::CustomFields, cx);
        view.begin_add_custom_field(cx);
        for character in ["p", "r", "i", "o", "r", "i", "t", "y"] {
            view.handle_custom_field_key(
                &KeyDownEvent {
                    keystroke: Keystroke::parse(character).unwrap().with_simulated_ime(),
                    is_held: false,
                    prefer_character_input: false,
                },
                cx,
            );
        }
        view.handle_custom_field_key(
            &KeyDownEvent {
                keystroke: Keystroke::parse("tab").unwrap(),
                is_held: false,
                prefer_character_input: false,
            },
            cx,
        );
        for character in ["h", "i", "g", "h"] {
            view.handle_custom_field_key(
                &KeyDownEvent {
                    keystroke: Keystroke::parse(character).unwrap().with_simulated_ime(),
                    is_held: false,
                    prefer_character_input: false,
                },
                cx,
            );
        }
        view.handle_custom_field_key(
            &KeyDownEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
                is_held: false,
                prefer_character_input: false,
            },
            cx,
        );
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            view.preview
                .custom_fields_editor
                .as_ref()
                .is_some_and(|editor| !editor.pending && editor.fields.contains_key("priority"))
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let schema: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join(".explorie.json")).unwrap()).unwrap();
    assert_eq!(schema["report.txt"]["status"], "Todo");
    assert_eq!(schema["report.txt"]["priority"], "high");
    view.update(cx, |view, cx| {
        let editor = view.preview.custom_fields_editor.as_ref().unwrap();
        assert_eq!(editor.fields["priority"], "high");
        assert!(editor.draft.is_none());
        view.remove_custom_field("status", cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            view.preview
                .custom_fields_editor
                .as_ref()
                .is_some_and(|editor| !editor.pending && !editor.fields.contains_key("status"))
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    let schema: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join(".explorie.json")).unwrap()).unwrap();
    assert!(schema["report.txt"].get("status").is_none());
    assert_eq!(schema["report.txt"]["priority"], "high");
    assert!(file.is_file());
    remove_fixture(&directory);
}

#[gpui::test]
fn preview_navigation_skips_folders_and_dispatches_pointer_and_arrow_paths(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let first = directory.join("a.txt");
    let folder = directory.join("between");
    let second = directory.join("b.txt");
    fs::write(&first, "first preview").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(&second, "second preview").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    let mut folder_entry = absolute_entry(folder);
    folder_entry.is_dir = true;
    view.update(window, |view, cx| {
        view.browser.replace_entries(vec![
            folder_entry,
            absolute_entry(first.clone()),
            absolute_entry(second.clone()),
        ]);
        view.browser.select(first.clone());
        view.settings.view.show_preview_panel = true;
        view.sync_pinned_preview(cx);
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if window.debug_bounds("preview-file-counter").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    assert!(window.debug_bounds("preview-previous").is_some());
    assert!(window.debug_bounds("preview-next").is_some());
    assert!(window.debug_bounds("preview-file-counter").is_some());
    let narrow_sidebar = window.debug_bounds("sidebar").unwrap();
    let narrow_preview = window.debug_bounds("preview-panel").unwrap();
    assert!(narrow_preview.left() >= narrow_sidebar.right());
    assert_eq!(
        f32::from(window.debug_bounds("browser-toolbar").unwrap().size.height),
        72.0
    );
    window.simulate_resize(gpui::size(px(1200.0), px(720.0)));
    window.run_until_parked();
    assert!(window.debug_bounds("preview-previous").is_some());
    assert!(window.debug_bounds("preview-next").is_some());
    assert!(window.debug_bounds("preview-file-counter").is_some());
    let wide_toolbar = window.debug_bounds("browser-toolbar").unwrap();
    let wide_tabs = window.debug_bounds("tabs").unwrap();
    let wide_surface = window.debug_bounds("file-surface").unwrap();
    let wide_preview = window.debug_bounds("preview-panel").unwrap();
    assert_eq!(f32::from(wide_toolbar.size.height), 40.0);
    assert!(wide_toolbar.bottom() <= wide_tabs.top());
    assert!(wide_preview.left() >= wide_surface.right());
    assert!(wide_preview.top() >= wide_tabs.bottom());
    view.update(window, |view, _| {
        let (position, total, previous, next) = view.preview_navigation(&first);
        assert_eq!((position, total), (1, 2));
        assert!(previous.is_none());
        assert_eq!(next.as_deref(), Some(second.as_path()));
    });

    let next = window.debug_bounds("preview-next").unwrap().center();
    window.simulate_click(next, gpui::Modifiers::default());
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            view.preview.state.path() == Some(second.as_path())
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        assert_eq!(view.browser.selected_path(), Some(second.as_path()));
        assert_eq!(view.preview_navigation(&second).0, 2);
    });

    window.simulate_click(next, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, cx| {
        assert_eq!(view.preview.state.path(), Some(second.as_path()));
        view.column_left(cx);
        assert_eq!(view.preview.state.path(), Some(first.as_path()));
        view.select_next(cx);
        assert_eq!(view.preview.state.path(), Some(second.as_path()));
        view.close_preview(cx);
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn quick_look_terminal_states_are_centered_in_the_preview_canvas(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let file = directory.join("missing.txt");
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    view.update(window, |view, cx| {
        view.quick_look.open = true;
        view.quick_look.paths = vec![file.clone()];
        view.preview.state = PreviewState::Failed {
            path: file.clone(),
            error: ServiceError::new(
                ErrorCode::InvalidInput,
                "Preview detection requires a regular file",
            ),
        };
        cx.notify();
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    let content = window.debug_bounds("quick-look-content").unwrap();
    let retry = window.debug_bounds("retry-preview").unwrap();
    assert!(
        (f32::from(retry.center().x) - f32::from(content.center().x)).abs() <= 1.0,
        "retry action should be horizontally centered in the preview canvas"
    );
    assert!(
        (f32::from(retry.center().y) - f32::from(content.center().y)).abs() <= 80.0,
        "retry action should stay near the vertical center of the preview canvas"
    );

    view.update(window, |view, cx| {
        view.preview.state = PreviewState::Loading { path: file.clone() };
        cx.notify();
    });
    window.run_until_parked();
    assert_eq!(
        window.debug_bounds("preview-loading").unwrap().center(),
        window.debug_bounds("quick-look-content").unwrap().center()
    );

    view.update(window, |view, cx| {
        view.preview.state = PreviewState::Ready {
            path: file.clone(),
            content: PreviewContent::BlockedScript,
        };
        cx.notify();
    });
    window.run_until_parked();
    assert_eq!(
        window
            .debug_bounds("preview-blocked-script")
            .unwrap()
            .center(),
        window.debug_bounds("quick-look-content").unwrap().center()
    );

    remove_fixture(&directory);
}

#[gpui::test]
fn quick_look_restores_legacy_modal_geometry_navigation_and_pinned_preview_return(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let first = directory.join("alpha.txt");
    let folder = directory.join("between");
    let second = directory.join("beta.txt");
    fs::write(&first, "alpha preview").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(&second, "beta preview").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    let mut folder_entry = absolute_entry(folder);
    folder_entry.is_dir = true;
    view.update(window, |view, cx| {
        view.install_shortcut_bindings(cx);
        view.browser.replace_entries(vec![
            folder_entry,
            absolute_entry(first.clone()),
            absolute_entry(second.clone()),
        ]);
        view.browser.select(first.clone());
        cx.notify();
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    window.update(|window, cx| {
        let result = window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("space").unwrap(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        assert!(!result.propagate);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if window.debug_bounds("quick-look-modal").is_some()
            && view.update(window, |view, _| {
                matches!(view.preview.state, PreviewState::Ready { .. })
            })
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let backdrop = window.debug_bounds("quick-look-backdrop").unwrap();
    let modal = window.debug_bounds("quick-look-modal").unwrap();
    let header = window.debug_bounds("quick-look-header").unwrap();
    let content = window.debug_bounds("quick-look-content").unwrap();
    assert_eq!(f32::from(backdrop.size.width), 800.0);
    assert_eq!(f32::from(backdrop.size.height), 600.0);
    assert_eq!(f32::from(modal.size.width), 776.0);
    assert_eq!(f32::from(modal.size.height), 576.0);
    assert_eq!(modal.center(), backdrop.center());
    assert_eq!(f32::from(header.size.height), 54.0);
    assert_eq!(content.top(), header.bottom());
    assert!(window.debug_bounds("preview-panel").is_none());
    view.update(window, |view, _| {
        assert!(view.quick_look.open);
        assert_eq!(view.preview_navigation(&first).0, 1);
    });

    window.update(|window, cx| {
        let duplicate = window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("space").unwrap(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        assert!(!duplicate.propagate);
        let held = window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("space").unwrap(),
                is_held: true,
                prefer_character_input: false,
            }),
            cx,
        );
        assert!(!held.propagate);
        let released = window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                keystroke: Keystroke::parse("space").unwrap(),
            }),
            cx,
        );
        assert!(!released.propagate);
    });
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(view.quick_look.open);
        assert_eq!(view.browser.path(), directory.as_path());
        assert_eq!(view.browser.selected_path(), Some(first.as_path()));
    });

    window.simulate_keystrokes("right");
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            view.preview.state.path() == Some(second.as_path())
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        assert!(view.quick_look.open);
        assert_eq!(view.browser.selected_path(), Some(second.as_path()));
        assert_eq!(view.preview_navigation(&second).0, 2);
    });

    let info = window.debug_bounds("quick-look-info").unwrap().center();
    window.simulate_click(info, gpui::Modifiers::default());
    window.run_until_parked();
    assert!(window.debug_bounds("quick-look-info-drawer").is_some());

    window.update(|window, cx| {
        let pressed = window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("space").unwrap(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        assert!(!pressed.propagate);
        let released = window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
                keystroke: Keystroke::parse("space").unwrap(),
            }),
            cx,
        );
        assert!(!released.propagate);
    });
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(!view.quick_look.open);
        assert!(!view.quick_look.info_open);
        assert!(matches!(view.preview.state, PreviewState::Closed));
        assert_eq!(view.browser.path(), directory.as_path());
        assert_eq!(view.browser.selected_path(), Some(second.as_path()));
    });
    assert!(window.debug_bounds("quick-look-backdrop").is_none());

    view.update(window, |view, cx| {
        view.settings.view.show_preview_panel = true;
        view.browser.select(first.clone());
        view.sync_pinned_preview(cx);
        view.toggle_quick_look_selected(cx);
    });
    window.run_until_parked();
    assert!(window.debug_bounds("quick-look-modal").is_some());
    let close = window.debug_bounds("quick-look-close").unwrap().center();
    window.simulate_click(close, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(!view.quick_look.open);
        assert_eq!(view.preview.state.path(), Some(first.as_path()));
    });
    assert!(window.debug_bounds("preview-panel").is_some());

    view.update(window, |view, cx| view.toggle_quick_look_selected(cx));
    window.run_until_parked();
    let outside = gpui::point(px(4.0), backdrop.center().y);
    window.simulate_click(outside, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| assert!(!view.quick_look.open));

    remove_fixture(&directory);
}

#[gpui::test]
fn quick_look_preserves_multi_selection_and_uses_it_as_the_navigation_set(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let first = directory.join("alpha.txt");
    let skipped = directory.join("between.txt");
    let last = directory.join("omega.txt");
    fs::write(&first, "alpha preview").unwrap();
    fs::write(&skipped, "not selected").unwrap();
    fs::write(&last, "omega preview").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    view.update(window, |view, cx| {
        view.install_shortcut_bindings(cx);
        view.browser.replace_entries(vec![
            absolute_entry(first.clone()),
            absolute_entry(skipped.clone()),
            absolute_entry(last.clone()),
        ]);
        view.browser
            .replace_selection(vec![first.clone(), last.clone()]);
        view.toggle_quick_look_selected(cx);
    });
    window.simulate_resize(gpui::size(px(900.0), px(640.0)));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if window.debug_bounds("quick-look-index").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    view.update(window, |view, _| {
        assert_eq!(view.quick_look.paths, vec![first.clone(), last.clone()]);
        assert_eq!(view.browser.selection_count(), 2);
        assert_eq!(view.preview_navigation(&first).1, 2);
    });
    let index = window.debug_bounds("quick-look-index").unwrap().center();
    window.simulate_click(index, gpui::Modifiers::default());
    window.run_until_parked();
    assert!(window.debug_bounds("quick-look-index-sheet").is_some());
    assert!(window.debug_bounds("quick-look-index-item-0").is_some());
    assert!(window.debug_bounds("quick-look-index-item-1").is_some());

    window.simulate_keystrokes("escape");
    window.run_until_parked();
    view.update(window, |view, _| assert!(view.quick_look.open));
    assert!(window.debug_bounds("quick-look-index-sheet").is_none());

    window.simulate_keystrokes("right");
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            view.preview.state.path() == Some(last.as_path())
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        assert_eq!(view.browser.selection_count(), 2);
        assert!(view.browser.is_selected(&first));
        assert!(view.browser.is_selected(&last));
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn column_view_owns_a_terminal_preview_without_stealing_hierarchy_navigation(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let first = directory.join("a-very-long-file-name-for-auto-fit.txt");
    let second = directory.join("second.txt");
    fs::write(&first, "first preview").unwrap();
    fs::write(&second, "second preview").unwrap();
    let entries = vec![
        absolute_entry(first.clone()),
        absolute_entry(second.clone()),
    ];
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    view.update(window, |view, cx| {
        view.browser.set_view_mode(ViewMode::Column);
        view.settings.view.show_preview_panel = true;
        view.browser.replace_entries(entries.clone());
        view.column_view.columns = ColumnState::new(&directory);
        assert!(view.column_view.columns.apply_listed(&directory, entries));
        view.browser.select(first.clone());
        view.set_column_selection(first.clone());
        view.sync_pinned_preview(cx);
        view.auto_fit_column_view_width(directory.clone(), cx);
    });
    window.simulate_resize(gpui::size(px(1100.0), px(720.0)));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if window.debug_bounds("column-preview").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    assert!(window.debug_bounds("column-preview").is_some());
    assert!(window.debug_bounds("preview-panel").is_none());
    window.simulate_resize(gpui::size(px(800.0), px(720.0)));
    window.run_until_parked();
    let strip = view.update(window, |view, _| view.column_view.strip_scroll.clone());
    let initial_max_offset = strip.max_offset().x;
    assert!(initial_max_offset > px(0.0));
    view.update(window, |view, cx| {
        let offset = view.column_view.strip_scroll.offset();
        view.column_view
            .strip_scroll
            .set_offset(gpui::point(-initial_max_offset, offset.y));
        cx.notify();
    });
    window.run_until_parked();

    let resizer = window.debug_bounds("preview-panel-resizer").unwrap();
    let start = resizer.center();
    let end = gpui::point(start.x - px(100.0), start.y);
    window.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(end, Some(MouseButton::Left), gpui::Modifiers::default());
    window.simulate_mouse_up(end, MouseButton::Left, gpui::Modifiers::default());
    window.run_until_parked();

    view.update(window, |view, _| {
        assert_eq!(view.layout.preview_panel_width, 460.0);
    });
    let final_max_offset = strip.max_offset().x;
    assert!(final_max_offset > initial_max_offset);
    assert_eq!(strip.offset().x, -final_max_offset);
    assert_eq!(
        window.debug_bounds("column-preview").unwrap().right(),
        strip.bounds().right()
    );
    view.update(window, |view, cx| {
        assert!(
            view.browser
                .column_view_width(&directory)
                .is_some_and(|width| f32::from(width) > DEFAULT_COLUMN_VIEW_WIDTH)
        );
        assert_eq!(view.preview.state.path(), Some(first.as_path()));
        view.column_right(cx);
        assert_eq!(view.preview.state.path(), Some(first.as_path()));
        assert_eq!(view.browser.path(), directory.as_path());
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn native_photo_metadata_renders_with_private_gps_disclosure(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let photo = directory.join("photo.jpg");
    fs::write(&photo, [0xff, 0xd8, 0xff, 0xd9]).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    let metadata = ImageMetadata {
        camera: Some("Canon EOS R5".to_string()),
        taken_at: Some("2024:03:15 14:30:00".to_string()),
        width: Some(4032),
        height: Some(3024),
        caption: Some("Harbor at dusk".to_string()),
        keywords: vec!["ocean".to_string(), "travel".to_string()],
        gps: Some(explorie_native_services::ImageGps {
            latitude: 37.5,
            longitude: -122.25,
        }),
    };

    view.update(cx, |view, cx| {
        view.browser
            .replace_entries(vec![absolute_entry(photo.clone())]);
        view.browser.select(photo.clone());
        view.preview.state = PreviewState::Ready {
            path: photo.clone(),
            content: PreviewContent::Archive,
        };
        view.preview.tab = PreviewTab::Metadata;
        view.preview.photo_metadata = PhotoMetadataState::Ready {
            path: photo.clone(),
            metadata: metadata.clone(),
        };
        assert!(!view.preview.photo_gps_revealed);
        assert!(
            photo_metadata_rows(&metadata, false)
                .iter()
                .all(|(label, _)| !matches!(*label, "Latitude" | "Longitude"))
        );
        cx.notify();
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| {
        view.toggle_photo_gps(cx);
        assert!(view.preview.photo_gps_revealed);
        let PhotoMetadataState::Ready { metadata, .. } = &view.preview.photo_metadata else {
            panic!("photo metadata should remain ready");
        };
        assert!(
            photo_metadata_rows(metadata, true)
                .iter()
                .any(|(label, value)| *label == "Latitude" && value == "37.500000")
        );
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| {
        let second = directory.join("second.jpg");
        fs::write(&second, [0xff, 0xd8, 0xff, 0xd9]).unwrap();
        view.browser
            .replace_entries(vec![absolute_entry(second.clone())]);
        view.browser.select(second.clone());
        view.start_preview(second, cx);
        assert!(!view.preview.photo_gps_revealed);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            !matches!(
                view.preview.photo_metadata,
                PhotoMetadataState::Loading { .. }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    remove_fixture(&directory);
}

#[gpui::test]
fn native_finder_tags_load_render_add_remove_and_retain_failed_edits(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let file = directory.join("tagged.txt");
    fs::write(&file, "local Finder tag fixture").unwrap();
    let backend = FakeFinderTagsBackend::default();
    backend.state.lock().unwrap().tags = vec!["Important\n6".to_string(), "Plain".to_string()];
    let services = NativeServices::with_finder_tags_backend(
        ResourcePaths::test(&directory),
        Arc::new(backend.clone()),
    );
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });

    view.update(window, |view, cx| {
        view.browser
            .replace_entries(vec![absolute_entry(file.clone())]);
        view.browser.select(file.clone());
        view.settings.view.show_preview_panel = true;
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            !view.preview.finder_tags.loading && view.preview.finder_tags.tags.len() == 2
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, cx| {
        assert_eq!(
            view.preview.finder_tags.path.as_deref(),
            Some(file.as_path())
        );
        assert_eq!(view.preview.finder_tags.tags[0].name, "Important");
        assert_eq!(view.preview.finder_tags.tags[0].color_index, 6);
        view.set_preview_tab(PreviewTab::Metadata, cx);
    });
    window.simulate_resize(gpui::size(px(1200.0), px(720.0)));
    window.run_until_parked();
    assert!(
        window.debug_bounds("finder-tags").is_some(),
        "Finder tags should render inside metadata (panel: {:?}, metadata: {:?})",
        window.debug_bounds("preview-panel"),
        window.debug_bounds("preview-metadata")
    );
    assert!(window.debug_bounds("finder-tag-0").is_some());
    // The metadata scrolls within the whole inspector instead of a short
    // fixed-height box that clips the tag editor.
    let panel = window.debug_bounds("preview-panel").unwrap();
    let metadata = window.debug_bounds("preview-metadata").unwrap();
    assert!(
        metadata.bottom() >= panel.bottom() - px(2.0),
        "metadata {metadata:?} should reach the bottom of the inspector {panel:?}"
    );

    assert!(window.debug_bounds("add-finder-tag").is_some());
    view.update(window, |view, cx| view.begin_add_finder_tag(cx));
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    assert!(window.debug_bounds("finder-tag-editor").is_some());
    window.simulate_keystrokes("r e v i e w");
    view.update(window, |view, cx| {
        for _ in 0..4 {
            view.cycle_finder_tag_color(1, cx);
        }
    });
    window.simulate_keystrokes("enter");
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            !view.preview.finder_tags.saving && view.preview.finder_tags.tags.len() == 3
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        assert!(view.preview.finder_tags.editor.is_none());
        assert_eq!(view.preview.finder_tags.tags[2].raw, "review\n4");
        assert_eq!(view.status_message.as_deref(), Some("Finder tags updated"));
    });
    assert_eq!(
        backend.state.lock().unwrap().tags,
        vec![
            "Important\n6".to_string(),
            "Plain".to_string(),
            "review\n4".to_string()
        ]
    );

    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    assert!(window.debug_bounds("remove-finder-tag-0").is_some());
    view.update(window, |view, cx| {
        view.remove_finder_tag("Important\n6", cx)
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            !view.preview.finder_tags.saving && view.preview.finder_tags.tags.len() == 2
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        backend.state.lock().unwrap().tags,
        vec!["Plain".to_string(), "review\n4".to_string()]
    );

    backend.state.lock().unwrap().fail_next_set = true;
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    assert!(window.debug_bounds("add-finder-tag").is_some());
    view.update(window, |view, cx| view.begin_add_finder_tag(cx));
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    window.simulate_keystrokes("d e n i e d enter");
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            !view.preview.finder_tags.saving && view.preview.finder_tags.error.is_some()
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        assert!(view.preview.finder_tags.editor.is_some());
        assert!(
            view.preview
                .finder_tags
                .error
                .as_deref()
                .is_some_and(|error| error.contains("fake Finder tag write denied"))
        );
    });
    assert_eq!(backend.state.lock().unwrap().set_calls, 3);
    assert_eq!(
        backend.state.lock().unwrap().tags,
        vec!["Plain".to_string(), "review\n4".to_string()]
    );
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    assert!(window.debug_bounds("finder-tag-editor").is_some());

    remove_fixture(&directory);
}

#[gpui::test]
fn rendered_metadata_actions_dispatch_native_calls_and_retain_denied_status(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let file = directory.join("platform-actions.txt");
    fs::write(&file, "native platform action fixture").unwrap();
    let backend = FakePlatformActionsBackend::default();
    let services = NativeServices::with_platform_actions_backend(
        ResourcePaths::test(&directory),
        Arc::new(backend.clone()),
    );
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });

    view.update(window, |view, cx| {
        view.browser
            .replace_entries(vec![metadata_entry(file.clone())]);
        view.browser.select(file.clone());
        view.settings.view.show_preview_panel = true;
        view.preview_selected(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            view.preview.state.path() == Some(file.as_path())
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, cx| {
        view.set_preview_tab(PreviewTab::Metadata, cx)
    });
    window.simulate_resize(gpui::size(px(1200.0), px(720.0)));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if window.debug_bounds("preview-metadata").is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(window.debug_bounds("preview-metadata").is_some());

    for (selector, expected_count) in [("metadata-open", 1), ("metadata-reveal", 2)] {
        let point = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should render"))
            .center();
        window.simulate_click(point, gpui::Modifiers::default());
        let poll_deadline = Instant::now() + POLL_TIMEOUT;
        while Instant::now() < poll_deadline {
            window.run_until_parked();
            if backend.state.lock().unwrap().actions.len() >= expected_count {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(windows)]
    {
        let point = window
            .debug_bounds("metadata-open-with")
            .expect("Open with should render on Windows")
            .center();
        window.simulate_click(point, gpui::Modifiers::default());
    }
    let expected_successes = if cfg!(windows) { 3 } else { 2 };
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if backend.state.lock().unwrap().actions.len() >= expected_successes {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let expected_third = if cfg!(windows) {
        Some(RecordedPlatformAction::OpenWith(
            file.clone(),
            String::new(),
        ))
    } else {
        None
    };
    let actions = backend.state.lock().unwrap().actions.clone();
    assert_eq!(actions[0], RecordedPlatformAction::Open(file.clone()));
    assert_eq!(actions[1], RecordedPlatformAction::Reveal(file.clone()));
    if let Some(expected) = expected_third {
        assert_eq!(actions[2], expected);
    }
    let native_action_count = actions.len();
    drop(actions);

    let quick_look = window
        .debug_bounds("metadata-quick-look")
        .expect("Explorie Quick Look should render on every platform")
        .center();
    window.simulate_click(quick_look, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, cx| {
        assert!(view.quick_look.open);
        assert_eq!(
            backend.state.lock().unwrap().actions.len(),
            native_action_count
        );
        view.settings.view.show_preview_panel = true;
        view.close_quick_look(cx);
    });

    view.update(window, |view, _| {
        view.settings.behavior.enable_error_reporting = true;
    });
    backend.state.lock().unwrap().fail_next = Some("reveal");
    let reveal = window
        .debug_bounds("metadata-reveal")
        .expect("Reveal should remain rendered")
        .center();
    window.simulate_click(reveal, gpui::Modifiers::default());
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("fake reveal denied"))
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("Unable to reveal")
                    && message.contains("fake reveal denied"))
        );
    });
    assert_eq!(
        backend.state.lock().unwrap().actions.len(),
        expected_successes,
        "denied actions must not be recorded as successful side effects"
    );

    view.update(window, |view, cx| {
        assert_eq!(view.error_reports.len(), 1);
        view.open_control_surface(ControlSurface::Diagnostics, cx);
    });
    window.run_until_parked();
    assert!(window.debug_bounds("error-report-0").is_some());
    assert!(window.debug_bounds("copy-error-reports").is_some());
    assert!(window.debug_bounds("clear-error-reports").is_some());

    let copy = window.debug_bounds("copy-error-reports").unwrap().center();
    window.simulate_click(copy, gpui::Modifiers::default());
    let error_json = window
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("error-report clipboard text");
    assert!(error_json.contains("Reveal failed"));
    assert!(error_json.contains("fake reveal denied"));
    assert!(!error_json.contains(&directory.display().to_string()));

    let clear = window.debug_bounds("clear-error-reports").unwrap().center();
    window.simulate_click(clear, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| assert_eq!(view.error_reports.len(), 0));
    assert!(window.debug_bounds("error-reports-empty").is_some());

    remove_fixture(&directory);
}

#[gpui::test]
fn quick_look_decodes_photoshop_documents_to_images(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source = directory.join("design.psd");
    fs::write(&source, minimal_psd(320, 180, [40, 120, 220, 255])).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let mut view = DirectoryWindow::new(directory.clone(), services, cx);
        view.browser
            .replace_entries(vec![metadata_entry(source.clone())]);
        view.browser.select(source.clone());
        view.listing.state = ListingState::Ready;
        view.open_quick_look(source.clone(), vec![source.clone()], cx);
        window.focus(&view.focus_handle, cx);
        view
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            matches!(view.preview.state, PreviewState::Ready { .. })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    view.update(window, |view, _| match &view.preview.state {
        PreviewState::Ready {
            path,
            content: PreviewContent::Image(preview),
        } => {
            assert_eq!(path, &source);
            assert_eq!(
                preview.extension().and_then(|value| value.to_str()),
                Some("png")
            );
            assert!(preview.is_file());
        }
        state => panic!("PSD Quick Look did not produce an image: {state:?}"),
    });
    remove_fixture(&directory);
}

#[cfg(feature = "preview-3d")]
#[gpui::test]
fn quick_look_renders_and_orbits_models_with_a_cached_grid_thumbnail(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source = directory.join("triangle.obj");
    fs::write(&source, "v -1 -1 0\nv 1 -1 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let thumbnail = services
        .previews
        .thumbnail(source.clone(), 256)
        .wait()
        .unwrap()
        .expect("OBJ should produce a cached thumbnail");
    assert!(thumbnail.is_file());

    let (view, window) = cx.add_window_view(|window, cx| {
        let mut view = DirectoryWindow::new(directory.clone(), services, cx);
        view.browser
            .replace_entries(vec![metadata_entry(source.clone())]);
        view.browser.select(source.clone());
        view.listing.state = ListingState::Ready;
        view.open_quick_look(source.clone(), vec![source.clone()], cx);
        window.focus(&view.focus_handle, cx);
        view
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            matches!(
                view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Model,
                    ..
                }
            )
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let first_frame = view.update(window, |view, cx| {
        assert!(
            matches!(
                view.preview.state,
                PreviewState::Ready {
                    content: PreviewContent::Model,
                    ..
                }
            ),
            "OBJ Quick Look did not produce a model preview"
        );
        let model = view.media.read(cx).model.clone().expect("model preview");
        assert_eq!(model.triangle_count, 1);
        let frame = Arc::clone(&model.frame.rgba);
        view.media.update(cx, |media, cx| {
            media.adjust_model_camera(0.4, 0.0, 1.0, 0.0, 0.0, cx)
        });
        frame
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, cx| {
            view.media.read(cx).model_task.is_none()
                && view.media.read(cx).model_camera == view.media.read(cx).model_rendered_camera
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, cx| {
        assert!(matches!(
            view.preview.state,
            PreviewState::Ready {
                content: PreviewContent::Model,
                ..
            }
        ));
        let model = view
            .media
            .read(cx)
            .model
            .clone()
            .expect("rotated model preview was not retained");
        assert_ne!(first_frame, model.frame.rgba);
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn pinned_inspector_stays_visible_summarizes_multi_selection_and_persists_width(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let resources = ResourcePaths::test(&directory);
    let first = directory.join("first.txt");
    let second = directory.join("second.txt");
    fs::write(&first, "first").unwrap();
    fs::write(&second, "second").unwrap();
    let services = NativeServices::new(resources.clone());
    let (view, window) = cx
        .add_window_view(|_, cx| DirectoryWindow::restore(directory.clone(), false, services, cx));
    view.update(window, |view, cx| {
        view.browser.replace_entries(vec![
            absolute_entry(first.clone()),
            absolute_entry(second.clone()),
        ]);
        view.settings.appearance.ui_scale = 0.9;
        view.settings.view.show_preview_panel = true;
        view.sync_pinned_preview(cx);
    });
    window.simulate_resize(gpui::size(px(1_200.0), px(720.0)));
    window.run_until_parked();

    assert!(window.debug_bounds("preview-panel").is_some());
    assert!(window.debug_bounds("preview-summary-empty").is_some());
    let initial_width = f32::from(window.debug_bounds("preview-panel").unwrap().size.width);
    assert_eq!(initial_width, 324.0);

    view.update(window, |view, cx| {
        view.browser.select(first.clone());
        view.browser.toggle_selection(second.clone());
        view.sync_pinned_preview(cx);
    });
    window.run_until_parked();
    assert!(window.debug_bounds("preview-summary-multiple").is_some());

    let resizer = window.debug_bounds("preview-panel-resizer").unwrap();
    let start = resizer.center();
    let end = gpui::point(start.x - px(54.0), start.y);
    window.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(end, Some(MouseButton::Left), gpui::Modifiers::default());
    window.run_until_parked();
    assert_eq!(
        window
            .debug_bounds("preview-panel-resizer")
            .unwrap()
            .center()
            .x,
        end.x
    );
    window.simulate_mouse_up(end, MouseButton::Left, gpui::Modifiers::default());
    window.run_until_parked();
    assert_eq!(
        f32::from(window.debug_bounds("preview-panel").unwrap().size.width),
        378.0
    );
    window.simulate_keystrokes("left");
    window.run_until_parked();
    assert_eq!(
        f32::from(window.debug_bounds("preview-panel").unwrap().size.width),
        387.0
    );
    view.update(window, |view, _| {
        view.settings_store.as_ref().unwrap().flush();
    });

    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(resources.config_dir.join("settings-v1.json")).unwrap())
            .unwrap();
    assert_eq!(saved["view"]["previewPanelWidth"], 430.0);

    let restart_services = NativeServices::new(resources);
    let (restarted, restarted_window) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore(directory.clone(), false, restart_services, cx)
    });
    restarted_window.simulate_resize(gpui::size(px(1_200.0), px(720.0)));
    restarted_window.run_until_parked();
    restarted.update(restarted_window, |view, _| {
        assert_eq!(view.settings.view.preview_panel_width, 430.0);
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn restored_single_selection_starts_the_pinned_preview_after_listing(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let file = directory.join("restored.txt");
    fs::write(&file, "restored preview").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.browser.restore_folder_view_states(HashMap::from([(
            directory.clone(),
            crate::browser::FolderViewState {
                view_mode: ViewMode::List,
                sort_key: SortKey::Name,
                sort_direction: SortDirection::Ascending,
                selected: vec![file.clone()],
                scroll_index: 0,
                grid_min_width: 140,
                show_preview_panel: true,
                column_widths: HashMap::new(),
            },
        )]));
        view.settings.view.show_preview_panel = true;
        view.apply_event(
            DirectoryEvent::Listed {
                generation: view.listing.generation,
                request: ListRequest {
                    path: directory.clone(),
                    calc_dir_size: false,
                },
                entries: vec![absolute_entry(file.clone())],
                warning: None,
            },
            cx,
        );
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(view.preview.state, PreviewState::Ready { .. })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, _| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready { path, .. } if path == &file
        ));
    });
    cx.simulate_resize(gpui::size(px(1_180.0), px(760.0)));
    cx.run_until_parked();
    assert!(
        f32::from(cx.debug_bounds("text-preview-code").unwrap().size.height) > 40.0,
        "pinned text preview content should receive visible height"
    );

    remove_fixture(&directory);
}

#[gpui::test]
fn pinned_preview_follows_single_selection_and_closes_for_multi_selection(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let first = directory.join("first.txt");
    let second = directory.join("second.txt");
    fs::write(&first, "first").unwrap();
    fs::write(&second, "second").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![
            fixture_entry(first.to_string_lossy().as_ref()),
            fixture_entry(second.to_string_lossy().as_ref()),
        ]);
        view.browser.select(first.clone());
        view.toggle_preview_panel(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            matches!(view.preview.state, PreviewState::Ready { .. })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        assert!(matches!(
            &view.preview.state,
            PreviewState::Ready { path, .. } if path == &first
        ));
        view.browser.select_all();
        view.sync_pinned_preview(cx);
        assert!(matches!(view.preview.state, PreviewState::Closed));
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn hidden_preview_panel_stays_hidden_when_preview_content_is_loaded(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let file = directory.join("preview.txt");
    fs::write(&file, "preview content").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    view.update(window, |view, cx| {
        view.browser
            .replace_entries(vec![absolute_entry(file.clone())]);
        view.browser.select(file.clone());
        view.settings.view.show_preview_panel = false;
        view.start_preview(file.clone(), cx);
    });
    window.simulate_resize(gpui::size(px(1_000.0), px(700.0)));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            matches!(view.preview.state, PreviewState::Ready { .. })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    assert!(window.debug_bounds("preview-panel").is_none());
    view.update(window, |view, cx| view.set_view_mode(ViewMode::Column, cx));
    window.run_until_parked();
    assert!(window.debug_bounds("preview-panel").is_none());

    remove_fixture(&directory);
}
