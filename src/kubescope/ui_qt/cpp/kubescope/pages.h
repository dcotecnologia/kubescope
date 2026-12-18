#pragma once

#include "rust/cxx.h"

/// How many of the eight forms open on a host widget; the caller expects all of them.
int kubescope_ui_forms_that_open();

/// Starts the Qt application the tests and the window share.
void kubescope_ui_application();

/// Opens the main window and runs the application until it closes; with a file name in
/// `picture` it draws the window to that file and returns instead.
int kubescope_ui_run_main_window(rust::Str picture);
