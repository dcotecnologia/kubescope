//! The `kubescope-next` program: the command line, and the window once it has one.

use std::cell::RefCell;
use std::io::{BufRead, IsTerminal};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

use kubescope_core::about::VERSION;
use kubescope_core::ansi;
use kubescope_core::app;
use kubescope_core::cli::{Dispatch, Environment, run};
use kubescope_core::cli_cluster::{Io, Terminal};
use kubescope_core::client::Clusters;
use kubescope_core::crashreport;
use kubescope_core::i18n::{Languages, builtin_english_name};
use kubescope_core::forwards;
use kubescope_core::forwards_page;
use kubescope_core::list_contexts;
use kubescope_core::list_page;
use kubescope_core::login::{self, LoginAction};
use kubescope_core::overview_page;
use kubescope_core::page_titles;
use kubescope_core::settings::Settings;
use kubescope_core::settings_page;
use kubescope_core::sign_in_page;
use kubescope_core::theme::Themes;
use kubescope_core::updates::Github;
use kubescope_core::window_style;

thread_local! {
    /// The sign-in the Sign in button runs, while the context in use needs one.
    static SIGN_IN: RefCell<Option<LoginAction>> = const { RefCell::new(None) };
}

/// Asks whether a failure of a context is a sign-in that is needed, and with what.
async fn sign_in_needed(clusters: &Clusters, context: &str, message: &str) -> Option<LoginAction> {
    if !login::is_auth_error(message) {
        return None;
    }
    let config = kube::config::Kubeconfig::read().ok()?;
    let (needed, action) =
        login::check_login(clusters, &config, context, &login::run_command).await;
    if needed { action } else { None }
}

/// Shows the Sign in button for an action that is needed, or takes it away.
fn show_sign_in(window: &kubescope_ui::MainWindow, action: Option<LoginAction>) {
    match action {
        Some(action) => {
            sign_in_page::show(window, &action, &|text| text.to_string());
            SIGN_IN.with(|slot| *slot.borrow_mut() = Some(action));
        }
        None => {
            sign_in_page::hide(window);
            SIGN_IN.with(|slot| *slot.borrow_mut() = None);
        }
    }
}

struct Stdin;

impl Terminal for Stdin {
    fn is_terminal(&self) -> bool {
        std::io::stdin().is_terminal()
    }

    fn read_line(&mut self) -> Option<String> {
        let mut line = String::new();
        match std::io::stdin().lock().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim_end_matches(['\r', '\n']).to_string()),
        }
    }
}

/// The folder of the files that ship with the app (themes, languages, icons): the one in
/// `KUBESCOPE_RESOURCES`, else the source tree the program was built from.
fn resources() -> std::path::PathBuf {
    std::env::var_os("KUBESCOPE_RESOURCES").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
        std::path::PathBuf::from,
    )
}

/// Opens the window with the theme of the settings. `KUBESCOPE_PICTURE` names a file to
/// draw the window to instead of running it (the tests and screenshots use it).
fn open_window(io: &mut Io, runtime: &tokio::runtime::Handle) -> ExitCode {
    let settings = Settings::open();
    let mut themes = match Themes::new(&resources().join("themes")) {
        Ok(themes) => themes,
        Err(error) => {
            let _ = writeln!(io.err, "{}: {error}", app::COMMAND);
            return ExitCode::FAILURE;
        }
    };
    let window = kubescope_ui::MainWindow::new();
    apply_look(&window, &mut themes, &settings);
    window.wire_navigation();
    let window = Rc::new(window);
    window.set_picture(
        "topLogo",
        &resources().join("assets/icon.png").to_string_lossy(),
        0,
    );
    // the badge in the footer says it, so the note at the foot of the menu stays hidden
    window.set_visible("sidebarNote", false);
    window.set_visible("sidebarRule", false);
    window.set_sidebar(
        i32::try_from(settings.sidebar_width()).unwrap_or(0),
        settings.sidebar_collapsed(),
        settings.animations(),
    );
    window.set_text("footerVersion", &format!("v{VERSION}"));
    window.set_text("settingsHost/saveButton", "Save");
    let (contexts, current) = list_contexts().unwrap_or_default();
    let mut options = settings_options(&mut themes);
    options.contexts.clone_from(&contexts);
    settings_page::load(window.as_ref(), &settings, &options, &|text| {
        text.to_string()
    });
    let settings = Rc::new(RefCell::new(settings));
    let themes = Rc::new(RefCell::new(themes));
    connect_overview(&window, runtime, &themes, &settings, (contexts, current));
    if let Ok(button) = std::env::var("KUBESCOPE_CLICK") {
        window.click(&button); // the screenshots use it to open a page
    }
    let picture = std::env::var("KUBESCOPE_PICTURE").unwrap_or_default();
    match window.run(&picture) {
        0 => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

/// Dresses the window the way the settings say: the palette, the style sheet and its icons,
/// the frame, the arrows of the menu and the badge of the access.
fn apply_look(window: &kubescope_ui::MainWindow, themes: &mut Themes, settings: &Settings) {
    themes.set_theme(&settings.theme());
    let (roles, disabled) = themes.palette();
    kubescope_ui::apply_palette(&roles, &disabled);
    let theme = themes.active_theme().to_string();
    let icons = |kind: &str, color: &str, name: &str| {
        let path = std::env::temp_dir().join(format!("{}-{theme}-{name}.png", app::COMMAND));
        kubescope_ui::write_icon(kind, color, &path);
        path.to_string_lossy().replace('\\', "/")
    };
    window.set_style(&window_style::stylesheet(
        themes,
        &window.style_template(),
        settings.text_size(),
        &icons,
    ));
    window_style::set_icons(themes, &|button, shape, off, on| {
        window.set_icon(button, shape, off, on)
    });
    window.set_chevron_color(&themes.themed("#6b7380", false));
    window.set_custom_frame(!settings.system_title_bar());
    let (text, tone, unlocked, tip) =
        window_style::access_badge(themes, settings.write_mode(), &|text| text.to_string());
    window.set_access(&text, &tone, unlocked, &tip);
}

/// The lists the combo boxes of the Settings page offer.
fn settings_options(themes: &mut Themes) -> settings_page::Options {
    let pair = |label: &str, value: &str| (label.to_string(), value.to_string());
    let mut languages = vec![pair("Automatic", "auto")];
    languages.extend(Languages::new(&resources().join("languages")).choices(&builtin_english_name));
    settings_page::Options {
        languages,
        themes: themes
            .available_themes()
            .into_iter()
            .map(|theme| (theme.name, theme.id))
            .collect(),
        terminals: vec![pair("Automatic", "")],
        timezones: settings_page::timezone_entries("Local time"),
        contexts: Vec::new(),
    }
}

/// Shows the contexts of the kubeconfig and the overview of the one selected; the overview
/// is asked again when the person picks another context or presses refresh, and the titles
/// follow the page the menu opens.
fn connect_overview(
    window: &Rc<kubescope_ui::MainWindow>,
    runtime: &tokio::runtime::Handle,
    themes: &Rc<RefCell<Themes>>,
    settings: &Rc<RefCell<Settings>>,
    (contexts, current): (Vec<String>, Option<String>),
) {
    kubescope_ui::inbox::install(window);
    let clusters = Arc::new(Clusters::new());
    let list_clusters = Arc::clone(&clusters);
    let shown = overview_page::visible_contexts(&contexts, &settings.borrow().disabled_contexts());
    let wanted = {
        let settings = settings.borrow();
        overview_page::wanted_context(
            settings.remember_last_context(),
            settings.last_context(),
            current,
        )
    };
    let selected =
        overview_page::show_contexts(window.as_ref(), &shown, wanted.as_deref(), &|name| {
            settings.borrow().display_name(name)
        });
    let selected = Rc::new(RefCell::new(selected));
    let contexts = contexts.clone();
    let list_runtime = runtime.clone();
    let details_runtime = runtime.clone();
    let sign_in_runtime = runtime.clone();
    let sign_in_clusters = Arc::clone(&clusters);
    let details_clusters = Arc::clone(&clusters);
    let host_clusters = Arc::clone(&clusters);
    let host_runtime = runtime.clone();
    let runtime = runtime.clone();
    overview_page::reset(window.as_ref());
    let load = {
        let selected = Rc::clone(&selected);
        move |window: &kubescope_ui::MainWindow| {
            let Some(context) = selected.borrow().clone() else {
                return;
            };
            window.set_visible("clusterInfoCard", false);
            window.set_visible("networkingCard", false);
            overview_page::reset(window);
            overview_page::show_loading(window, &|_, text| text.into());
            window.set_busy("overviewRefreshButton", true, false);
            let clusters = Arc::clone(&clusters);
            runtime.spawn(async move {
                // a cluster that never answers must not keep the loading for ever
                let result = match tokio::time::timeout(
                    std::time::Duration::from_secs(45),
                    clusters.cluster_overview(&context),
                )
                .await
                {
                    Ok(result) => result,
                    Err(_) => Err(kubescope_core::ClusterError::Request(
                        "The cluster took too long to answer. Check the connection and refresh."
                            .into(),
                    )),
                };
                let sign_in = match &result {
                    Err(error) => sign_in_needed(&clusters, &context, &error.to_string()).await,
                    Ok(_) => None,
                };
                let reached = result.is_ok();
                kubescope_ui::inbox::post(move |window| match result {
                    Ok(overview) => {
                        show_sign_in(window, None);
                        window.set_busy("overviewRefreshButton", false, true);
                        overview_page::show_overview(window, &overview, &|_, text| text.into());
                    }
                    Err(error) => {
                        show_sign_in(window, sign_in);
                        window.set_busy("overviewRefreshButton", false, false);
                        overview_page::show_overview_error(window, &error.to_string(), &|text| {
                            text.into()
                        });
                    }
                });
                if reached {
                    show_cluster_info(&context).await;
                }
            });
        }
    };
    load(window.as_ref());
    // the list the page shows, when a list is what it shows
    let open_list: Rc<RefCell<Option<(list_page::Source, &'static str)>>> =
        Rc::new(RefCell::new(None));
    let namespace: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let words: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    let load_list = {
        let namespace = Rc::clone(&namespace);
        let words = Rc::clone(&words);
        let selected = Rc::clone(&selected);
        let open_list = Rc::clone(&open_list);
        let runtime = list_runtime;
        move |window: &kubescope_ui::MainWindow| {
            let (Some(context), Some((source, name))) =
                (selected.borrow().clone(), *open_list.borrow())
            else {
                // without a context nothing can load: stop the shimmer instead of leaving it
                if open_list.borrow().is_some() {
                    list_page::show_error(window, "Select a context to load workloads");
                }
                return;
            };
            list_page::show_loading(window, source, &|text| text.into());
            window.set_busy("refreshButton", true, false);
            let clusters = Arc::clone(&list_clusters);
            let chosen = namespace.borrow().clone();
            let typed = words.borrow().clone();
            runtime.spawn(async move {
                // a cluster that never answers must not keep the shimmer for ever
                let rows = match tokio::time::timeout(
                    std::time::Duration::from_secs(45),
                    read_list(&clusters, &context, source, chosen.as_deref()),
                )
                .await
                {
                    Ok(rows) => rows,
                    Err(_) => Err(kubescope_core::ClusterError::Request(
                        "The cluster took too long to answer. Check the connection and refresh."
                            .into(),
                    )),
                };
                let sign_in = match &rows {
                    Err(error) => sign_in_needed(&clusters, &context, &error.to_string()).await,
                    Ok(_) => None,
                };
                kubescope_ui::inbox::post(move |window| match rows {
                    Ok((namespaces, rows, keys)) => {
                        show_sign_in(window, None);
                        window.set_busy("refreshButton", false, true);
                        let mut choices = vec!["All namespaces".to_string()];
                        choices.extend(namespaces);
                        window.set_choices(
                            "namespaceCombo",
                            &choices,
                            chosen.as_deref().unwrap_or("All namespaces"),
                        );
                        list_page::show_rows(window, source, name, &rows, &keys, &typed, &|text| {
                            text.into()
                        });
                    }
                    Err(error) => {
                        show_sign_in(window, sign_in);
                        window.set_busy("refreshButton", false, false);
                        let banner =
                            kubescope_core::banner::banner_text(&error.to_string(), &|text| {
                                text.into()
                            });
                        list_page::show_error(window, &banner);
                    }
                });
            });
        }
    };
    // the extensions that are installed (or linked by `make dev`) add their pages to the menu
    let ext_page: Rc<RefCell<Option<kubescope_sdk::ui::TablePage>>> = Rc::new(RefCell::new(None));
    let host = kubescope_core::host::Shared {
        registry: Arc::new(kubescope_core::host::Registry::default()),
        clusters: host_clusters,
        runtime: host_runtime,
        write_mode: Arc::new(std::sync::atomic::AtomicBool::new(
            settings.borrow().write_mode(),
        )),
        language: Arc::new(std::sync::Mutex::new(settings.borrow().language())),
        current: Arc::new(std::sync::Mutex::new(selected.borrow().clone())),
        data: kubescope_core::paths::config_directory().join("extension-data"),
    };
    let host = Arc::new(host);
    let installed = kubescope_core::store::ExtensionStore::new(
        &kubescope_core::paths::config_directory().join("extensions"),
        None,
        VERSION,
    )
    .installed();
    // the code of an extension must outlive the app's use of it: the loader is never dropped
    let loader = Box::leak(Box::new(kubescope_core::host::start(&host, &installed)));
    // the Extensions section of the Settings: one cell for each, with how it went
    let cells: Vec<(String, String, i32)> = loader
        .loaded()
        .map(|one| {
            let manifest = &one.installed.manifest;
            let state = if one.ok() {
                "Active".to_string()
            } else {
                format!("Not loaded: {}", one.error)
            };
            let origin = if one.installed.dev { " · development" } else { "" };
            (
                format!("{} {}", manifest.name, manifest.version),
                format!("{}\n{state}{origin}", manifest.description),
                2,
            )
        })
        .collect();
    window.set_info_grid("extensionsCardsGrid", &cells);
    let chats = host.registry.chats();
    if let Some(panel) = chats.first() {
        window.add_chat_panel(&panel.title);
    }
    let chat_runtime = host.runtime.clone();
    let ext_pages = host.registry.pages();
    for (index, page) in ext_pages.iter().enumerate() {
        window.add_extension_entry(
            &page.spec.section,
            &page.spec.group,
            &page.spec.title,
            &index.to_string(),
        );
    }
    window.enable_pin_menus();
    let render_pins = {
        let pages = ext_pages.clone();
        let settings = Rc::clone(settings);
        move |window: &kubescope_ui::MainWindow| {
            window.set_pins(&pin_tabs(&settings.borrow().pinned_views(), &pages));
        }
    };
    render_pins(window.as_ref());
    let ext_details_runtime = host.runtime.clone();
    let ext_region: Rc<RefCell<String>> = Rc::new(RefCell::new(String::new()));
    // each page shows only where it makes sense (the AWS ones in a context that uses AWS)
    let show_extension_pages = {
        let pages = ext_pages.clone();
        let runtime = host.runtime.clone();
        move || {
            for (index, page) in pages.iter().enumerate() {
                let visible = page.spec.visible.clone();
                runtime.spawn_blocking(move || {
                    let shown = visible.is_none_or(|check| check());
                    kubescope_ui::inbox::post(move |window| {
                        window.set_extension_visible(&index.to_string(), shown);
                    });
                });
            }
        }
    };
    show_extension_pages();
    let ext_host = Arc::clone(&host);
    let ext_runtime = host.runtime.clone();
    let load_extension = {
        let ext_page = Rc::clone(&ext_page);
        let ext_region = Rc::clone(&ext_region);
        move |window: &kubescope_ui::MainWindow| {
            let Some(page) = ext_page.borrow().clone() else {
                return;
            };
            let columns: Vec<String> = page.columns.clone();
            let region = ext_region.borrow().clone();
            // the buttons and the notes of the lists of the cluster do not belong to this page
            for name in ["podsButton", "logsButton"] {
                window.set_visible(name, false);
            }
            window.set_text("summaryLabel", "");
            window.set_text("statusLabel", "Loading...");
            window.set_text("footerNote", "");
            window.set_headers("workloadTable", &columns);
            window.set_table(
                "workloadTable",
                &[],
                i32::try_from(columns.len()).unwrap_or(1),
                -1,
                i32::MAX,
            );
            window.set_loading("workloadTable", true);
            window.set_busy("refreshButton", true, false);
            ext_runtime.spawn_blocking(move || {
                let rows = (page.load)(&region);
                kubescope_ui::inbox::post(move |window| {
                    window.set_loading("workloadTable", false);
                    match rows {
                        Ok(rows) => {
                            window.set_busy("refreshButton", false, true);
                            let keys: Vec<String> = rows.iter().map(|r| r.key.clone()).collect();
                            let cells: Vec<String> =
                                rows.iter().flat_map(|r| r.cells.clone()).collect();
                            window.set_row_keys(&keys);
                            window.set_table(
                                "workloadTable",
                                &cells,
                                i32::try_from(columns.len()).unwrap_or(1),
                                -1,
                                i32::MAX,
                            );
                            window.set_text("statusLabel", &format!("{} rows", rows.len()));
                        }
                        Err(error) => {
                            window.set_busy("refreshButton", false, false);
                            window.set_text("statusLabel", "");
                            window.set_text("noticeLabel", &error);
                        }
                    }
                });
            });
        }
    };
    set_titles(window.as_ref(), 0, "navOverview");
    let settings = Rc::clone(settings);
    let themes = Rc::clone(themes);
    kubescope_ui::inbox::on_event(move |window, kind, argument| match kind {
        "reset_shortcuts" => {
            settings_page::show_shortcuts(window, &settings_page::default_shortcuts())
        }
        "save" => {
            let result = settings_page::save(window, &mut settings.borrow_mut(), &contexts);
            ext_host.write_mode.store(
                settings.borrow().write_mode(),
                std::sync::atomic::Ordering::SeqCst,
            );
            apply_look(window, &mut themes.borrow_mut(), &settings.borrow());
            // contexts that were switched off leave the box; one that came back returns
            let shown =
                overview_page::visible_contexts(&contexts, &settings.borrow().disabled_contexts());
            let before = selected.borrow().clone();
            let now = before
                .clone()
                .filter(|name| shown.contains(name))
                .or_else(|| shown.first().cloned());
            overview_page::show_contexts(window, &shown, now.as_deref(), &|name| {
                settings.borrow().display_name(name)
            });
            if now != before {
                *selected.borrow_mut() = now;
                load(window);
                load_list(window);
            }
            window.set_text(
                "settingsHost/noticeLabel",
                &match result {
                    Ok(()) => "Saved".to_string(),
                    Err(error) => error.to_string(),
                },
            );
        }
        "sidebar_width" => {
            let mut settings = settings.borrow_mut();
            settings.set_sidebar_width(argument.parse().unwrap_or(0));
            let _ = settings.save();
        }
        "sidebar_collapsed" => {
            let mut settings = settings.borrow_mut();
            settings.set_sidebar_collapsed(argument == "1");
            let _ = settings.save();
        }
        "sign_in" => {
            let Some(action) = SIGN_IN.with(|slot| slot.borrow().clone()) else {
                return;
            };
            window.set_busy("loginButton", true, false);
            let clusters = Arc::clone(&sign_in_clusters);
            sign_in_runtime.spawn(async move {
                let result = login::run_login_here(&clusters, &action).await;
                kubescope_ui::inbox::post(move |window| {
                    window.set_busy("loginButton", false, false);
                    match result {
                        Ok(()) if !action.interactive => {
                            show_sign_in(window, None);
                            // the reload buttons ask for the data again
                            window.click("overviewRefreshButton");
                            window.click("refreshButton");
                        }
                        Ok(()) => {
                            window.set_text(
                                "statusLabel",
                                "Finish in the terminal that opened, then press Refresh.",
                            );
                        }
                        Err(error) => {
                            window.set_text("noticeLabel", &error.to_string());
                        }
                    }
                });
            });
        }
        "context" => {
            show_sign_in(window, None);
            {
                let mut settings = settings.borrow_mut();
                if settings.remember_last_context() {
                    settings.set_last_context(Some(argument));
                    let _ = settings.save();
                }
            }
            *selected.borrow_mut() = Some(argument.to_string());
            *ext_host.current.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some(argument.to_string());
            show_extension_pages();
            load(window);
            load_list(window);
        }
        "refresh" | "retry" if kind == "retry" || argument == "overviewRefreshButton" => {
            load(window);
        }
        "pin_toggle" | "pin_toggle_key" | "pin_clear" => {
            let mut now = settings.borrow().pinned_views();
            match kind {
                "pin_clear" => now.clear(),
                _ => {
                    let key = if kind == "pin_toggle" {
                        pin_key(argument, &ext_pages)
                    } else {
                        Some(argument.to_string())
                    };
                    if let Some(key) = key {
                        if let Some(at) = now.iter().position(|k| *k == key) {
                            now.remove(at);
                        } else {
                            now.push(key);
                        }
                    }
                }
            }
            {
                let mut settings = settings.borrow_mut();
                settings.set_pinned_views(&now);
                let _ = settings.save();
            }
            render_pins(window);
        }
        "chat_ask" => {
            let Some(panel) = chats.first().cloned() else {
                return;
            };
            let question = argument.to_string();
            chat_runtime.spawn_blocking(move || {
                let answer = (panel.ask)(&question);
                kubescope_ui::inbox::post(move |window| match answer {
                    Ok(text) => {
                        window.show_chat_answer(&text, false);
                    }
                    Err(error) => {
                        window.show_chat_answer(&error, true);
                    }
                });
            });
        }
        "extension_page" => {
            let Some(page) = argument
                .parse::<usize>()
                .ok()
                .and_then(|index| ext_pages.get(index))
            else {
                return;
            };
            *open_list.borrow_mut() = None;
            let table = page.spec.table.as_ref().map(|make| make());
            // a page with regions asks which one: the choice takes the place of the namespace
            let first = table
                .as_ref()
                .and_then(|t| t.first_region.as_ref().map(|f| f()))
                .unwrap_or_default();
            if let Some(table) = table.as_ref().filter(|t| !t.regions.is_empty()) {
                let mut regions = table.regions.clone();
                if !first.is_empty() && !regions.contains(&first) {
                    regions.insert(0, first.clone());
                }
                window.set_choices("namespaceCombo", &regions, &first);
            }
            *ext_region.borrow_mut() = first;
            let actions: Vec<(String, String)> = table
                .as_ref()
                .map(|t| t.actions.iter().map(|a| (a.id.clone(), a.label.clone())).collect())
                .unwrap_or_default();
            window.set_row_actions(&actions);
            *ext_page.borrow_mut() = table;
            let title = if page.spec.group.is_empty() {
                page.spec.title.clone()
            } else {
                format!("{} · {}", page.spec.group, page.spec.title)
            };
            window.set_text("pageTitle", &title);
            window.set_text("pageSubtitle", &page.spec.subtitle);
            load_extension(window);
        }
        "refresh" if ext_page.borrow().is_some() && open_list.borrow().is_none() => {
            load_extension(window)
        }
        "refresh" => load_list(window),
        "details" if ext_page.borrow().is_some() && open_list.borrow().is_none() => {
            let Some(details) = ext_page.borrow().as_ref().and_then(|p| p.details.clone()) else {
                return;
            };
            let key = argument.to_string();
            let region = ext_region.borrow().clone();
            ext_details_runtime.spawn_blocking(move || {
                let result = details(&key, &region);
                kubescope_ui::inbox::post(move |window| match result {
                    Ok(text) => {
                        window.set_text("viewerHost/sampleText", &text);
                        window.show_page(3, "viewerHost/viewerTabs", 0, &key);
                        set_titles(window, 3, "");
                    }
                    Err(error) => {
                        window.set_text("noticeLabel", &error);
                    }
                });
            });
        }
        "details" => {
            let (Some(context), Some((kind, namespace, name))) = (
                selected.borrow().clone(),
                list_page::parse_key(argument)
                    .map(|(k, n, m)| (k.to_string(), n.to_string(), m.to_string())),
            ) else {
                return;
            };
            let clusters = Arc::clone(&details_clusters);
            details_runtime.spawn(async move {
                let result = clusters
                    .resource_details(&context, &kind, &namespace, &name)
                    .await;
                kubescope_ui::inbox::post(move |window| match result {
                    Ok(document) => {
                        let text = serde_json::to_string_pretty(&document).unwrap_or_default();
                        window.set_text("viewerHost/sampleText", &text);
                        window.show_page(3, "viewerHost/viewerTabs", 0, &format!("{kind}: {name}"));
                        set_titles(window, 3, "");
                    }
                    Err(error) => {
                        window.set_text("noticeLabel", &error.to_string());
                    }
                });
            });
        }
        "forward_stop" | "forward_stop_all" | "forward_clear" => {
            let mut items = forwards::load();
            match kind {
                "forward_stop" => {
                    if let Ok(number) = argument.parse() {
                        forwards_page::stop(&mut items, number);
                    }
                }
                "forward_stop_all" => forwards_page::stop_all(&mut items),
                _ => forwards_page::clear(&mut items),
            }
            let _ = forwards::save(&items);
            show_forwards(window, &items);
        }
        "row_action" if ext_page.borrow().is_some() && open_list.borrow().is_none() => {
            let Some((action, key)) = argument.split_once('|') else {
                return;
            };
            let Some(act) = ext_page.borrow().as_ref().and_then(|p| p.act.clone()) else {
                return;
            };
            let (action, key) = (action.to_string(), key.to_string());
            let region = ext_region.borrow().clone();
            ext_details_runtime.spawn_blocking(move || {
                let result = act(&action, &key, &region);
                kubescope_ui::inbox::post(move |window| match result {
                    Ok((title, text)) => {
                        window.set_text("viewerHost/sampleText", &text);
                        window.show_page(3, "viewerHost/viewerTabs", 0, &title);
                        set_titles(window, 3, "");
                    }
                    Err(error) => {
                        window.set_text("noticeLabel", &error);
                    }
                });
            });
        }
        "logs" | "row_action" => {
            let argument = argument.strip_prefix("logs|").unwrap_or(argument);
            let (Some(context), Some((kind, namespace, name))) = (
                selected.borrow().clone(),
                list_page::parse_key(argument)
                    .map(|(k, n, m)| (k.to_string(), n.to_string(), m.to_string())),
            ) else {
                return;
            };
            if kind != "Pod" {
                window.set_text("noticeLabel", "Logs are of pods: choose a pod");
                return;
            }
            let clusters = Arc::clone(&details_clusters);
            details_runtime.spawn(async move {
                let result = async {
                    // the first container of the pod, which is the one a single-container pod has
                    let pod = clusters
                        .resource_details(&context, &kind, &namespace, &name)
                        .await?;
                    let container = pod["spec"]["containers"][0]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    let query = kubescope_core::logs::LogQuery {
                        tail_lines: Some(500),
                        ..Default::default()
                    };
                    clusters
                        .pod_logs(&context, &namespace, &name, &container, &query)
                        .await
                }
                .await;
                kubescope_ui::inbox::post(move |window| match result {
                    Ok(text) => {
                        window.set_text("viewerHost/sampleText", &text);
                        window.show_page(3, "viewerHost/viewerTabs", 0, &format!("Logs: {name}"));
                        set_titles(window, 3, "");
                    }
                    Err(error) => {
                        window.set_text("noticeLabel", &error.to_string());
                    }
                });
            });
        }
        "filter" => {
            *words.borrow_mut() = argument.to_string();
            if let Some((_, name)) = *open_list.borrow() {
                list_page::filter(window, name, argument, &|text| text.into());
            }
        }
        "namespace" if ext_page.borrow().is_some() && open_list.borrow().is_none() => {
            *ext_region.borrow_mut() = argument.to_string();
            load_extension(window);
        }
        "namespace" => {
            *namespace.borrow_mut() = (argument != "All namespaces").then(|| argument.to_string());
            load_list(window);
        }
        "page" => {
            let (page, button) = argument.split_once(':').unwrap_or((argument, ""));
            set_titles(window, page.parse().unwrap_or(0), button);
            *namespace.borrow_mut() = None;
            *ext_page.borrow_mut() = None;
            window.set_row_actions(&if button == "navPods" {
                vec![("logs".to_string(), "Logs".to_string())]
            } else {
                Vec::new()
            });
            if page == "5" {
                show_forwards(window, &forwards::load());
            }
            for name in ["podsButton", "logsButton"] {
                window.set_visible(name, true);
            }
            window.set_text("footerNote", "Data fetched from the cluster API");
            *open_list.borrow_mut() = if page == "1" {
                list_page::source_of(button).zip(page_titles::list_name(button))
            } else {
                None
            };
            load_list(window);
        }
        _ => {}
    });
    window.watch_events();
}

/// What the settings keep of a pinned entry of the menu: the name of the view in lower case
/// (`pods`), or `extension:<id>/<section>/<group>/<title>` for the page of an extension.
fn pin_key(button: &str, pages: &[kubescope_core::host::Page]) -> Option<String> {
    if let Some(index) = button.strip_prefix("extNav_") {
        let page = pages.get(index.parse::<usize>().ok()?)?;
        return Some(format!(
            "extension:{}/{}/{}/{}",
            page.extension, page.spec.section, page.spec.group, page.spec.title
        ));
    }
    button.strip_prefix("nav").map(str::to_lowercase)
}

/// The tabs of the top bar for the pinned keys: key, title and the button each one opens.
fn pin_tabs(keys: &[String], pages: &[kubescope_core::host::Page]) -> Vec<(String, String, String)> {
    let names: Vec<&str> = kubescope_ui::navigation::pages().into_iter().map(|(name, _)| name).collect();
    keys.iter()
        .filter_map(|key| {
            let button = (0..pages.len())
                .map(|index| format!("extNav_{index}"))
                .find(|name| pin_key(name, pages).as_deref() == Some(key.as_str()))
                .or_else(|| {
                    names
                        .iter()
                        .find(|name| pin_key(name, pages).as_deref() == Some(key.as_str()))
                        .map(|name| (*name).to_string())
                })?;
            let title = page_titles::list_name(&button)
                .map(str::to_string)
                .or_else(|| key.rsplit('/').next().map(str::to_string))?;
            Some((key.clone(), title, button))
        })
        .collect()
}

/// Reads what EKS says of the cluster of a context and fills the two cards under the
/// overview; a context that is not an EKS one, or an answer that fails, leaves them hidden.
async fn show_cluster_info(context: &str) {
    let Ok(config) = kube::config::Kubeconfig::read() else {
        return;
    };
    let Some((name, region, profile)) = kubescope_core::cluster_info::eks_target(&config, context)
    else {
        return;
    };
    let line = kubescope_core::cluster_info::command(&name, &region, &profile);
    let Ok(text) = login::run_command(line).await else {
        return;
    };
    let Ok(answer) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let (cluster, networking) = kubescope_core::cluster_info::cells(&kubescope_core::cluster_info::parse(&answer));
    kubescope_ui::inbox::post(move |window| {
        window.set_info_grid("clusterInfoGrid", &cluster);
        window.set_info_grid("networkingGrid", &networking);
        window.set_visible("clusterInfoCard", true);
        window.set_visible("networkingCard", true);
    });
}

/// Fills the table of the Forwards page.
fn show_forwards(window: &kubescope_ui::MainWindow, items: &[forwards::Forward]) {
    let labels: Vec<String> = forwards_page::COLUMNS.iter().map(|c| (*c).to_string()).collect();
    window.set_headers("forwardsHost/forwardsTable", &labels);
    window.set_table(
        "forwardsHost/forwardsTable",
        &forwards_page::rows(items),
        i32::try_from(labels.len()).unwrap_or(1),
        -1,
        i32::MAX,
    );
}

/// What reading a list gives: the namespaces, the cells of the rows and the key of each row.
type ListRead = (Vec<String>, Vec<Vec<String>>, Vec<String>);

/// The rows of a list, read from the cluster.
async fn read_list(
    clusters: &Clusters,
    context: &str,
    source: list_page::Source,
    namespace: Option<&str>,
) -> Result<ListRead, kubescope_core::ClusterError> {
    Ok(match source {
        list_page::Source::Pods => {
            let (names, pods) = clusters.pods(context, namespace).await?;
            (
                names,
                list_page::pod_rows(&pods),
                list_page::pod_keys(&pods),
            )
        }
        list_page::Source::Workloads(kind) => {
            let (names, rows) = clusters
                .workloads(context, namespace, Some(&[kind]))
                .await?;
            (
                names,
                list_page::workload_rows(&rows),
                list_page::workload_keys(&rows),
            )
        }
        list_page::Source::Resources(kind) => {
            let (names, rows) = clusters.cluster_resources(context, namespace, kind).await?;
            let columns = list_page::headers(source, &|text| text.into()).len();
            (
                names,
                list_page::resource_rows(&rows, columns),
                list_page::resource_keys(&rows),
            )
        }
    })
}

/// Puts the title and the subtitle of a page at the top of the window.
fn set_titles(window: &kubescope_ui::MainWindow, page: i32, button: &str) {
    let (title, subtitle) = page_titles::titles(page, button, "Monitoring", "Workloads", &|text| {
        text.to_string()
    });
    window.set_text("pageTitle", &title);
    window.set_text("pageSubtitle", &subtitle);
}

fn main() -> ExitCode {
    crashreport::install();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Could not start: {error}");
            return ExitCode::FAILURE;
        }
    };
    let color = ansi::enabled(std::io::stdout().is_terminal());
    let environment = Environment::from_settings(&Settings::open(), color);
    let (mut out, mut err, mut term) = (std::io::stdout(), std::io::stderr(), Stdin);
    let mut io = Io {
        out: &mut out,
        err: &mut err,
        term: &mut term,
    };
    match runtime.block_on(run(&arguments, &environment, &mut io, &Github)) {
        Dispatch::Done(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Dispatch::Window => open_window(&mut io, runtime.handle()),
        Dispatch::Extension(arguments) => {
            let _ = writeln!(
                io.err,
                "{}: no command {:?}; try `{} --help`",
                app::COMMAND,
                arguments[0],
                app::COMMAND
            );
            ExitCode::from(2)
        }
    }
}
