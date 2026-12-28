use anyhow::{Context, Result};
use futures_util::StreamExt;
use slint::{ComponentHandle, SharedString, Weak};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::horizon::api::query_prepare_api;
use crate::horizon::archive::extract_tar_gz_safe;
use crate::horizon::launch::{launch_horizon, LaunchRequest};
use crate::horizon::prepare::{check_prepared, run_prepare};
use crate::horizon::release_manager::{
    fetch_releases, pick_linux_release, verify_release_layout, verify_sha256sums,
    LINUX_ARCHIVE_NAME,
};
use crate::minecraft::assets::parse_asset_index;
use crate::minecraft::downloader::{
    recommended_concurrency, ParallelDownloader, VerificationCache,
};
use crate::minecraft::libraries::select_linux_x86_64_libraries;
use crate::minecraft::manifest::{fetch_version_manifest, find_version};
use crate::minecraft::version::VersionDetails;
use crate::settings::config::AppConfig;
use crate::settings::localization::Localizer;
use crate::settings::themes::ThemePalette;
use crate::system::dependencies::{check_all_dependencies, DependencyCheck};
use crate::system::directories::HorizonDirs;
use crate::system::java::find_java_25;

slint::include_modules!();

pub struct AppState {
    pub config: AppConfig,
    pub dirs: HorizonDirs,
    pub localizer: Localizer,
    pub logs: Vec<String>,
    pub deps: Vec<DependencyCheck>,
    pub distro: String,
    pub cancel: Arc<AtomicBool>,
    pub busy: Arc<AtomicBool>,
}

fn push_log(logs: &mut Vec<String>, msg: impl Into<String>) -> String {
    logs.push(msg.into());
    if logs.len() > 30 {
        let drop_count = logs.len() - 30;
        logs.drain(0..drop_count);
    }
    logs.join("\n")
}

fn format_eta(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

fn resolve_concurrency(configured: usize) -> usize {
    if configured == 0 {
        recommended_concurrency()
    } else {
        configured.clamp(2, 24)
    }
}

fn sync_config_to_ui(win: &MainWindow, cfg: &AppConfig) {
    win.set_active_nickname(cfg.active_profile_name.clone().into());
    win.set_nickname_draft(cfg.active_profile_name.clone().into());
    win.set_game_dir(cfg.game.game_dir.display().to_string().into());
    win.set_download_dir(cfg.launcher.download_dir.display().to_string().into());
    win.set_current_lang(cfg.launcher.language.clone().into());
    win.set_current_theme(cfg.launcher.theme_mode.clone().into());
    win.set_current_accent(cfg.launcher.accent_color.clone().into());
    win.set_concurrency_setting(cfg.launcher.download_concurrency as i32);
    win.set_effective_concurrency(resolve_concurrency(cfg.launcher.download_concurrency) as i32);
    win.set_use_wayland(cfg.game.use_wayland);
    win.set_fullscreen(cfg.game.fullscreen);
    win.set_resolution_label(
        format!("{}x{}", cfg.game.resolution_width, cfg.game.resolution_height).into(),
    );
    if let Some(ref tag) = cfg.active_release_tag {
        win.set_client_version(tag.clone().into());
        win.set_installed_tag(tag.clone().into());
    } else {
        let not_inst = if cfg.launcher.language.starts_with("ru") {
            "Не установлен"
        } else {
            "Not installed"
        };
        win.set_client_version(not_inst.into());
        win.set_installed_tag("—".into());
    }
}

struct BusyGuard {
    flag: Arc<AtomicBool>,
    weak: Weak<MainWindow>,
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
        let _ = self.weak.upgrade_in_event_loop(|win| {
            win.set_is_busy(false);
        });
    }
}

fn ui_error(weak: &Weak<MainWindow>, msg: String) {
    let _ = weak.upgrade_in_event_loop(move |win| {
        win.set_is_busy(false);
        win.set_error_text(msg.clone().into());
        win.set_status_text(msg.into());
    });
}

fn ui_notice(weak: &Weak<MainWindow>, msg: String) {
    let _ = weak.upgrade_in_event_loop(move |win| {
        win.set_error_text("".into());
        win.set_notice_text(msg.into());
    });
}

async fn append_log(state: &Arc<Mutex<AppState>>, weak: &Weak<MainWindow>, line: String) {
    tracing::info!("{line}");
    let combined = {
        let mut g = state.lock().await;
        push_log(&mut g.logs, line)
    };
    let _ = weak.upgrade_in_event_loop(move |win| {
        win.set_log_text(combined.into());
    });
}

async fn download_stream(
    client: &reqwest::Client,
    url: &str,
    dest: &PathBuf,
    expected_size: u64,
    cancel: &AtomicBool,
    weak: &Weak<MainWindow>,
    stage_label: &str,
    file_label: &str,
) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).await?;
    }
    let part = dest.with_extension("part");
    let resp = client
        .get(url)
        .header("User-Agent", "HorizonLauncher/2.0 (Linux x86_64)")
        .send()
        .await
        .with_context(|| format!("GET {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error for {url}"))?;

    let total = resp.content_length().unwrap_or(expected_size);
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&part)
        .await?;

    let mut stream = resp.bytes_stream();
    let mut done: u64 = 0;
    let started = Instant::now();
    let mut last_ui = Instant::now();

    while let Some(chunk) = stream.next().await {
        if cancel.load(Ordering::SeqCst) {
            file.flush().await?;
            anyhow::bail!("Download cancelled by user");
        }
        let bytes = chunk?;
        file.write_all(&bytes).await?;
        done += bytes.len() as u64;

        if last_ui.elapsed().as_millis() >= 120 || (total > 0 && done >= total) {
            last_ui = Instant::now();
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let bps = done as f64 / elapsed;
            let mbps = bps / (1024.0 * 1024.0);
            let pct = if total > 0 {
                (done as f32 / total as f32) * 16.0
            } else {
                0.0
            };
            let eta_str = if total > done && bps > 1.0 {
                format_eta(((total - done) as f64 / bps) as u64)
            } else {
                "—".into()
            };
            let label = stage_label.to_string();
            let file_ui = file_label.to_string();
            let speed_line = format!("{mbps:.2} MB/s  ·  ETA {eta_str}");
            let bytes_line = format!("{} / {}", format_bytes(done), format_bytes(total));
            let _ = weak.upgrade_in_event_loop(move |win| {
                win.set_progress_percent(pct.clamp(0.0, 16.0));
                win.set_status_text(label.into());
                win.set_current_file(file_ui.into());
                win.set_bytes_progress(bytes_line.into());
                win.set_download_speed(speed_line.into());
            });
        }
    }
    file.flush().await?;
    Ok(())
}

pub async fn run() -> Result<()> {
    let dirs = HorizonDirs::discover();
    dirs.ensure_all()?;

    if let Err(err) = crate::system::desktop::ensure_desktop_entry() {
        tracing::warn!(error = %err, "Failed to register .desktop entry");
    }

    let config = AppConfig::load_or_default()?;
    let localizer = Localizer::new(&config.launcher.language)?;
    let deps = check_all_dependencies();
    let distro = config.distro.clone();

    let state = Arc::new(Mutex::new(AppState {
        config: config.clone(),
        dirs,
        localizer: localizer.clone(),
        logs: vec!["Horizon Launcher ready.".into()],
        deps: deps.clone(),
        distro: distro.clone(),
        cancel: Arc::new(AtomicBool::new(false)),
        busy: Arc::new(AtomicBool::new(false)),
    }));

    let window = MainWindow::new()?;
    let palette = ThemePalette::from_config(&config.launcher);
    crate::ui::apply_theme(&window, &palette);
    crate::ui::apply_strings(&window, &localizer);
    crate::ui::apply_dependencies(&window, &deps, &distro, &localizer.language);
    sync_config_to_ui(&window, &config);
    window.set_log_text("Horizon Launcher ready.".into());

    // Initial check of active release readiness
    if let Some(ref tag) = config.active_release_tag {
        let g = state.lock().await;
        let rel_dir = g.dirs.release_dir(tag);
        let prep_dir = g.dirs.prepared_dir(tag);
        if verify_release_layout(&rel_dir).is_ok()
            && check_prepared(&rel_dir.join("horizon-prepare"), &prep_dir)
                .await
                .unwrap_or(1)
                == 0
        {
            window.set_is_installed(true);
            crate::ui::apply_strings(&window, &localizer);
        }
    }

    // Re-check system dependencies
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_check_deps(move || {
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let deps = check_all_dependencies();
                let (distro, lang) = {
                    let mut g = st.lock().await;
                    g.deps = deps.clone();
                    (g.distro.clone(), g.localizer.language.clone())
                };
                let ok_count = deps.iter().filter(|d| d.available).count();
                let msg = if lang.starts_with("ru") {
                    format!("Проверка системы: {ok_count}/{} компонентов найдено", deps.len())
                } else {
                    format!("System check: {ok_count}/{} dependencies available", deps.len())
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    crate::ui::apply_dependencies(&win, &deps, &distro, &lang);
                    win.set_notice_text(msg.into());
                });
            });
        });
    }

    // Switch Linux distro instructions
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_select_distro(move |distro_arg| {
            let distro = distro_arg.to_string();
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let (deps, lang) = {
                    let mut g = st.lock().await;
                    g.distro = distro.clone();
                    g.config.distro = distro.clone();
                    let _ = g.config.save();
                    (g.deps.clone(), g.localizer.language.clone())
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    crate::ui::apply_dependencies(&win, &deps, &distro, &lang);
                });
            });
        });
    }

    // Set download concurrency (0 = auto CPU-scaled)
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_set_concurrency(move |val| {
            let raw = val.max(0) as usize;
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let effective = resolve_concurrency(raw);
                let mut g = st.lock().await;
                g.config.launcher.download_concurrency = raw;
                let _ = g.config.save();
                let lang = g.localizer.language.clone();
                drop(g);
                let msg = if lang.starts_with("ru") {
                    format!("Потоков загрузки: {effective}")
                } else {
                    format!("Download concurrency: {effective} threads")
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_concurrency_setting(raw as i32);
                    win.set_effective_concurrency(effective as i32);
                    win.set_notice_text(msg.into());
                });
            });
        });
    }

    // Safely remove installed release & prepared cache (preserves user instances/worlds)
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_confirm_remove_release(move || {
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let (active_tag, rel_dir_opt, prep_dir_opt, lang) = {
                    let mut g = st.lock().await;
                    let tag = g.config.active_release_tag.take();
                    let _ = g.config.save();
                    let (r, p) = match tag.as_ref() {
                        Some(t) => (Some(g.dirs.release_dir(t)), Some(g.dirs.prepared_dir(t))),
                        None => (None, None),
                    };
                    (tag, r, p, g.localizer.language.clone())
                };
                if let Some(rel) = rel_dir_opt {
                    let _ = fs::remove_dir_all(&rel).await;
                }
                if let Some(prep) = prep_dir_opt {
                    let _ = fs::remove_dir_all(&prep).await;
                }
                let msg = if let Some(t) = active_tag {
                    if lang.starts_with("ru") {
                        format!("Релиз {t} удалён. Миры и сохранения не затронуты.")
                    } else {
                        format!("Removed release {t}. Your worlds and saves are preserved.")
                    }
                } else if lang.starts_with("ru") {
                    "Нет установленного релиза для удаления.".to_string()
                } else {
                    "No installed release to remove.".to_string()
                };
                append_log(&st, &weak, msg.clone()).await;
                let not_inst = if lang.starts_with("ru") { "Не установлен" } else { "Not installed" };
                let play_lbl = if lang.starts_with("ru") { "УСТАНОВИТЬ" } else { "INSTALL" };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_confirm_remove_open(false);
                    win.set_is_installed(false);
                    win.set_active_stage(0);
                    win.set_progress_percent(0.0);
                    win.set_client_version(not_inst.into());
                    win.set_installed_tag("—".into());
                    win.set_label_play(play_lbl.into());
                    win.set_current_file("".into());
                    win.set_files_progress("0 / 0".into());
                    win.set_bytes_progress("0 B".into());
                    win.set_notice_text(msg.into());
                });
            });
        });
    }

    // Fetch latest GitHub releases
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_fetch_releases(move || {
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let (api_url, lang) = {
                    let g = st.lock().await;
                    (g.config.repo.horizon_manifest_url.clone(), g.localizer.language.clone())
                };
                let fetching_msg = if lang.starts_with("ru") {
                    "Запрос релизов с GitHub..."
                } else {
                    "Fetching releases from GitHub..."
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_status_text(fetching_msg.into());
                    win.set_error_text("".into());
                });
                let client = reqwest::Client::new();
                match fetch_releases(&client, &api_url).await {
                    Ok(rels) => match pick_linux_release(&rels, true) {
                        Some(sel) => {
                            let tag = sel.tag.clone();
                            let mb = sel.archive.size as f64 / (1024.0 * 1024.0);
                            let msg = if lang.starts_with("ru") {
                                format!("Найден релиз {tag} ({LINUX_ARCHIVE_NAME}, {mb:.1} МБ)")
                            } else {
                                format!("Found release {tag} ({LINUX_ARCHIVE_NAME}, {mb:.1} MB)")
                            };
                            append_log(&st, &weak, msg.clone()).await;
                            let _ = weak.upgrade_in_event_loop(move |win| {
                                win.set_available_tag(tag.into());
                                win.set_status_text(msg.clone().into());
                                win.set_notice_text(msg.into());
                            });
                        }
                        None => {
                            let msg = if lang.starts_with("ru") {
                                "Подходящий архив horizon-linux-x86_64.tar.gz не найден".to_string()
                            } else {
                                "No horizon-linux-x86_64.tar.gz asset found in releases".to_string()
                            };
                            append_log(&st, &weak, msg.clone()).await;
                            ui_error(&weak, msg);
                        }
                    },
                    Err(err) => {
                        let msg = format!("GitHub API error: {err}");
                        append_log(&st, &weak, msg.clone()).await;
                        ui_error(&weak, msg);
                    }
                }
            });
        });
    }

    // Check prepared resources (horizon-prepare --check)
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_check_ready(move || {
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let (active_tag, dirs, lang) = {
                    let g = st.lock().await;
                    (
                        g.config.active_release_tag.clone(),
                        g.dirs.releases.clone(),
                        g.localizer.language.clone(),
                    )
                };
                let Some(tag) = active_tag else {
                    let msg = if lang.starts_with("ru") {
                        "Клиент Horizon ещё не установлен".to_string()
                    } else {
                        "Horizon client is not installed yet".to_string()
                    };
                    ui_error(&weak, msg);
                    return;
                };
                let rel_dir = dirs.join(&tag);
                let prep_dir = {
                    let g = st.lock().await;
                    g.dirs.prepared_dir(&tag)
                };
                if let Err(err) = verify_release_layout(&rel_dir) {
                    let msg = format!("Layout check failed: {err}");
                    append_log(&st, &weak, msg.clone()).await;
                    ui_error(&weak, msg);
                    return;
                }
                match check_prepared(&rel_dir.join("horizon-prepare"), &prep_dir).await {
                    Ok(code) => {
                        let msg = match code {
                            0 => "horizon-prepare --check: exit 0 (ready)".to_string(),
                            1 => "horizon-prepare --check: exit 1 (resources missing)".to_string(),
                            2 => "horizon-prepare --check: exit 2 (invalid CLI args)".to_string(),
                            other => format!("horizon-prepare --check: exit {other}"),
                        };
                        append_log(&st, &weak, msg.clone()).await;
                        let ready = code == 0;
                        let _ = weak.upgrade_in_event_loop(move |win| {
                            win.set_is_installed(ready);
                            win.set_status_text(msg.clone().into());
                            if ready {
                                win.set_notice_text(msg.into());
                                win.set_error_text("".into());
                            } else {
                                win.set_error_text(msg.into());
                            }
                        });
                    }
                    Err(err) => {
                        let msg = format!("Failed to run horizon-prepare --check: {err}");
                        append_log(&st, &weak, msg.clone()).await;
                        ui_error(&weak, msg);
                    }
                }
            });
        });
    }

    // Cancel active download
    {
        let st = Arc::clone(&state);
        let weak = window.as_weak();
        window.on_cancel_install(move || {
            let st = Arc::clone(&st);
            let weak = weak.clone();
            tokio::spawn(async move {
                let g = st.lock().await;
                g.cancel.store(true, Ordering::SeqCst);
                drop(g);
                append_log(&st, &weak, "Cancellation requested; .part files kept for resume.".into()).await;
            });
        });
    }

    // Primary Install / Launch button
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_primary_action(move || {
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let (busy_flag, cancel_flag, cfg, config_dir, dirs_root, downloads_dir, mc_dir, inst_dir, lang) = {
                    let g = st.lock().await;
                    (
                        Arc::clone(&g.busy),
                        Arc::clone(&g.cancel),
                        g.config.clone(),
                        g.dirs.config.clone(),
                        g.dirs.releases.clone(),
                        g.dirs.downloads.clone(),
                        g.dirs.minecraft.clone(),
                        g.dirs.default_instance_dir(),
                        g.localizer.language.clone(),
                    )
                };

                if busy_flag.swap(true, Ordering::SeqCst) {
                    return;
                }
                let _busy_guard = BusyGuard {
                    flag: Arc::clone(&busy_flag),
                    weak: weak.clone(),
                };
                cancel_flag.store(false, Ordering::SeqCst);
                let _ = weak.upgrade_in_event_loop(|win| {
                    win.set_is_busy(true);
                    win.set_error_text("".into());
                    win.set_notice_text("".into());
                    win.set_cache_hits_text("0".into());
                });

                // 1) If installed and ready, launch!
                if let Some(ref tag) = cfg.active_release_tag {
                    let rel_dir = dirs_root.join(tag);
                    let prep_dir = {
                        let g = st.lock().await;
                        g.dirs.prepared_dir(tag)
                    };
                    if verify_release_layout(&rel_dir).is_ok()
                        && check_prepared(&rel_dir.join("horizon-prepare"), &prep_dir)
                            .await
                            .unwrap_or(1)
                            == 0
                    {
                        append_log(&st, &weak, format!("Launching Horizon {tag}...")).await;
                        let req = LaunchRequest {
                            client_bin: rel_dir.join("horizon-client"),
                            prepare_bin: rel_dir.join("horizon-prepare"),
                            prepared_dir: prep_dir,
                            instance_dir: inst_dir,
                            width: cfg.game.resolution_width,
                            height: cfg.game.resolution_height,
                            fullscreen: cfg.game.fullscreen,
                            use_wayland: cfg.game.use_wayland,
                            session: None,
                        };
                        match launch_horizon(req).await {
                            Ok(outcome) => {
                                let msg = if let Some(crash) = outcome.crash_report_path {
                                    format!("Client exited ({}) — crash report: {crash}", outcome.exit_code)
                                } else {
                                    format!("Client exited with code {}", outcome.exit_code)
                                };
                                append_log(&st, &weak, msg.clone()).await;
                                if outcome.exit_code == 0 {
                                    ui_notice(&weak, msg);
                                } else {
                                    ui_error(&weak, msg);
                                }
                            }
                            Err(err) => {
                                let msg = format!("Launch failed: {err}");
                                append_log(&st, &weak, msg.clone()).await;
                                ui_error(&weak, msg);
                            }
                        }
                        return;
                    }
                }

                // 2) Full automated install pipeline with smart cache & pooled parallel downloads
                let concurrency = resolve_concurrency(cfg.launcher.download_concurrency);
                let cache = Arc::new(VerificationCache::load(config_dir.join("verify_cache.json")));
                let downloader = Arc::new(ParallelDownloader::with_options(
                    concurrency,
                    Arc::clone(&cancel_flag),
                    Some(cache),
                ));
                let client = reqwest::Client::builder()
                    .user_agent("HorizonLauncher/2.0 (Linux x86_64)")
                    .build()
                    .unwrap_or_default();

                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_active_stage(1);
                    win.set_effective_concurrency(concurrency as i32);
                });
                append_log(
                    &st,
                    &weak,
                    format!("Step 1/6: Fetching GitHub releases (pool: {concurrency} threads)..."),
                )
                .await;

                let releases = match fetch_releases(&client, &cfg.repo.horizon_manifest_url).await {
                    Ok(r) => r,
                    Err(err) => {
                        let msg = format!("GitHub API failed: {err}");
                        append_log(&st, &weak, msg.clone()).await;
                        ui_error(&weak, msg);
                        return;
                    }
                };

                let Some(selected) = pick_linux_release(&releases, true) else {
                    let msg = "No horizon-linux-x86_64.tar.gz release found on GitHub".to_string();
                    append_log(&st, &weak, msg.clone()).await;
                    ui_error(&weak, msg);
                    return;
                };

                let tag = selected.tag.clone();
                let rel_dir = dirs_root.join(&tag);
                let prep_dir = {
                    let g = st.lock().await;
                    g.dirs.prepared_dir(&tag)
                };
                let archive_path = downloads_dir.join(format!("{tag}-{LINUX_ARCHIVE_NAME}"));

                let tag_ui = tag.clone();
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_available_tag(tag_ui.into());
                });

                if verify_release_layout(&rel_dir).is_err() {
                    append_log(&st, &weak, format!("Step 1/6: Downloading {tag} ({LINUX_ARCHIVE_NAME})...")).await;
                    if let Err(err) = download_stream(
                        &client,
                        &selected.archive.browser_download_url,
                        &archive_path,
                        selected.archive.size,
                        &cancel_flag,
                        &weak,
                        &format!("Downloading {tag}..."),
                        LINUX_ARCHIVE_NAME,
                    )
                    .await
                    {
                        append_log(&st, &weak, format!("Download error: {err}")).await;
                        ui_error(&weak, format!("{err}"));
                        return;
                    }

                    let part = archive_path.with_extension("part");
                    if let Some(ref sums_asset) = selected.sha256sums {
                        append_log(&st, &weak, "Verifying SHA256SUMS...".into()).await;
                        match client.get(&sums_asset.browser_download_url).send().await {
                            Ok(resp) => match resp.text().await {
                                Ok(text) => {
                                    if let Err(err) = verify_sha256sums(&part, &text, LINUX_ARCHIVE_NAME).await {
                                        let _ = fs::remove_file(&part).await;
                                        let msg = format!("Integrity check failed: {err}");
                                        append_log(&st, &weak, msg.clone()).await;
                                        ui_error(&weak, msg);
                                        return;
                                    }
                                    append_log(&st, &weak, "SHA-256 checksum verified.".into()).await;
                                }
                                Err(e) => append_log(&st, &weak, format!("SHA256SUMS read skipped: {e}")).await,
                            },
                            Err(e) => append_log(&st, &weak, format!("SHA256SUMS fetch skipped: {e}")).await,
                        }
                    }
                    if let Err(err) = fs::rename(&part, &archive_path).await {
                        ui_error(&weak, format!("Rename failed: {err}"));
                        return;
                    }

                    append_log(&st, &weak, format!("Extracting to {}...", rel_dir.display())).await;
                    let arch_clone = archive_path.clone();
                    let rel_clone = rel_dir.clone();
                    match tokio::task::spawn_blocking(move || extract_tar_gz_safe(&arch_clone, &rel_clone)).await {
                        Ok(Ok(())) => {}
                        Ok(Err(err)) => {
                            ui_error(&weak, format!("Extraction failed: {err}"));
                            return;
                        }
                        Err(err) => {
                            ui_error(&weak, format!("Extraction task failed: {err}"));
                            return;
                        }
                    }
                    if let Err(err) = verify_release_layout(&rel_dir) {
                        ui_error(&weak, format!("Release layout error: {err}"));
                        return;
                    }
                } else {
                    append_log(&st, &weak, format!("Release {tag} already extracted — skipping download.")).await;
                }

                // Persist installed tag
                {
                    let mut g = st.lock().await;
                    g.config.active_release_tag = Some(tag.clone());
                    let _ = g.config.save();
                }
                let tag_done = tag.clone();
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_client_version(tag_done.clone().into());
                    win.set_installed_tag(tag_done.into());
                    win.set_active_stage(2);
                });

                // Step 2/6: Resolve required Minecraft version from horizon-prepare --launch-api
                let prepare_bin = rel_dir.join("horizon-prepare");
                let mc_ver = match query_prepare_api(&prepare_bin).await {
                    Ok(api) => {
                        let v = api.minecraft.clone();
                        append_log(&st, &weak, format!("Step 2/6: Horizon requires Minecraft {v}")).await;
                        let v_ui = v.clone();
                        let _ = weak.upgrade_in_event_loop(move |win| {
                            win.set_mc_version(v_ui.into());
                        });
                        v
                    }
                    Err(err) => {
                        let msg = format!("Failed to read horizon-prepare --launch-api: {err}");
                        append_log(&st, &weak, msg.clone()).await;
                        ui_error(&weak, msg);
                        return;
                    }
                };

                let manifest = match fetch_version_manifest(&client, &cfg.repo.mojang_manifest_url).await {
                    Ok(m) => m,
                    Err(err) => {
                        let msg = format!("Mojang manifest error: {err}");
                        append_log(&st, &weak, msg.clone()).await;
                        ui_error(&weak, msg);
                        return;
                    }
                };
                let entry = match find_version(&manifest, &mc_ver) {
                    Ok(e) => e,
                    Err(err) => {
                        let msg = format!("{err}");
                        append_log(&st, &weak, msg.clone()).await;
                        ui_error(&weak, msg);
                        return;
                    }
                };

                let version_dir = mc_dir.join("versions").join(&mc_ver);
                let version_json_path = version_dir.join(format!("{mc_ver}.json"));
                let client_jar_path = version_dir.join(format!("{mc_ver}.jar"));
                let server_jar_path = downloads_dir.join("server.jar");

                if let Err(err) = downloader
                    .fetch_verified_file(&entry.url, &version_json_path, &entry.sha1, 3)
                    .await
                {
                    let msg = format!("Version JSON download failed: {err}");
                    append_log(&st, &weak, msg.clone()).await;
                    ui_error(&weak, msg);
                    return;
                }

                let details: VersionDetails = match fs::read_to_string(&version_json_path)
                    .await
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok())
                {
                    Some(d) => d,
                    None => {
                        let msg = "Failed to parse official Minecraft version JSON".to_string();
                        append_log(&st, &weak, msg.clone()).await;
                        ui_error(&weak, msg);
                        return;
                    }
                };

                // Step 3/6: client.jar & server.jar
                append_log(&st, &weak, format!("Step 3/6: Fetching Minecraft {mc_ver} client.jar & server.jar...")).await;
                let _ = weak.upgrade_in_event_loop(|win| {
                    win.set_active_stage(3);
                    win.set_status_text("Downloading client.jar...".into());
                    win.set_current_file("client.jar".into());
                    win.set_progress_percent(19.0);
                });
                if let Err(err) = downloader
                    .fetch_verified_file_sized(
                        &details.downloads.client.url,
                        &client_jar_path,
                        &details.downloads.client.sha1,
                        Some(details.downloads.client.size),
                        3,
                    )
                    .await
                {
                    downloader.flush_cache();
                    let msg = format!("client.jar download failed: {err}");
                    append_log(&st, &weak, msg.clone()).await;
                    ui_error(&weak, msg);
                    return;
                }

                let Some(ref server_dl) = details.downloads.server else {
                    let msg = format!("Mojang manifest for {mc_ver} does not list server.jar");
                    append_log(&st, &weak, msg.clone()).await;
                    ui_error(&weak, msg);
                    return;
                };
                let _ = weak.upgrade_in_event_loop(|win| {
                    win.set_status_text("Downloading server.jar...".into());
                    win.set_current_file("server.jar".into());
                    win.set_progress_percent(26.0);
                });
                if let Err(err) = downloader
                    .fetch_verified_file_sized(&server_dl.url, &server_jar_path, &server_dl.sha1, Some(server_dl.size), 3)
                    .await
                {
                    downloader.flush_cache();
                    let msg = format!("server.jar download failed: {err}");
                    append_log(&st, &weak, msg.clone()).await;
                    ui_error(&weak, msg);
                    return;
                }

                // Step 4/6: Linux x86_64 Maven libraries (parallel + smart cache)
                let libs = select_linux_x86_64_libraries(&details.libraries);
                let lib_total = libs.len().max(1);
                let lib_bytes_est: u64 = libs.iter().map(|l| l.size).sum();
                let dl_start = Instant::now();
                let base_bytes = downloader.bytes_transferred();
                append_log(&st, &weak, format!("Step 4/6: Syncing {lib_total} Linux x86_64 libraries...")).await;
                let _ = weak.upgrade_in_event_loop(|win| {
                    win.set_active_stage(4);
                });

                let mut lib_set = tokio::task::JoinSet::new();
                for lib in libs {
                    let dl = Arc::clone(&downloader);
                    let dest = mc_dir.join("libraries").join(&lib.path);
                    let url = lib.url;
                    let sha1 = lib.sha1;
                    let sz = Some(lib.size);
                    let name = lib.path.clone();
                    lib_set.spawn(async move {
                        dl.fetch_verified_file_sized(&url, &dest, &sha1, sz, 3).await?;
                        Ok::<String, anyhow::Error>(name)
                    });
                }
                let mut lib_done = 0usize;
                let mut last_ui = Instant::now();
                while let Some(res) = lib_set.join_next().await {
                    if cancel_flag.load(Ordering::SeqCst) {
                        lib_set.abort_all();
                        downloader.flush_cache();
                        ui_error(&weak, "Paused — safe to resume later".into());
                        return;
                    }
                    let file_name = match res {
                        Ok(Ok(name)) => {
                            lib_done += 1;
                            name
                        }
                        Ok(Err(err)) => {
                            lib_set.abort_all();
                            downloader.flush_cache();
                            let msg = format!("Library download failed: {err}");
                            append_log(&st, &weak, msg.clone()).await;
                            ui_error(&weak, msg);
                            return;
                        }
                        Err(err) => {
                            lib_set.abort_all();
                            downloader.flush_cache();
                            ui_error(&weak, format!("Library task error: {err}"));
                            return;
                        }
                    };
                    if lib_done == lib_total || last_ui.elapsed().as_millis() >= 140 {
                        last_ui = Instant::now();
                        let pct = 28.0 + (lib_done as f32 / lib_total as f32) * 20.0;
                        let transferred = downloader.bytes_transferred().saturating_sub(base_bytes);
                        let elapsed = dl_start.elapsed().as_secs_f64().max(0.05);
                        let bps = transferred as f64 / elapsed;
                        let mbps = bps / (1024.0 * 1024.0);
                        let remaining = lib_total.saturating_sub(lib_done);
                        let status = format!("Libraries: {lib_done}/{lib_total} ({remaining} left)");
                        let files_line = format!("{lib_done} / {lib_total}");
                        let bytes_line = format!("{} / ~{}", format_bytes(transferred), format_bytes(lib_bytes_est));
                        let hits_line = downloader.cache_hits().to_string();
                        let eta = if lib_done > 0 && remaining > 0 {
                            let avg_sec = elapsed / lib_done as f64;
                            format_eta((avg_sec * remaining as f64) as u64)
                        } else {
                            "—".into()
                        };
                        let speed_line = format!("{mbps:.2} MB/s  ·  ETA {eta}");
                        let _ = weak.upgrade_in_event_loop(move |win| {
                            win.set_progress_percent(pct);
                            win.set_status_text(status.into());
                            win.set_current_file(file_name.into());
                            win.set_files_progress(files_line.into());
                            win.set_bytes_progress(bytes_line.into());
                            win.set_cache_hits_text(hits_line.into());
                            win.set_download_speed(speed_line.into());
                        });
                    }
                }
                downloader.flush_cache();

                // Step 5/6: Asset index & deduplicated game assets/sounds
                let index_path = mc_dir
                    .join("assets")
                    .join("indexes")
                    .join(format!("{}.json", details.asset_index.id));
                if let Err(err) = downloader
                    .fetch_verified_file_sized(
                        &details.asset_index.url,
                        &index_path,
                        &details.asset_index.sha1,
                        Some(details.asset_index.size),
                        3,
                    )
                    .await
                {
                    let msg = format!("Asset index download failed: {err}");
                    append_log(&st, &weak, msg.clone()).await;
                    ui_error(&weak, msg);
                    return;
                }
                let index_text = match fs::read_to_string(&index_path).await {
                    Ok(t) => t,
                    Err(err) => {
                        ui_error(&weak, format!("Read asset index failed: {err}"));
                        return;
                    }
                };
                let asset_index = match parse_asset_index(&index_text) {
                    Ok(a) => a,
                    Err(err) => {
                        ui_error(&weak, format!("Parse asset index failed: {err}"));
                        return;
                    }
                };

                // Deduplicate identical asset hashes so we never fetch/hash duplicates twice
                let mut seen_hashes = HashSet::new();
                let mut unique_assets = Vec::new();
                let mut asset_bytes_est: u64 = 0;
                for (name, obj) in asset_index.objects {
                    if seen_hashes.insert(obj.hash.to_lowercase()) {
                        asset_bytes_est += obj.size;
                        unique_assets.push((name, obj));
                    }
                }
                let assets_total = unique_assets.len().max(1);
                let asset_start = Instant::now();
                let asset_base_bytes = downloader.bytes_transferred();
                append_log(
                    &st,
                    &weak,
                    format!("Step 5/6: Syncing {assets_total} unique game assets & sounds..."),
                )
                .await;
                let _ = weak.upgrade_in_event_loop(|win| {
                    win.set_active_stage(5);
                });

                let assets_root = mc_dir.join("assets");
                let mut asset_set = tokio::task::JoinSet::new();
                for (name, obj) in unique_assets {
                    let dl = Arc::clone(&downloader);
                    let dest = assets_root.join(obj.relative_path());
                    let url = obj.download_url();
                    let sha1 = obj.hash;
                    let sz = Some(obj.size);
                    asset_set.spawn(async move {
                        dl.fetch_verified_file_sized(&url, &dest, &sha1, sz, 3).await?;
                        Ok::<String, anyhow::Error>(name)
                    });
                }
                let mut assets_done = 0usize;
                let mut last_asset_ui = Instant::now();
                while let Some(res) = asset_set.join_next().await {
                    if cancel_flag.load(Ordering::SeqCst) {
                        asset_set.abort_all();
                        downloader.flush_cache();
                        ui_error(&weak, "Paused — safe to resume later".into());
                        return;
                    }
                    let asset_name = match res {
                        Ok(Ok(name)) => {
                            assets_done += 1;
                            name
                        }
                        Ok(Err(err)) => {
                            asset_set.abort_all();
                            downloader.flush_cache();
                            let msg = format!("Asset download failed: {err}");
                            append_log(&st, &weak, msg.clone()).await;
                            ui_error(&weak, msg);
                            return;
                        }
                        Err(err) => {
                            asset_set.abort_all();
                            downloader.flush_cache();
                            ui_error(&weak, format!("Asset task error: {err}"));
                            return;
                        }
                    };
                    if assets_done == assets_total || last_asset_ui.elapsed().as_millis() >= 150 {
                        last_asset_ui = Instant::now();
                        let pct = 48.0 + (assets_done as f32 / assets_total as f32) * 30.0;
                        let transferred = downloader.bytes_transferred().saturating_sub(asset_base_bytes);
                        let elapsed = asset_start.elapsed().as_secs_f64().max(0.05);
                        let bps = transferred as f64 / elapsed;
                        let mbps = bps / (1024.0 * 1024.0);
                        let remaining = assets_total.saturating_sub(assets_done);
                        let status = format!("Assets: {assets_done}/{assets_total} ({remaining} left)");
                        let files_line = format!("{assets_done} / {assets_total}");
                        let bytes_line = format!("{} / ~{}", format_bytes(transferred), format_bytes(asset_bytes_est));
                        let hits_line = downloader.cache_hits().to_string();
                        let eta = if assets_done > 0 && remaining > 0 {
                            let avg_sec = elapsed / assets_done as f64;
                            format_eta((avg_sec * remaining as f64) as u64)
                        } else {
                            "—".into()
                        };
                        let speed_line = format!("{mbps:.2} MB/s  ·  ETA {eta}");
                        let _ = weak.upgrade_in_event_loop(move |win| {
                            win.set_progress_percent(pct);
                            win.set_status_text(status.into());
                            win.set_current_file(asset_name.into());
                            win.set_files_progress(files_line.into());
                            win.set_bytes_progress(bytes_line.into());
                            win.set_cache_hits_text(hits_line.into());
                            win.set_download_speed(speed_line.into());
                        });
                    }
                }
                downloader.flush_cache();

                // Step 6/6: OpenJDK 25 check and horizon-prepare --prepare --complete
                let _ = weak.upgrade_in_event_loop(|win| {
                    win.set_active_stage(6);
                    win.set_current_file("horizon-prepare --prepare --complete".into());
                });
                let Some(java_bin) = find_java_25() else {
                    let msg = if lang.starts_with("ru") {
                        "Все файлы скачаны! Осталось установить OpenJDK 25 — команда есть во вкладке «Система».".to_string()
                    } else {
                        "All files downloaded! Install OpenJDK 25 using the command in the System tab, then click Install.".to_string()
                    };
                    append_log(&st, &weak, msg.clone()).await;
                    ui_error(&weak, msg);
                    return;
                };
                let java_home = java_bin.parent().and_then(|p| p.parent()).map(|d| d.to_path_buf());

                append_log(&st, &weak, "Step 6/6: Running horizon-prepare --prepare --complete...".into()).await;
                let ui_cb = weak.clone();
                let st_cb = Arc::clone(&st);
                let prep_res = run_prepare(
                    &prepare_bin,
                    java_home.as_deref(),
                    &mc_dir,
                    &server_jar_path,
                    &prep_dir,
                    move |ev| {
                        let frac = ev.fraction;
                        let msg = ev.message.clone();
                        let _ = ui_cb.upgrade_in_event_loop(move |win| {
                            if let Some(f) = frac {
                                win.set_progress_percent(78.0 + (f * 22.0) as f32);
                            }
                            if let Some(m) = msg {
                                win.set_status_text(m.into());
                            }
                        });
                        if let Some(m) = ev.message {
                            let st_inner = Arc::clone(&st_cb);
                            let ui_inner = ui_cb.clone();
                            tokio::spawn(async move {
                                append_log(&st_inner, &ui_inner, format!("prepare: {m}")).await;
                            });
                        }
                    },
                )
                .await;

                match prep_res {
                    Ok(()) => {
                        let check_code = check_prepared(&prepare_bin, &prep_dir).await.unwrap_or(1);
                        if check_code == 0 {
                            let hits = downloader.cache_hits();
                            let msg = format!("Horizon {tag} verified (exit 0, {hits} cached hits) — ready to play!");
                            append_log(&st, &weak, msg.clone()).await;
                            let _ = weak.upgrade_in_event_loop(move |win| {
                                win.set_is_installed(true);
                                win.set_progress_percent(100.0);
                                win.set_status_text(msg.clone().into());
                                win.set_notice_text(msg.into());
                                win.set_current_file("Verified (exit 0)".into());
                                win.set_label_play(if lang.starts_with("ru") { "ИГРАТЬ" } else { "PLAY" }.into());
                            });
                        } else {
                            let msg = format!("horizon-prepare --check returned exit code {check_code}");
                            append_log(&st, &weak, msg.clone()).await;
                            ui_error(&weak, msg);
                        }
                    }
                    Err(err) => {
                        let msg = format!("horizon-prepare failed: {err}");
                        append_log(&st, &weak, msg.clone()).await;
                        ui_error(&weak, msg);
                    }
                }
            });
        });
    }

    // Live EN / RU language toggle without restarting
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_switch_language(move |lang| {
            let lang_str = lang.to_string();
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let (loc, deps, distro, cfg) = {
                    let mut g = st.lock().await;
                    if g.localizer.set_language(&lang_str).is_err() {
                        return;
                    }
                    g.config.launcher.language = lang_str.clone();
                    let _ = g.config.save();
                    (
                        g.localizer.clone(),
                        g.deps.clone(),
                        g.distro.clone(),
                        g.config.clone(),
                    )
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_current_lang(lang_str.into());
                    crate::ui::apply_strings(&win, &loc);
                    crate::ui::apply_dependencies(&win, &deps, &distro, &loc.language);
                    sync_config_to_ui(&win, &cfg);
                });
            });
        });
    }

    // Live Theme mode switch (dark / light)
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_set_theme(move |mode| {
            let mode_str = mode.to_string();
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let palette = {
                    let mut g = st.lock().await;
                    g.config.launcher.theme_mode = mode_str.clone();
                    let _ = g.config.save();
                    ThemePalette::from_config(&g.config.launcher)
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_current_theme(mode_str.into());
                    crate::ui::apply_theme(&win, &palette);
                });
            });
        });
    }

    // Live Accent color switch
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_set_accent(move |hex| {
            let hex_str = hex.to_string();
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let palette = {
                    let mut g = st.lock().await;
                    g.config.launcher.accent_color = hex_str.clone();
                    let _ = g.config.save();
                    ThemePalette::from_config(&g.config.launcher)
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_current_accent(hex_str.into());
                    crate::ui::apply_theme(&win, &palette);
                });
            });
        });
    }

    // Save profile nickname
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_save_profile(move |nick| {
            let nick_str = nick.trim().to_string();
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let lang = { st.lock().await.localizer.language.clone() };
                let valid = nick_str.len() >= 3
                    && nick_str.len() <= 16
                    && nick_str.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if !valid {
                    let msg = if lang.starts_with("ru") {
                        "Ник должен быть от 3 до 16 символов (A-Z, 0-9, _)".to_string()
                    } else {
                        "Nickname must be 3–16 characters (A-Z, 0-9, _)".to_string()
                    };
                    ui_error(&weak, msg);
                    return;
                }
                {
                    let mut g = st.lock().await;
                    g.config.active_profile_name = nick_str.clone();
                    let _ = g.config.save();
                }
                let ok_msg = if lang.starts_with("ru") {
                    format!("Профиль сохранён: {nick_str}")
                } else {
                    format!("Profile saved: {nick_str}")
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_active_nickname(nick_str.clone().into());
                    win.set_nickname_draft(nick_str.into());
                    win.set_error_text("".into());
                    win.set_notice_text(ok_msg.into());
                });
            });
        });
    }

    // Toggle Wayland
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_toggle_wayland(move || {
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let val = {
                    let mut g = st.lock().await;
                    g.config.game.use_wayland = !g.config.game.use_wayland;
                    let _ = g.config.save();
                    g.config.game.use_wayland
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_use_wayland(val);
                });
            });
        });
    }

    // Toggle Fullscreen
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_toggle_fullscreen(move || {
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                let val = {
                    let mut g = st.lock().await;
                    g.config.game.fullscreen = !g.config.game.fullscreen;
                    let _ = g.config.save();
                    g.config.game.fullscreen
                };
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_fullscreen(val);
                });
            });
        });
    }

    // Set Resolution preset
    {
        let weak = window.as_weak();
        let st = Arc::clone(&state);
        window.on_set_resolution(move |w, h| {
            let weak = weak.clone();
            let st = Arc::clone(&st);
            tokio::spawn(async move {
                {
                    let mut g = st.lock().await;
                    g.config.game.resolution_width = w as u32;
                    g.config.game.resolution_height = h as u32;
                    let _ = g.config.save();
                }
                let label: SharedString = format!("{w}x{h}").into();
                let _ = weak.upgrade_in_event_loop(move |win| {
                    win.set_resolution_label(label);
                });
            });
        });
    }

    // Open game directory with xdg-open
    {
        let st = Arc::clone(&state);
        let weak = window.as_weak();
        window.on_open_game_dir(move || {
            let st = Arc::clone(&st);
            let weak = weak.clone();
            tokio::spawn(async move {
                let (dir, lang) = {
                    let g = st.lock().await;
                    (g.config.game.game_dir.clone(), g.localizer.language.clone())
                };
                let _ = std::fs::create_dir_all(&dir);
                match std::process::Command::new("xdg-open").arg(&dir).spawn() {
                    Ok(_) => {
                        let msg = if lang.starts_with("ru") {
                            format!("Открыта папка: {}", dir.display())
                        } else {
                            format!("Opened folder: {}", dir.display())
                        };
                        ui_notice(&weak, msg);
                    }
                    Err(err) => {
                        ui_error(&weak, format!("xdg-open failed: {err}"));
                    }
                }
            });
        });
    }

    // Clear banners
    {
        let weak = window.as_weak();
        window.on_clear_banners(move || {
            let _ = weak.upgrade_in_event_loop(|win| {
                win.set_error_text("".into());
                win.set_notice_text("".into());
            });
        });
    }

    window.run()?;
    Ok(())
}
