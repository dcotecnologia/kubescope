#pragma once

#include "rust/cxx.h"

/// How many of the eight forms open on a host widget; the caller expects all of them.
int kubescope_ui_forms_that_open();

/// Starts the Qt application the tests and the window share.
void kubescope_ui_application();

#include <QString>
#include <memory>

class QMainWindow;

/// The window of the application: the form of the main window, filled in step by step.
class MainWindow {
public:
    MainWindow();
    ~MainWindow();

    /// The style sheet the form carries, written with the light colors.
    rust::String style_template() const;
    void set_style(rust::Str stylesheet) const;
    /// Gives the button of that object name the line icon of a shape, in the colors for its
    /// resting and its checked state; false when there is no such button.
    bool set_icon(rust::Str button, rust::Str shape, rust::Str off, rust::Str on) const;
    /// Makes each button of `buttons` (by object name) open the page of `pages` in the stack
    /// and be the only one checked; returns how many were found.
    int set_navigation(const rust::Vec<rust::String> &buttons, const rust::Vec<int> &pages) const;
    /// Makes each button of `buttons` fold or unfold the frame of `frames` of the same
    /// position; the frames start folded. Returns how many pairs were found.
    bool add_extension_entry(rust::Str section, rust::Str group, rust::Str title, rust::Str id) const;
    bool set_info_grid(rust::Str name, const rust::Vec<rust::String> &titles, const rust::Vec<rust::String> &values,
                       const rust::Vec<int> &spans) const;
    bool set_row_actions(const rust::Vec<rust::String> &ids, const rust::Vec<rust::String> &labels) const;
    int enable_pin_menus() const;
    bool set_pins(const rust::Vec<rust::String> &keys, const rust::Vec<rust::String> &titles,
                  const rust::Vec<rust::String> &buttons) const;
    bool add_chat_panel(rust::Str title) const;
    bool show_chat_answer(rust::Str text, bool failed) const;
    bool set_extension_visible(rust::Str id, bool shown) const;
    int set_sections(const rust::Vec<rust::String> &buttons, const rust::Vec<rust::String> &frames) const;
    /// Clicks the button of that object name; false when there is none.
    bool click(rust::Str button) const;
    /// The place of a widget in the window as `x,y,width,height`; empty when there is none.
    rust::String geometry(rust::Str name) const;
    /// Whether a widget (by object name) is not hidden: -1 when there is none.
    int visible(rust::Str name) const;
    /// Sets the text of a label or a button (by object name); false when there is none.
    bool set_text(rust::Str name, rust::Str text) const;
    /// Fills a progress bar (percent 0-100) and marks how full it is (`level` styles it).
    bool set_bar(rust::Str name, int percent, rust::Str level) const;
    /// Replaces the entries of a combo box and selects `selected` when it is among them.
    bool set_choices(rust::Str name, const rust::Vec<rust::String> &choices, rust::Str selected) const;
    /// Reports to Rust what the person does: a click on a refresh button (`refresh`, the
    /// button) and a choice in the context box (`context`, the name).
    void watch_events() const;
    /// Shows a picture (a file) in a label, as the logo of the top bar.
    bool set_picture(rust::Str name, rust::Str path, int width) const;
    /// Shows or hides a widget (by object name).
    bool set_visible(rust::Str name, bool visible) const;
    /// The colors and motion of the loading bars of the tables.
    void set_shimmer(rust::Str accent, rust::Str bars, rust::Str words, bool animated) const;
    /// Grey bars with a band of light stand where the rows of a table will be while it loads.
    /// The width of the side menu (0 for the usual one) and whether it is hidden; `animated` says
    /// whether it slides.
    void set_sidebar(int width, bool collapsed, bool animated) const;
    /// Shows a page of the stack, and names the tab of a tab widget on it.
    bool show_page(int page, rust::Str tabs, int tab, rust::Str tab_title) const;
    /// The keys the rows of the next table fill carry, one for each row, in the order given.
    void set_row_keys(const rust::Vec<rust::String> &keys) const;
    /// The button spins while the work it started runs; when it ends well it turns green with a tick.
    void set_busy(rust::Str name, bool busy, bool ok) const;
    bool set_loading(rust::Str name, bool loading) const;
    /// Says in the middle of an empty table why it has no row; empty text takes it away.
    bool set_empty_message(rust::Str name, rust::Str message) const;
    bool is_loading(rust::Str name) const;
    /// Fills a table from `cells`, row after row; `check_column` holds a box ("1" is checked) and
    /// the columns whose bit is set in `read_only` cannot be edited.
    bool set_table(rust::Str name, const rust::Vec<rust::String> &cells, int columns, int check_column,
                   int read_only) const;
    /// Sets the columns of a table and what their headers say.
    /// Hides the rows of a table where no cell holds the words; the rows that stay, -1 without table.
    int filter_table(rust::Str name, rust::Str words) const;
    bool set_headers(rust::Str name, const rust::Vec<rust::String> &labels) const;
    rust::String table_cell(rust::Str name, int row, int column) const;
    int table_rows(rust::Str name) const;
    bool set_list(rust::Str name, const rust::Vec<rust::String> &items) const;
    rust::Vec<rust::String> list_items(rust::Str name) const;
    /// Sets the state of the dot beside the context box (`unknown`, `ok`, `error`, `auth`).
    void set_health(rust::Str state, rust::Str tooltip) const;
    /// The arrows of the entries that fold a section, in a color.
    void set_chevron_color(rust::Str color) const;
    /// Whether a section of the menu is open or opening: -1 when there is no such frame.
    int section_open(rust::Str frame) const;
    /// The badge in the footer: the name of the access, its color (`#rrggbb`), whether the
    /// padlock is open, and the tip.
    void set_access(rust::Str text, rust::Str tone, bool unlocked, rust::Str tip) const;
    /// Draws the title bar of the window here (true), with its own controls, or leaves it
    /// to the system (false).
    void set_custom_frame(bool custom) const;
    bool custom_frame() const;
    /// Checks or unchecks a check box (by object name; `page/name` for one of a page).
    bool set_checked(rust::Str name, bool checked) const;
    /// 1 when the check box is checked, 0 when not, -1 when there is none.
    int is_checked(rust::Str name) const;
    /// Replaces the entries of a combo box: the labels shown and the value each stands for;
    /// the entry whose value is `selected` is chosen (the first when none is).
    bool set_combo(rust::Str name, const rust::Vec<rust::String> &labels, const rust::Vec<rust::String> &values,
                   rust::Str selected) const;
    /// The value of the entry a combo box shows; empty when there is none.
    rust::String combo_value(rust::Str name) const;
    /// The page the stack shows.
    int current_page() const;
    /// Shows the window and runs the application until it closes; with a file name in
    /// `picture` it draws the window to that file and returns instead.
    int run(rust::Str picture) const;

private:
    struct Impl;
    class LoadingShimmer *shimmer_of(const QString &name) const;
    std::unique_ptr<Impl> impl_;
};

std::unique_ptr<MainWindow> kubescope_ui_main_window();

/// Draws one of the small images style sheets point at (`chevron`, `sort-up`,
/// `sort-down`, `close`, `check`, `divider`) in a color, to a PNG file.
bool kubescope_ui_write_icon(rust::Str kind, rust::Str color, rust::Str path);

/// Asks the window to run what the other threads posted; callable from any thread.
void kubescope_ui_wake();

/// Handles the events that are waiting, without running the application until it closes.
void kubescope_ui_process_events();
