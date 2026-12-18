//! The tests of the interface. Qt only lets widgets live on the thread that started the
//! application, and the test harness runs every test on a thread of its own, so this
//! binary has no harness: the tests run one after the other on the main thread.

use kubescope_ui::{
    FORMS, MainWindow, apply_palette, forms_that_open, palette_color, start_application, write_icon,
};

fn the_palette_of_a_theme_reaches_the_application() {
    apply_palette(
        &[("Window", "#101820".into()), ("Text", "#fafafa".into())],
        "#777777",
    );
    assert_eq!(palette_color("Window", false), "#101820");
    assert_eq!(palette_color("Text", false), "#fafafa");
    assert_eq!(palette_color("Text", true), "#777777");
}

fn the_main_window_draws_itself_to_a_file() {
    let folder = std::env::temp_dir().join(format!("kubescope-ui-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let picture = folder.join("window.png");
    assert_eq!(MainWindow::new().run(picture.to_str().unwrap()), 0);
    assert!(std::fs::metadata(&picture).unwrap().len() > 0);
    std::fs::remove_dir_all(folder).unwrap();
}

fn the_icons_of_the_style_sheet_are_drawn() {
    let folder = std::env::temp_dir().join(format!("kubescope-icons-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    for kind in [
        "chevron",
        "sort-up",
        "sort-down",
        "close",
        "check",
        "divider",
    ] {
        let path = folder.join(format!("{kind}.png"));
        assert!(write_icon(kind, "#3220a0", &path), "{kind}");
        assert!(std::fs::metadata(&path).unwrap().len() > 0);
    }
    assert!(!write_icon("unknown", "#000000", &folder.join("x.png")));
    std::fs::remove_dir_all(folder).unwrap();
}

fn the_buttons_of_the_window_take_their_icons() {
    let window = MainWindow::new();
    assert!(window.set_icon("navOverview", "overview", "#4f5966", "#3220a0"));
    assert!(!window.set_icon("noSuchButton", "overview", "#4f5966", "#3220a0"));
}

fn the_side_menu_opens_pages_and_folds_sections() {
    let window = MainWindow::new();
    assert_eq!(window.wire_navigation(), 27 + 4 + 3);
    assert_eq!(window.current_page(), 0);
    assert!(window.click("navForwards"));
    assert_eq!(window.current_page(), 5);
    assert!(window.click("navPods"));
    assert_eq!(window.current_page(), 1);
    assert!(window.click("settingsButton"));
    assert_eq!(window.current_page(), 2);
    assert!(window.click("navOverview"));
    assert_eq!(window.current_page(), 0);
    assert!(window.click("navWorkloads"));
    assert_eq!(window.current_page(), 0, "a section only folds");
}

fn the_menu_entries_sit_at_the_top_of_the_side_menu() {
    let window = MainWindow::new();
    window.wire_navigation();
    let picture = std::env::temp_dir().join(format!("kubescope-menu-{}.png", std::process::id()));
    assert_eq!(window.run(picture.to_str().unwrap()), 0); // shows the window, so it has a layout
    std::fs::remove_file(picture).unwrap();
    let section = window.geometry("navSection").unwrap();
    let overview = window.geometry("navOverview").unwrap();
    assert!(section[3] < 40, "the section title is {} high", section[3]);
    assert!(overview[1] < section[1] + 80, "Cluster is under the title");
}

fn every_page_of_the_stack_holds_its_form() {
    let window = MainWindow::new();
    // names that only the forms of the pages have
    for name in ["nodesCard", "overviewContent", "forwardsTable", "podsBar"] {
        assert!(window.geometry(name).is_some(), "{name}");
    }
}

fn the_refresh_button_follows_the_page() {
    let window = MainWindow::new();
    window.wire_navigation();
    assert_eq!(window.is_visible("overviewRefreshButton"), Some(true));
    assert!(window.click("navPods"));
    assert_eq!(window.is_visible("refreshButton"), Some(true));
    assert_eq!(window.is_visible("overviewRefreshButton"), Some(false));
    assert!(window.click("navWorkloadsOverview"));
    assert_eq!(window.is_visible("workloadsRefreshButton"), Some(true));
}

fn text_bars_and_choices_reach_the_widgets() {
    let window = MainWindow::new();
    assert!(window.set_text("nodesValue", "3 / 3"));
    assert!(window.set_bar("cpuBar", 80, "warn"));
    assert!(window.set_choices("contextCombo", &["a".to_string(), "b".to_string()], "b"));
    assert!(!window.set_text("noSuchWidget", "x"));
    // a name two pages share is set only in the page that is asked for
    assert!(window.set_text("overviewHost/noticeLabel", "overview"));
    assert!(window.set_text("workloadsOverviewHost/noticeLabel", "workloads"));
    assert!(!window.set_text("forwardsHost/nodesValue", "nowhere"));
}

fn work_posted_from_another_thread_runs_on_this_one() {
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    let window = Rc::new(MainWindow::new());
    kubescope_ui::inbox::install(&window);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sender = Arc::clone(&seen);
    let main = std::thread::current().id();
    std::thread::spawn(move || {
        kubescope_ui::inbox::post(move |window| {
            window.set_text("nodesValue", "from another thread");
            sender
                .lock()
                .unwrap()
                .push(std::thread::current().id() == main);
        });
    })
    .join()
    .unwrap();
    for _ in 0..50 {
        kubescope_ui::process_events();
        if !seen.lock().unwrap().is_empty() {
            break;
        }
    }
    assert_eq!(*seen.lock().unwrap(), vec![true]);
}

fn the_top_bar_and_the_menu_have_their_pieces() {
    let window = MainWindow::new();
    assert!(window.set_icon("settingsButton", "gear", "#ffffff", "#ffffff"));
    assert!(window.set_icon("minimizeButton", "minimize", "#ffffff", "#ffffff"));
    assert!(window.set_icon("sidebarToggleButton", "sidebar-shown", "#4f5966", "#4f5966"));
    window.set_health("ok", "The cluster answers");
    window.set_chevron_color("#6b7380");
    window.set_custom_frame(true);
    assert!(window.custom_frame());
    // the controls of its own title bar show only then
    assert_eq!(window.is_visible("windowControls"), Some(true));
    window.set_custom_frame(false);
    assert_eq!(window.is_visible("windowControls"), Some(false));
    assert!(window.set_visible("noContextsBanner", false));
    window.set_access("Read-only", "#2f9e5b", false, "Resources in read-only mode");
    assert!(window.set_icon("updateButton", "update-current", "#6b7380", "#6b7380"));
    assert!(window.set_icon("updateButton", "update-available", "#3220a0", "#3220a0"));
    assert!(!window.set_picture("topLogo", "/nonexistent.png", 0));
    window.wire_navigation();
    // the menu starts open: the entries under Workloads show until the person folds them
    assert_eq!(window.section_open("workloadsSubmenu"), Some(true));
    assert!(window.click("navWorkloads"));
    assert_eq!(window.section_open("workloadsSubmenu"), Some(false));
    assert!(window.click("navWorkloads"));
    assert_eq!(window.section_open("workloadsSubmenu"), Some(true));
    // the arrow of a section that folds is part of its button
    assert!(window.geometry("chevron_navWorkloads").is_some());
}

fn the_settings_form_takes_and_gives_back_its_values() {
    let window = MainWindow::new();
    assert!(window.set_checked("settingsHost/debugCheck", true));
    assert_eq!(window.is_checked("settingsHost/debugCheck"), Some(true));
    assert_eq!(window.is_checked("settingsHost/noSuchCheck"), None);
    let sizes: Vec<(String, String)> = [("85%", "85"), ("100%", "100"), ("115%", "115")]
        .iter()
        .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
        .collect();
    assert!(window.set_combo("settingsHost/textSizeCombo", &sizes, "115"));
    assert_eq!(window.combo_value("settingsHost/textSizeCombo"), "115");
    assert!(window.set_combo("settingsHost/textSizeCombo", &sizes, "7"));
    assert_eq!(window.combo_value("settingsHost/textSizeCombo"), "85");
}

fn tables_show_bars_while_they_load() {
    let window = MainWindow::new();
    window.set_shimmer("#3220a0", "#8a919c", "#7b8089", false);
    assert!(!window.is_loading("workloadTable"));
    assert!(window.set_loading("workloadTable", true));
    assert!(window.is_loading("workloadTable"));
    assert!(window.set_loading("workloadTable", false));
    assert!(!window.is_loading("workloadTable"));
    assert!(window.set_empty_message("workloadTable", "No pods"));
    assert!(!window.set_loading("noSuchTable", true));
}

fn tables_and_lists_take_and_give_back_their_cells() {
    let window = MainWindow::new();
    let cells: Vec<String> = ["a", "alias", "ns", "1", "b", "", "", "0"]
        .iter()
        .map(|cell| (*cell).to_string())
        .collect();
    assert!(window.set_table("settingsHost/contextsTable", &cells, 4, 3, 1));
    assert_eq!(window.table_rows("settingsHost/contextsTable"), Some(2));
    assert_eq!(
        window.table_cell("settingsHost/contextsTable", 0, 1),
        "alias"
    );
    assert_eq!(window.table_cell("settingsHost/contextsTable", 0, 3), "1");
    assert_eq!(window.table_cell("settingsHost/contextsTable", 1, 3), "0");
    assert_eq!(window.table_rows("noSuchTable"), None);
    let files = vec!["/a".to_string(), "/b".to_string()];
    assert_eq!(
        window.filter_table("settingsHost/contextsTable", "ali"),
        Some(1)
    );
    assert_eq!(
        window.filter_table("settingsHost/contextsTable", ""),
        Some(2)
    );
    assert_eq!(window.filter_table("noSuchTable", "x"), None);
    assert!(window.set_list("settingsHost/kubeconfigList", &files));
    assert_eq!(window.list_items("settingsHost/kubeconfigList"), files);
}

fn the_side_menu_hides_and_the_settings_sections_switch() {
    let window = MainWindow::new();
    window.set_sidebar(300, false, false);
    assert_eq!(window.is_visible("sidebar"), Some(true));
    assert_eq!(window.geometry("sidebar").map(|g| g[2]), Some(300));
    window.click("sidebarToggleButton");
    assert_eq!(window.is_visible("sidebar"), Some(false));
    window.click("sidebarToggleButton");
    assert_eq!(window.is_visible("sidebar"), Some(true));
    // General shows its cards, Kube the ones of the clusters
    assert_eq!(window.is_visible("settingsHost/generalCard"), Some(true));
    assert_eq!(window.is_visible("settingsHost/contextsCard"), Some(false));
    window.click("settingsHost/kubeSectionButton");
    assert_eq!(window.is_visible("settingsHost/generalCard"), Some(false));
    assert_eq!(window.is_visible("settingsHost/contextsCard"), Some(true));
    window.click("settingsHost/shortcutsSectionButton");
    assert_eq!(window.is_visible("settingsHost/shortcutsCard"), Some(true));
    // a button spins and stops
    window.set_busy("overviewRefreshButton", true, false);
    window.set_busy("overviewRefreshButton", false, true);
}

fn every_form_opens_with_its_promoted_widgets() {
    assert_eq!(forms_that_open(), FORMS);
}

fn main() {
    start_application();
    let tests: [(&str, fn()); 16] = [
        (
            "the_palette_of_a_theme_reaches_the_application",
            the_palette_of_a_theme_reaches_the_application,
        ),
        (
            "the_main_window_draws_itself_to_a_file",
            the_main_window_draws_itself_to_a_file,
        ),
        (
            "the_icons_of_the_style_sheet_are_drawn",
            the_icons_of_the_style_sheet_are_drawn,
        ),
        (
            "the_buttons_of_the_window_take_their_icons",
            the_buttons_of_the_window_take_their_icons,
        ),
        (
            "the_side_menu_opens_pages_and_folds_sections",
            the_side_menu_opens_pages_and_folds_sections,
        ),
        (
            "the_menu_entries_sit_at_the_top_of_the_side_menu",
            the_menu_entries_sit_at_the_top_of_the_side_menu,
        ),
        (
            "every_page_of_the_stack_holds_its_form",
            every_page_of_the_stack_holds_its_form,
        ),
        (
            "the_refresh_button_follows_the_page",
            the_refresh_button_follows_the_page,
        ),
        (
            "text_bars_and_choices_reach_the_widgets",
            text_bars_and_choices_reach_the_widgets,
        ),
        (
            "work_posted_from_another_thread_runs_on_this_one",
            work_posted_from_another_thread_runs_on_this_one,
        ),
        (
            "the_top_bar_and_the_menu_have_their_pieces",
            the_top_bar_and_the_menu_have_their_pieces,
        ),
        (
            "the_settings_form_takes_and_gives_back_its_values",
            the_settings_form_takes_and_gives_back_its_values,
        ),
        (
            "tables_show_bars_while_they_load",
            tables_show_bars_while_they_load,
        ),
        (
            "tables_and_lists_take_and_give_back_their_cells",
            tables_and_lists_take_and_give_back_their_cells,
        ),
        (
            "the_side_menu_hides_and_the_settings_sections_switch",
            the_side_menu_hides_and_the_settings_sections_switch,
        ),
        (
            "every_form_opens_with_its_promoted_widgets",
            every_form_opens_with_its_promoted_widgets,
        ),
    ];
    for (name, test) in tests {
        test();
        println!("test {name} ... ok");
    }
}
