//! The Qt Widgets interface of Kubescope Next.
//!
//! The windows are the `.ui` files of the project, turned into C++ by `uic` at build time,
//! so the look stays the one the Python application had. Behavior is written in Rust and
//! reaches the widgets through cxx-qt.

use cxx_qt_lib as _;

pub mod inbox;
pub mod navigation;

#[cxx_qt::bridge]
mod ffi {
    unsafe extern "C++" {
        include!("kubescope/pages.h");

        fn kubescope_ui_forms_that_open() -> i32;
        fn kubescope_ui_application();

        type MainWindow;
        fn kubescope_ui_main_window() -> UniquePtr<MainWindow>;
        fn style_template(self: &MainWindow) -> String;
        fn set_style(self: &MainWindow, stylesheet: &str);
        fn set_icon(self: &MainWindow, button: &str, shape: &str, off: &str, on: &str) -> bool;
        fn set_navigation(self: &MainWindow, buttons: &Vec<String>, pages: &Vec<i32>) -> i32;
        fn add_extension_entry(self: &MainWindow, section: &str, group: &str, title: &str, id: &str) -> bool;
        fn set_info_grid(self: &MainWindow, name: &str, titles: &Vec<String>, values: &Vec<String>, spans: &Vec<i32>) -> bool;
        fn set_row_actions(self: &MainWindow, ids: &Vec<String>, labels: &Vec<String>) -> bool;
        fn enable_pin_menus(self: &MainWindow) -> i32;
        fn set_pins(self: &MainWindow, keys: &Vec<String>, titles: &Vec<String>, buttons: &Vec<String>) -> bool;
        fn add_chat_panel(self: &MainWindow, title: &str) -> bool;
        fn show_chat_answer(self: &MainWindow, text: &str, failed: bool) -> bool;
        fn set_extension_visible(self: &MainWindow, id: &str, shown: bool) -> bool;
        fn set_sections(self: &MainWindow, buttons: &Vec<String>, frames: &Vec<String>) -> i32;
        fn current_page(self: &MainWindow) -> i32;
        fn section_open(self: &MainWindow, frame: &str) -> i32;
        fn visible(self: &MainWindow, name: &str) -> i32;
        fn geometry(self: &MainWindow, name: &str) -> String;
        fn click(self: &MainWindow, button: &str) -> bool;
        fn run(self: &MainWindow, picture: &str) -> i32;
        fn set_text(self: &MainWindow, name: &str, text: &str) -> bool;
        fn set_bar(self: &MainWindow, name: &str, percent: i32, level: &str) -> bool;
        fn set_choices(
            self: &MainWindow,
            name: &str,
            choices: &Vec<String>,
            selected: &str,
        ) -> bool;
        fn watch_events(self: &MainWindow);
        fn set_picture(self: &MainWindow, name: &str, path: &str, width: i32) -> bool;
        fn set_visible(self: &MainWindow, name: &str, visible: bool) -> bool;
        fn set_shimmer(self: &MainWindow, accent: &str, bars: &str, words: &str, animated: bool);
        fn set_sidebar(self: &MainWindow, width: i32, collapsed: bool, animated: bool);
        fn show_page(self: &MainWindow, page: i32, tabs: &str, tab: i32, tab_title: &str) -> bool;
        fn set_row_keys(self: &MainWindow, keys: &Vec<String>);
        fn set_busy(self: &MainWindow, name: &str, busy: bool, ok: bool);
        fn set_loading(self: &MainWindow, name: &str, loading: bool) -> bool;
        fn set_empty_message(self: &MainWindow, name: &str, message: &str) -> bool;
        fn is_loading(self: &MainWindow, name: &str) -> bool;
        fn set_table(
            self: &MainWindow,
            name: &str,
            cells: &Vec<String>,
            columns: i32,
            check_column: i32,
            read_only: i32,
        ) -> bool;
        fn filter_table(self: &MainWindow, name: &str, words: &str) -> i32;
        fn set_headers(self: &MainWindow, name: &str, labels: &Vec<String>) -> bool;
        fn table_cell(self: &MainWindow, name: &str, row: i32, column: i32) -> String;
        fn table_rows(self: &MainWindow, name: &str) -> i32;
        fn set_list(self: &MainWindow, name: &str, items: &Vec<String>) -> bool;
        fn list_items(self: &MainWindow, name: &str) -> Vec<String>;
        fn set_health(self: &MainWindow, state: &str, tooltip: &str);
        fn set_checked(self: &MainWindow, name: &str, checked: bool) -> bool;
        fn is_checked(self: &MainWindow, name: &str) -> i32;
        fn set_combo(
            self: &MainWindow,
            name: &str,
            labels: &Vec<String>,
            values: &Vec<String>,
            selected: &str,
        ) -> bool;
        fn combo_value(self: &MainWindow, name: &str) -> String;
        fn set_custom_frame(self: &MainWindow, custom: bool);
        fn custom_frame(self: &MainWindow) -> bool;
        fn set_access(self: &MainWindow, text: &str, tone: &str, unlocked: bool, tip: &str);
        fn set_chevron_color(self: &MainWindow, color: &str);
        fn kubescope_ui_wake();
        fn kubescope_ui_process_events();
        fn kubescope_ui_write_icon(kind: &str, color: &str, path: &str) -> bool;

        include!("kubescope/theme.h");

        fn kubescope_ui_apply_palette(roles: &Vec<String>, disabled: &str);
        fn kubescope_ui_set_stylesheet(stylesheet: &str);
        fn kubescope_ui_palette_color(role: &str, disabled: bool) -> String;
    }
}

/// Called by C++ on the window's thread when work was posted from another one.
#[unsafe(no_mangle)]
pub extern "C" fn kubescope_ui_drain() {
    inbox::drain();
}

/// Called by C++ when the person does something the window watches; the two texts are
/// UTF-8 given as a pointer and a length.
///
/// # Safety
///
/// Each pointer must be valid for reading as many bytes as its length says.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn kubescope_ui_event(
    kind: *const u8,
    kind_length: usize,
    argument: *const u8,
    argument_length: usize,
) {
    // SAFETY: the caller guarantees both pointers cover their lengths, as documented
    let (kind, argument) = unsafe {
        (
            std::slice::from_raw_parts(kind, kind_length),
            std::slice::from_raw_parts(argument, argument_length),
        )
    };
    inbox::event(
        &String::from_utf8_lossy(kind),
        &String::from_utf8_lossy(argument),
    );
}

/// The number of forms the application ships.
pub const FORMS: i32 = 8;

/// Starts the Qt application (once) so widgets can be created.
pub fn start_application() {
    cxx_qt::init_crate!(cxx_qt_lib);
    cxx_qt::init_crate!(kubescope_ui);
    ffi::kubescope_ui_application();
}

/// How many forms open on a host widget. All of them should.
pub fn forms_that_open() -> i32 {
    start_application();
    ffi::kubescope_ui_forms_that_open()
}

/// The main window, built from its form.
pub struct MainWindow(cxx::UniquePtr<ffi::MainWindow>);

impl MainWindow {
    /// Builds the window (and starts the application if it is not started).
    pub fn new() -> Self {
        start_application();
        Self(ffi::kubescope_ui_main_window())
    }

    /// The style sheet the form carries, written with the light colors.
    pub fn style_template(&self) -> String {
        self.0.style_template()
    }

    /// Styles the window; the sheet is the template recolored for a theme.
    pub fn set_style(&self, stylesheet: &str) {
        self.0.set_style(stylesheet);
    }

    /// Gives a button (by its object name) the line icon of a shape, in the colors for its
    /// resting and its checked state. False when the window has no such button.
    pub fn set_icon(&self, button: &str, shape: &str, off: &str, on: &str) -> bool {
        self.0.set_icon(button, shape, off, on)
    }

    /// Wires the side menu: each button opens its page, and the section buttons fold their
    /// entries. Returns how many buttons of the tables the window has.
    pub fn wire_navigation(&self) -> usize {
        let pages = navigation::pages();
        let buttons: Vec<String> = pages.iter().map(|(name, _)| (*name).to_string()).collect();
        let numbers: Vec<i32> = pages.iter().map(|(_, page)| *page).collect();
        let sections: Vec<String> = navigation::SECTIONS
            .iter()
            .map(|(b, _)| (*b).into())
            .collect();
        let frames: Vec<String> = navigation::SECTIONS
            .iter()
            .map(|(_, f)| (*f).into())
            .collect();
        let opened = self.0.set_navigation(&buttons, &numbers);
        let folded = self.0.set_sections(&sections, &frames);
        usize::try_from(opened + folded).unwrap_or(0)
    }

    /// Adds an entry of an extension to the side menu, under a heading of its own; it
    /// reports `extension_page` with `id` when clicked.
    pub fn add_extension_entry(&self, section: &str, group: &str, title: &str, id: &str) -> bool {
        self.0.add_extension_entry(section, group, title, id)
    }

    /// Fills a grid of four columns with cells of a title and a value; each cell takes `span`
    /// columns (a cell that does not fit starts the next row).
    pub fn set_info_grid(&self, name: &str, cells: &[(String, String, i32)]) -> bool {
        let titles: Vec<String> = cells.iter().map(|c| c.0.clone()).collect();
        let values: Vec<String> = cells.iter().map(|c| c.1.clone()).collect();
        let spans: Vec<i32> = cells.iter().map(|c| c.2).collect();
        self.0.set_info_grid(name, &titles, &values, &spans)
    }

    /// The entries of the right-click menu of a row of the list, besides Details; each is
    /// reported as `row_action` with `id|key`.
    pub fn set_row_actions(&self, actions: &[(String, String)]) -> bool {
        let ids: Vec<String> = actions.iter().map(|a| a.0.clone()).collect();
        let labels: Vec<String> = actions.iter().map(|a| a.1.clone()).collect();
        self.0.set_row_actions(&ids, &labels)
    }

    /// Gives the entries of the side menu the right-click menu that pins them.
    pub fn enable_pin_menus(&self) -> usize {
        usize::try_from(self.0.enable_pin_menus()).unwrap_or(0)
    }

    /// Draws the pinned tabs in the top bar: for each, the key it is kept by, its title and
    /// the object name of the menu button it opens. The bar hides when there are none.
    pub fn set_pins(&self, pins: &[(String, String, String)]) -> bool {
        let keys: Vec<String> = pins.iter().map(|p| p.0.clone()).collect();
        let titles: Vec<String> = pins.iter().map(|p| p.1.clone()).collect();
        let buttons: Vec<String> = pins.iter().map(|p| p.2.clone()).collect();
        self.0.set_pins(&keys, &titles, &buttons)
    }

    /// Adds the chat panel (closed) and the button of the top bar that opens it. A message
    /// of the person is reported as `chat_ask`.
    pub fn add_chat_panel(&self, title: &str) -> bool {
        self.0.add_chat_panel(title)
    }

    /// Writes the answer to the last message in the chat panel, or the problem it had.
    pub fn show_chat_answer(&self, text: &str, failed: bool) -> bool {
        self.0.show_chat_answer(text, failed)
    }

    /// Shows or hides the entry of an extension; the heading and the group that hold no
    /// entry that shows are hidden too.
    pub fn set_extension_visible(&self, id: &str, shown: bool) -> bool {
        self.0.set_extension_visible(id, shown)
    }

    /// The place of a widget (by object name) in the window as `x,y,width,height`.
    pub fn geometry(&self, name: &str) -> Option<[i32; 4]> {
        let text = self.0.geometry(name);
        let numbers: Vec<i32> = text
            .split(',')
            .filter_map(|part| part.parse().ok())
            .collect();
        <[i32; 4]>::try_from(numbers).ok()
    }

    /// Sets the text of a label or a button (by object name); false when there is none.
    pub fn set_text(&self, name: &str, text: &str) -> bool {
        self.0.set_text(name, text)
    }

    /// Fills a progress bar (0-100) and marks how full it is for the style sheet.
    pub fn set_bar(&self, name: &str, percent: i32, level: &str) -> bool {
        self.0.set_bar(name, percent, level)
    }

    /// Replaces the entries of a combo box; `selected` is chosen when it is among them.
    pub fn set_choices(&self, name: &str, choices: &[String], selected: &str) -> bool {
        self.0.set_choices(name, &choices.to_vec(), selected)
    }

    /// Shows a picture file in a label (scaled to `width` when it is above zero).
    pub fn set_picture(&self, name: &str, path: &str, width: i32) -> bool {
        self.0.set_picture(name, path, width)
    }

    /// Shows or hides a widget (by object name).
    /// The colors and motion of the loading bars of the tables.
    pub fn set_shimmer(&self, accent: &str, bars: &str, words: &str, animated: bool) {
        self.0.set_shimmer(accent, bars, words, animated);
    }

    /// The width of the side menu (0 is the usual one) and whether it is hidden; `animated` says
    /// whether it slides.
    pub fn set_sidebar(&self, width: i32, collapsed: bool, animated: bool) {
        self.0.set_sidebar(width, collapsed, animated);
    }

    /// Shows a page of the stack and names a tab of the tab widget `tabs` on it.
    pub fn show_page(&self, page: i32, tabs: &str, tab: i32, tab_title: &str) -> bool {
        self.0.show_page(page, tabs, tab, tab_title)
    }

    /// The keys the rows of the next table fill carry, one for each row. A row that is opened
    /// (double click, or Details) reports its key.
    pub fn set_row_keys(&self, keys: &[String]) {
        self.0.set_row_keys(&keys.to_vec());
    }

    /// The button spins while the work it started runs; with `ok`, a button whose work ended
    /// well turns green with a tick for a moment.
    pub fn set_busy(&self, button: &str, busy: bool, ok: bool) {
        self.0.set_busy(button, busy, ok);
    }

    /// Grey bars with a band of light stand where the rows of a table will be while it loads.
    pub fn set_loading(&self, table: &str, loading: bool) -> bool {
        self.0.set_loading(table, loading)
    }

    /// Says in the middle of an empty table why it has no row; an empty text takes it away.
    pub fn set_empty_message(&self, table: &str, message: &str) -> bool {
        self.0.set_empty_message(table, message)
    }

    /// Fills a table from `cells`, row after row (`columns` to a row). The cell of `check_column`
    /// is a box ("1" is checked, "0" not); the columns whose bit is set in `read_only` cannot be
    /// edited. False when there is no such table.
    pub fn set_table(
        &self,
        name: &str,
        cells: &[String],
        columns: i32,
        check_column: i32,
        read_only: i32,
    ) -> bool {
        self.0
            .set_table(name, &cells.to_vec(), columns, check_column, read_only)
    }

    /// Hides the rows of a table where no cell holds the words; the rows that stay.
    pub fn filter_table(&self, name: &str, words: &str) -> Option<usize> {
        usize::try_from(self.0.filter_table(name, words)).ok()
    }

    /// Sets the columns of a table and what their headers say.
    pub fn set_headers(&self, name: &str, labels: &[String]) -> bool {
        self.0.set_headers(name, &labels.to_vec())
    }

    /// The text of a cell ("1"/"0" for a box).
    pub fn table_cell(&self, name: &str, row: i32, column: i32) -> String {
        self.0.table_cell(name, row, column)
    }

    /// The rows of a table; None when there is no such table.
    pub fn table_rows(&self, name: &str) -> Option<usize> {
        usize::try_from(self.0.table_rows(name)).ok()
    }

    /// Replaces the lines of a list.
    pub fn set_list(&self, name: &str, items: &[String]) -> bool {
        self.0.set_list(name, &items.to_vec())
    }

    /// The lines of a list.
    pub fn list_items(&self, name: &str) -> Vec<String> {
        self.0.list_items(name)
    }

    /// Whether the bars of a table are on.
    pub fn is_loading(&self, table: &str) -> bool {
        self.0.is_loading(table)
    }

    pub fn set_visible(&self, name: &str, visible: bool) -> bool {
        self.0.set_visible(name, visible)
    }

    /// Sets the dot beside the context box: `unknown`, `ok`, `error` or `auth`.
    pub fn set_health(&self, state: &str, tooltip: &str) {
        self.0.set_health(state, tooltip);
    }

    /// The badge in the footer: the access, its color, whether the padlock is open, the tip.
    pub fn set_access(&self, text: &str, tone: &str, unlocked: bool, tip: &str) {
        self.0.set_access(text, tone, unlocked, tip);
    }

    /// Draws the title bar of the window itself (with its own controls) or leaves it to the
    /// system.
    pub fn set_custom_frame(&self, custom: bool) {
        self.0.set_custom_frame(custom);
    }

    /// Whether the window draws its own title bar.
    pub fn custom_frame(&self) -> bool {
        self.0.custom_frame()
    }

    /// Checks or unchecks a check box (by object name; `page/name` for one of a page).
    pub fn set_checked(&self, name: &str, checked: bool) -> bool {
        self.0.set_checked(name, checked)
    }

    /// Whether a check box is checked; None when there is no such box.
    pub fn is_checked(&self, name: &str) -> Option<bool> {
        match self.0.is_checked(name) {
            -1 => None,
            checked => Some(checked == 1),
        }
    }

    /// Replaces the entries of a combo box: what each shows and the value it stands for;
    /// the entry with the value `selected` is chosen (the first when none is).
    pub fn set_combo(&self, name: &str, entries: &[(String, String)], selected: &str) -> bool {
        let labels = entries.iter().map(|(label, _)| label.clone()).collect();
        let values = entries.iter().map(|(_, value)| value.clone()).collect();
        self.0.set_combo(name, &labels, &values, selected)
    }

    /// The value of the entry a combo box shows.
    pub fn combo_value(&self, name: &str) -> String {
        self.0.combo_value(name)
    }

    /// The color of the arrows of the entries that fold a section.
    pub fn set_chevron_color(&self, color: &str) {
        self.0.set_chevron_color(color);
    }

    /// Starts reporting what the person does to the handler (see `inbox::on_event`).
    pub fn watch_events(&self) {
        self.0.watch_events();
    }

    /// Whether a widget (by object name) is not hidden; None when there is no such widget.
    pub fn is_visible(&self, name: &str) -> Option<bool> {
        match self.0.visible(name) {
            -1 => None,
            shown => Some(shown == 1),
        }
    }

    /// Whether a section of the menu is open (or opening); None when there is no such frame.
    pub fn section_open(&self, frame: &str) -> Option<bool> {
        match self.0.section_open(frame) {
            -1 => None,
            open => Some(open == 1),
        }
    }

    /// The page of the stack that shows.
    pub fn current_page(&self) -> i32 {
        self.0.current_page()
    }

    /// Clicks a button by its object name; false when there is no such button.
    pub fn click(&self, button: &str) -> bool {
        self.0.click(button)
    }

    /// Shows the window and runs the application until it closes. With a file name in
    /// `picture` it draws the window to that file and returns, which is what the tests use.
    pub fn run(&self, picture: &str) -> i32 {
        self.0.run(picture)
    }
}

impl Default for MainWindow {
    fn default() -> Self {
        Self::new()
    }
}

/// Lets the application handle what is waiting (the tests use it instead of running it).
pub fn process_events() {
    start_application();
    ffi::kubescope_ui_process_events();
}

pub(crate) fn wake() {
    ffi::kubescope_ui_wake();
}

/// Draws one of the small images the style sheet points at (`chevron`, `sort-up`,
/// `sort-down`, `close`, `check`, `divider`) in a color (`#rrggbb`) to a PNG file.
pub fn write_icon(kind: &str, color: &str, path: &std::path::Path) -> bool {
    start_application();
    path.to_str()
        .is_some_and(|path| ffi::kubescope_ui_write_icon(kind, color, path))
}

/// Applies a theme to the whole application: Fusion, the palette (Qt role names with
/// their colors) and the color of disabled text. Starts the application if it is not.
pub fn apply_palette(roles: &[(&str, String)], disabled: &str) {
    start_application();
    let flat: Vec<String> = roles
        .iter()
        .flat_map(|(role, color)| [(*role).to_string(), color.clone()])
        .collect();
    ffi::kubescope_ui_apply_palette(&flat, disabled);
}

/// Sets the style sheet of the whole application.
pub fn set_stylesheet(stylesheet: &str) {
    start_application();
    ffi::kubescope_ui_set_stylesheet(stylesheet);
}

/// The color of a palette role as `#rrggbb`; `disabled` asks for the disabled group.
pub fn palette_color(role: &str, disabled: bool) -> String {
    start_application();
    ffi::kubescope_ui_palette_color(role, disabled)
}
