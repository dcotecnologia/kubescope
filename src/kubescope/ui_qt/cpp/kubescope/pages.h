#pragma once

#include "rust/cxx.h"

/// How many of the eight forms open on a host widget; the caller expects all of them.
int kubescope_ui_forms_that_open();

/// Starts the Qt application the tests and the window share.
void kubescope_ui_application();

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
    int set_sections(const rust::Vec<rust::String> &buttons, const rust::Vec<rust::String> &frames) const;
    /// Clicks the button of that object name; false when there is none.
    bool click(rust::Str button) const;
    /// The place of a widget in the window as `x,y,width,height`; empty when there is none.
    rust::String geometry(rust::Str name) const;
    /// Whether a widget (by object name) is not hidden: -1 when there is none.
    int visible(rust::Str name) const;
    /// The page the stack shows.
    int current_page() const;
    /// Shows the window and runs the application until it closes; with a file name in
    /// `picture` it draws the window to that file and returns instead.
    int run(rust::Str picture) const;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

std::unique_ptr<MainWindow> kubescope_ui_main_window();

/// Draws one of the small images style sheets point at (`chevron`, `sort-up`,
/// `sort-down`, `close`, `check`, `divider`) in a color, to a PNG file.
bool kubescope_ui_write_icon(rust::Str kind, rust::Str color, rust::Str path);
