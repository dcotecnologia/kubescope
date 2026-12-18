#pragma once

#include "rust/cxx.h"

/// Switches the application to Fusion, installs the pointing-hand filter on buttons and
/// sets the palette: `roles` is the Qt role names and their colors, flat and in pairs
/// (`Window`, `#f7f7fa`, ...); `disabled` is the color of disabled text.
void kubescope_ui_apply_palette(const rust::Vec<rust::String> &roles, rust::Str disabled);

/// Sets the style sheet of the whole application.
void kubescope_ui_set_stylesheet(rust::Str stylesheet);

/// The color of a palette role (by its Qt name) as `#rrggbb`, for the tests.
rust::String kubescope_ui_palette_color(rust::Str role, bool disabled);
