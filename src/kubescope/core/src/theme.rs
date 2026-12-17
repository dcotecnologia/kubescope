//! Themes: the built-in Light and Dark, and the ones people make themselves,
//! ported from `kubescope.theme`.
//!
//! The light colors are the source of truth: the style sheet and the code
//! spell them out. A theme maps each light color to the color to draw
//! instead. The light colors are grouped into named roles, and a custom theme
//! is a JSON file in the themes folder that starts from a base theme and
//! replaces the roles it lists. What needs Qt (the palette object, the cursor
//! of the buttons) stays for the UI layer: [`Themes::palette`] gives it the
//! colors to set.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::paths::config_directory;

pub const LIGHT: &str = "light";
pub const DARK: &str = "dark";
pub const DEFAULT_THEME: &str = DARK;
pub const WHITE: &str = "#ffffff";
/// White drawn as text (on the top bar and the accent buttons) is its own role.
pub const ON_ACCENT: &str = "on_accent";

/// Each role and the light colors it covers. A custom theme gives one color per
/// role, so every light color in a role becomes that one color.
pub const ROLES: &[(&str, &[&str])] = &[
    ("page", &["#f7f7fa"]),
    ("surface", &[WHITE]),
    ("surface_alt", &["#f3f4f7", "#fbfbfc", "#f6f6fa"]),
    ("track", &["#eceef3", "#e8eaee"]),
    (
        "border",
        &[
            "#e1e3e9", "#e6e7ed", "#e4e5eb", "#dfe2e9", "#e8e9ee", "#d9dce4",
        ],
    ),
    ("topbar", &["#06234a"]),
    ("topbar_brand", &["#123764"]),
    ("topbar_field", &["#0d315d"]),
    ("topbar_border", &["#2d5077"]),
    ("topbar_selection", &["#1f4f87"]),
    ("topbar_text", &["#b8c7dc", "#d2deec"]),
    ("text", &["#20232a", "#242a33", "#17191e", "#28213f"]),
    ("title", &["#16375f"]),
    ("muted", &["#4f5966", "#535d69", "#4d5866", "#3c4149"]),
    ("subtle", &["#6b7380", "#7b8089", "#8a919c"]),
    ("accent", &["#3220a0"]),
    ("accent_strong", &["#3020a5"]),
    ("accent_hover", &["#4030b8"]),
    ("accent_disabled", &["#6c5fc4"]),
    ("focus", &["#6252b5"]),
    ("badge_text", &["#4d35a8"]),
    ("accent_soft", &["#eee9f7", "#f0edfa", "#f3f1f9"]),
    ("selection", &["#d9d3f2"]),
    ("accent_border", &["#b9b3dc", "#a9a0d6"]),
    ("good", &["#176b58"]),
    ("good_bg", &["#e5f4eb"]),
    ("warning", &["#985415"]),
    ("warning_bg", &["#fff2de"]),
    ("bad", &["#a33d45"]),
    ("bad_bg", &["#fce9ea"]),
    ("idle", &["#505963"]),
    ("idle_bg", &["#eff1f3"]),
    ("problem_row", &["#fbe4e4"]),
    ("young_row", &["#e2f5e8"]),
    ("chunk_warning", &["#d58a2b"]),
    ("chunk_high", &["#c9484f"]),
    ("bar_ok", &["#3d9a6d"]),
    ("bar_warning", &["#e0a030"]),
    ("bar_bad", &["#d05560"]),
];

/// The themes the app used to copy to the themes folder, which are now the
/// extension kubescope-themes, with the sha256 of the file that was copied.
pub const LEGACY_THEMES: &[(&str, &str)] = &[
    (
        "abyss",
        "7553fb9879a919adf2de1f2b0c1ac9a7adc8003889af5a057bc59a3792fe6627",
    ),
    (
        "dark-modern",
        "66764da724098b1feaaed19eaff6f60be7de69087f89a14e7202fc290bdb0a36",
    ),
    (
        "high-contrast",
        "30752e5beb06dfe3485e6ab611fd3a4cad3729735722222ce2470d60b810c3bf",
    ),
    (
        "light-modern",
        "831a23241f0e1cf16f4ae4f9986822121d5a07455dd47206ad2193ebf1d82029",
    ),
    (
        "macos-dark",
        "b5cf3fa1fc83e83e8834f63b070859b05807a92db7a31deb1ad7b36263204560",
    ),
    (
        "macos-light",
        "44217060907953bffe9d1e5bdc8355490693d6de4a9b28e02e04116fc8293922",
    ),
    (
        "midnight",
        "6370a720d84d315428109b0743dcca5ff076567610342f6c9ffa444c43dff088",
    ),
    (
        "monokai",
        "4284f99a07c25c2381a5613fa1f1bcef897b297455cdab0ca51c7f782b49b628",
    ),
    (
        "quiet-light",
        "9d85ad99b9cb98e587fa17bdd3ca2c27ac961529a37f5d4cc5b99fd23ed8769c",
    ),
    (
        "sepia",
        "8adc32095723fe932855e1b7bf492ab714b23f1120ae2d36c738c810c4ef474c",
    ),
    (
        "solarized-dark",
        "8c20d4a7885610b240644a13e16b599ca81e2fe39010fc835c598b5f907f0f49",
    ),
    (
        "solarized-light",
        "a5968de8629301c8a1dd0dd9191f4f86b99372d8b7092abc350a06b69fe74766",
    ),
    (
        "tomorrow-night-blue",
        "3d2673b8bdfbb9cb48c595bf56f42d813771c2d49c55fd9169814c1f72706c70",
    ),
];

fn light_colors_of(role: &str) -> Option<&'static [&'static str]> {
    ROLES
        .iter()
        .find(|(name, _)| *name == role)
        .map(|(_, c)| *c)
}

fn is_token(token: &str) -> bool {
    token == ON_ACCENT || light_colors_of(token).is_some()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub id: String,
    pub name: String,
    /// The built-in theme this one starts from.
    pub base: String,
    /// Light color -> the color to draw instead.
    pub colors: BTreeMap<String, String>,
    pub on_accent: String,
    pub builtin: bool,
    /// Light color -> opacity, 0 to 1.
    pub opacity: BTreeMap<String, f64>,
}

fn valid_color(value: &Value) -> Option<&str> {
    let text = value.as_str()?;
    let digits = text.strip_prefix('#')?;
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit())).then_some(text)
}

/// The opacity of each light color from a theme's `opacity` object.
fn parse_opacity(opacities: &Value) -> Result<BTreeMap<String, f64>, String> {
    let Some(opacities) = opacities.as_object() else {
        return Err("opacity must be an object".into());
    };
    let mut opacity = BTreeMap::new();
    for (role, value) in opacities {
        let number = value.as_f64().filter(|v| (0.0..=1.0).contains(v));
        let (Some(number), Some(colors)) = (number, light_colors_of(role)) else {
            return Err(format!("bad opacity for {}", python_repr(role)));
        };
        for color in colors {
            opacity.insert((*color).to_string(), number);
        }
    }
    Ok(opacity)
}

/// `repr()` of a string, as Python writes it in the error messages.
fn python_repr(text: &str) -> String {
    if text.contains('\'') && !text.contains('"') {
        format!("\"{text}\"")
    } else {
        format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

fn load_builtin(bundled: &Path, id: &str) -> Result<Theme, String> {
    let text = std::fs::read_to_string(bundled.join(format!("{id}.json")))
        .map_err(|e| format!("the theme {id}: {e}"))?;
    let document: Value =
        serde_json::from_str(&text).map_err(|e| format!("the theme {id}: {e}"))?;
    let palette = document.get("palette").and_then(Value::as_object);
    let colors = palette
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
        .collect();
    Ok(Theme {
        id: id.into(),
        name: document["name"].as_str().unwrap_or(id).into(),
        base: id.into(),
        colors,
        on_accent: WHITE.into(),
        builtin: true,
        opacity: match document.get("opacity") {
            Some(value) => parse_opacity(value)?,
            None => BTreeMap::new(),
        },
    })
}

fn files_named_json(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    paths
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

/// Python's `round()` of a float to 2 decimals: the exact decimal value of the
/// float, rounded half to even.
fn round2(value: f64) -> f64 {
    format!("{value:.2}").parse().unwrap_or(value)
}

/// `str.casefold()` for the letters that differ from `to_lowercase()`.
fn casefold(text: &str) -> String {
    text.to_lowercase().replace('ß', "ss").replace('ſ', "s")
}

pub fn slugify(name: &str) -> String {
    static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new("[^a-z0-9]+").unwrap());
    let folded = casefold(name);
    let slug = NOT_WORD.replace_all(&folded, "-");
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "theme".into()
    } else {
        slug.into()
    }
}

/// What Python's `json.dumps(..., indent=4, sort_keys=True)` writes: four
/// spaces and every character outside ASCII as `\uXXXX`.
fn dumps(document: &Value) -> String {
    let mut buffer = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, formatter);
    serde::Serialize::serialize(document, &mut serializer).expect("a JSON value serializes");
    let text = String::from_utf8(buffer).expect("JSON is UTF-8");
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if (character as u32) < 0x7f {
            escaped.push(character);
        } else {
            let mut units = [0u16; 2];
            for unit in character.encode_utf16(&mut units) {
                escaped.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    escaped
}

fn put(list: &mut Vec<(String, Theme)>, id: String, theme: Theme) {
    match list.iter_mut().find(|(k, _)| *k == id) {
        Some(slot) => slot.1 = theme,
        None => list.push((id, theme)),
    }
}

/// The themes of the app: the two built in, the ones of the person and the ones
/// the extensions offer, and the one in use.
pub struct Themes {
    bundled: PathBuf,
    user: PathBuf,
    light: Theme,
    dark: Theme,
    active: Theme,
    custom: BTreeMap<String, Theme>,
    contributed: Vec<(String, Theme)>,
    /// What was skipped and why, as the Python app logs it.
    pub warnings: Vec<String>,
}

impl Themes {
    /// The themes of the app with the files it ships in `bundled` and the
    /// themes folder of the person in the config folder.
    pub fn new(bundled: &Path) -> Result<Self, String> {
        Self::in_folders(bundled, &config_directory().join("themes"))
    }

    pub fn in_folders(bundled: &Path, user: &Path) -> Result<Self, String> {
        let light = load_builtin(bundled, LIGHT)?;
        let dark = load_builtin(bundled, DARK)?;
        Ok(Self {
            bundled: bundled.into(),
            user: user.into(),
            active: dark.clone(),
            light,
            dark,
            custom: BTreeMap::new(),
            contributed: Vec::new(),
            warnings: Vec::new(),
        })
    }

    pub fn themes_directory(&self) -> &Path {
        &self.user
    }

    pub fn light(&self) -> &Theme {
        &self.light
    }

    pub fn dark(&self) -> &Theme {
        &self.dark
    }

    /// White as a background or border, in Dark.
    pub fn surface(&self) -> &str {
        &self.dark.colors[WHITE]
    }

    fn builtin(&self, id: &str) -> Option<&Theme> {
        match id {
            LIGHT => Some(&self.light),
            DARK => Some(&self.dark),
            _ => None,
        }
    }

    /// Build a custom theme from its JSON document. Roles it does not list keep
    /// their base color; an optional `opacity` object gives a role an opacity
    /// from 0 (clear) to 1 (solid).
    pub fn parse_theme(&self, id: &str, document: &Value) -> Result<Theme, String> {
        let name = document.get("name").and_then(Value::as_str);
        let (Some(object), Some(name)) = (document.as_object(), name) else {
            return Err("a theme needs a name".into());
        };
        let base = object.get("base").cloned().unwrap_or_else(|| json!(LIGHT));
        let Some(base_theme) = base.as_str().and_then(|b| self.builtin(b)) else {
            let shown = base.as_str().map_or_else(|| base.to_string(), python_repr);
            return Err(format!("unknown base theme {shown}"));
        };
        let empty = Value::Object(Map::new());
        let chosen = object.get("colors").unwrap_or(&empty);
        let Some(chosen) = chosen.as_object() else {
            return Err("colors must be an object".into());
        };
        let opacity = parse_opacity(object.get("opacity").unwrap_or(&empty))?;
        let mut colors = base_theme.colors.clone();
        let mut on_accent = WHITE.to_string();
        for (token, value) in chosen {
            let color = valid_color(value).filter(|_| is_token(token));
            let Some(color) = color else {
                return Err(format!("bad color for {}", python_repr(token)));
            };
            if token == ON_ACCENT {
                on_accent = color.to_lowercase();
                continue;
            }
            for light in light_colors_of(token).unwrap_or_default() {
                colors.insert((*light).to_string(), color.to_lowercase());
            }
        }
        let name = name.trim();
        Ok(Theme {
            id: id.into(),
            name: if name.is_empty() {
                id.into()
            } else {
                name.into()
            },
            base: base_theme.id.clone(),
            colors,
            on_accent,
            builtin: false,
            opacity,
        })
    }

    fn parse_file(&self, path: &Path) -> Result<Theme, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let document: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        self.parse_theme(&stem(path), &document)
    }

    /// Make sure the themes that came with the app are in the themes folder.
    /// Each one whose file is missing is copied again; a file that is there is
    /// never overwritten, so edits are kept. Light and Dark are built in and
    /// are not copied. Returns the ids copied now.
    pub fn install_bundled_themes(&mut self, source: Option<&Path>) -> Vec<String> {
        let source = source.unwrap_or(&self.bundled).to_path_buf();
        let mut added = Vec::new();
        for path in files_named_json(&source) {
            let id = stem(&path);
            let target = self.user.join(path.file_name().unwrap_or_default());
            if self.builtin(&id).is_some() || target.exists() {
                continue;
            }
            let copied = self.parse_file(&path).and_then(|_| {
                std::fs::create_dir_all(&self.user)
                    .and_then(|()| std::fs::copy(&path, &target))
                    .map_err(|e| e.to_string())
            });
            match copied {
                Ok(_) => added.push(id),
                Err(error) => self.warnings.push(format!(
                    "Skipping bundled theme {}: {error}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )),
            }
        }
        added
    }

    /// Delete the copies of the themes that became an extension, so that they
    /// show only while the extension is installed. Only a file that is exactly
    /// what the app copied goes. Returns the ids removed.
    pub fn remove_legacy_copies(&self) -> Vec<String> {
        self.remove_copies_of(LEGACY_THEMES)
    }

    pub fn remove_copies_of(&self, legacy: &[(&str, &str)]) -> Vec<String> {
        let mut removed = Vec::new();
        for (id, digest) in legacy {
            let path = self.user.join(format!("{id}.json"));
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let found: String = Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            if found == *digest && std::fs::remove_file(&path).is_ok() {
                removed.push((*id).to_string());
            }
        }
        removed
    }

    /// Read every theme file; a damaged one is skipped and noted in `warnings`.
    pub fn load_custom_themes(&mut self) -> BTreeMap<String, Theme> {
        let mut themes = BTreeMap::new();
        for path in files_named_json(&self.user) {
            match self.parse_file(&path) {
                Ok(theme) => {
                    themes.insert(stem(&path), theme);
                }
                Err(error) => self.warnings.push(format!(
                    "Skipping theme {}: {error}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )),
            }
        }
        themes
    }

    /// Take the themes the running extensions offer, as (id, document): the
    /// ones that are not valid are skipped; what was there is replaced. A theme
    /// of the person with the same id wins.
    pub fn set_contributed_themes(&mut self, offered: &[(String, Value)]) {
        let mut found = Vec::new();
        for (id, document) in offered {
            if self.builtin(id).is_some() {
                self.warnings
                    .push(format!("An extension offers {id}, which is built in"));
                continue;
            }
            match self.parse_theme(id, document) {
                Ok(theme) => put(&mut found, id.clone(), theme),
                Err(error) => self
                    .warnings
                    .push(format!("Skipping the theme {id} of an extension: {error}")),
            }
        }
        self.contributed = found;
    }

    /// Whether an extension offers the theme.
    pub fn is_contributed(&self, id: &str) -> bool {
        self.contributed.iter().any(|(k, _)| k == id)
    }

    /// The built-in themes, then the custom ones and the ones the extensions
    /// offer, by name.
    pub fn available_themes(&mut self) -> Vec<Theme> {
        let mut chosen = self.contributed.clone();
        for (id, theme) in self.load_custom_themes() {
            if self.builtin(&id).is_none() {
                put(&mut chosen, id, theme);
            }
        }
        chosen.sort_by_key(|(_, theme)| casefold(&theme.name));
        let mut all = vec![self.light.clone(), self.dark.clone()];
        all.extend(chosen.into_iter().map(|(_, theme)| theme));
        all
    }

    /// The ids of the themes that come with the app, Light and Dark included.
    pub fn bundled_theme_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = files_named_json(&self.bundled)
            .iter()
            .map(|p| stem(p))
            .collect();
        ids.sort();
        ids
    }

    /// Only the themes the person made: the ones that come with the app stay.
    pub fn can_delete_theme(&self, id: &str) -> bool {
        self.builtin(id).is_none()
            && !self.bundled_theme_ids().iter().any(|b| b == id)
            && !self.is_contributed(id)
    }

    /// Remove the file of a theme the person made.
    pub fn delete_custom_theme(&self, id: &str) -> Result<(), String> {
        if !self.can_delete_theme(id) {
            return Err(format!(
                "The {id} theme comes with the app and cannot be deleted"
            ));
        }
        match std::fs::remove_file(self.user.join(format!("{id}.json"))) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    /// The color of every role under a theme, for showing and editing.
    pub fn theme_tokens(theme: &Theme) -> Vec<(String, String)> {
        let mut tokens: Vec<(String, String)> = ROLES
            .iter()
            .map(|(role, colors)| {
                let shown = theme
                    .colors
                    .get(colors[0])
                    .map_or(colors[0], String::as_str);
                ((*role).to_string(), shown.to_string())
            })
            .collect();
        tokens.push((ON_ACCENT.into(), theme.on_accent.clone()));
        tokens
    }

    /// The opacity of each role, 1 when solid.
    pub fn theme_opacity(theme: &Theme) -> Vec<(String, f64)> {
        ROLES
            .iter()
            .map(|(role, colors)| {
                (
                    (*role).to_string(),
                    theme.opacity.get(colors[0]).copied().unwrap_or(1.0),
                )
            })
            .collect()
    }

    /// Write a theme file (a new one, or `theme_id` replaced) and return it.
    /// Only the roles that differ from the base are stored; `opacity` gives
    /// the opacity of each role (solid ones are not stored).
    pub fn save_custom_theme(
        &self,
        name: &str,
        base: &str,
        tokens: &[(String, String)],
        theme_id: Option<&str>,
        opacity: Option<&[(String, f64)]>,
    ) -> Result<Theme, String> {
        let base_theme = self
            .builtin(base)
            .ok_or_else(|| format!("unknown base theme {}", python_repr(base)))?;
        let base_tokens: BTreeMap<String, String> =
            Self::theme_tokens(base_theme).into_iter().collect();
        let mut changed = BTreeMap::new();
        for (token, color) in tokens {
            let color = color.to_lowercase();
            let Some(original) = base_tokens.get(token) else {
                return Err(format!("unknown token {}", python_repr(token)));
            };
            if &color != original {
                changed.insert(token.clone(), json!(color));
            }
        }
        let theme_id = match theme_id {
            Some(id) => id.to_string(),
            None => {
                let mut taken: Vec<String> = vec![LIGHT.into(), DARK.into()];
                taken.extend(files_named_json(&self.user).iter().map(|p| stem(p)));
                let slug = slugify(name);
                let (mut id, mut number) = (slug.clone(), 1);
                while taken.contains(&id) {
                    number += 1;
                    id = format!("{slug}-{number}");
                }
                id
            }
        };
        let mut document = Map::new();
        document.insert("base".into(), json!(base));
        document.insert(
            "colors".into(),
            Value::Object(changed.into_iter().collect()),
        );
        document.insert("name".into(), json!(name.trim()));
        if let Some(opacity) = opacity {
            let translucent: BTreeMap<String, Value> = opacity
                .iter()
                .filter(|(_, v)| *v < 1.0)
                .map(|(role, v)| (role.clone(), json!(round2(*v))))
                .collect();
            if !translucent.is_empty() {
                document.insert(
                    "opacity".into(),
                    Value::Object(translucent.into_iter().collect()),
                );
            }
        }
        let document = Value::Object(document);
        std::fs::create_dir_all(&self.user).map_err(|e| e.to_string())?;
        std::fs::write(
            self.user.join(format!("{theme_id}.json")),
            dumps(&document) + "\n",
        )
        .map_err(|e| e.to_string())?;
        self.parse_theme(&theme_id, &document)
    }

    pub fn active_theme(&self) -> &str {
        &self.active.id
    }

    pub fn active(&self) -> &Theme {
        &self.active
    }

    /// Make a theme the active one; an unknown name means the default.
    pub fn set_theme(&mut self, name: &str) {
        self.custom = if self.builtin(name).is_none() {
            self.load_custom_themes()
        } else {
            BTreeMap::new()
        };
        let found = self
            .builtin(name)
            .or_else(|| self.custom.get(name))
            .or_else(|| {
                self.contributed
                    .iter()
                    .find(|(k, _)| k == name)
                    .map(|(_, t)| t)
            })
            .or_else(|| self.builtin(DEFAULT_THEME));
        self.active = found.cloned().unwrap_or_else(|| self.dark.clone());
    }

    /// The color to use under the active theme. `text` marks a color that is
    /// drawn as text, so white follows the on-accent color of the theme there.
    pub fn themed(&self, color: &str, text: bool) -> String {
        let key = color.to_lowercase();
        if key == WHITE && text {
            return self.active.on_accent.clone();
        }
        self.active
            .colors
            .get(&key)
            .cloned()
            .unwrap_or_else(|| color.to_string())
    }

    /// Whether the active theme draws something translucent, so the window must
    /// let the desktop show through.
    pub fn translucent(&self) -> bool {
        self.active.opacity.values().any(|v| *v < 1.0)
    }

    /// Recolor a style sheet written with the light colors.
    pub fn themed_stylesheet(&self, stylesheet: &str) -> String {
        static DECLARATION: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"([a-z-]+)(\s*:\s*)([^;{}]*)").unwrap());
        static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#[0-9a-fA-F]{6}\b").unwrap());
        DECLARATION
            .replace_all(stylesheet, |found: &Captures| {
                let property = &found[1];
                let text = property == "color" || property == "selection-color";
                let recolored = HEX.replace_all(&found[3], |hit: &Captures| {
                    let color = self.themed(&hit[0], text);
                    let key = hit[0].to_lowercase();
                    let alpha = if text && key == WHITE {
                        1.0
                    } else {
                        self.active.opacity.get(&key).copied().unwrap_or(1.0)
                    };
                    if alpha < 1.0 {
                        let channel = |at: usize| {
                            color
                                .get(at..at + 2)
                                .and_then(|h| u8::from_str_radix(h, 16).ok())
                                .unwrap_or(0)
                        };
                        return format!(
                            "rgba({}, {}, {}, {})",
                            channel(1),
                            channel(3),
                            channel(5),
                            (alpha * 255.0).round_ties_even() as i64
                        );
                    }
                    color
                });
                format!("{property}{}{recolored}", &found[2])
            })
            .into_owned()
    }

    /// The colors of the palette of the application, as (Qt role, color), and
    /// the one of the text that is disabled.
    pub fn palette(&self) -> (Vec<(&'static str, String)>, String) {
        let roles = [
            ("Window", "#f7f7fa", false),
            ("WindowText", "#20232a", false),
            ("Base", WHITE, false),
            ("AlternateBase", "#f3f4f7", false),
            ("Text", "#20232a", false),
            ("Button", WHITE, false),
            ("ButtonText", "#20232a", false),
            ("ToolTipBase", WHITE, false),
            ("ToolTipText", "#20232a", false),
            ("PlaceholderText", "#7b8089", false),
            ("Highlight", "#6252b5", false),
            ("HighlightedText", WHITE, true),
            ("Link", "#3220a0", false),
        ];
        let colors = roles
            .iter()
            .map(|(role, color, text)| (*role, self.themed(color, *text)))
            .collect();
        (colors, self.themed("#8a919c", false))
    }
}

/// The sizes of the text of a style sheet, `percent` of what they are; the
/// least height of a control grows with the text (when it grows) so it still
/// fits.
pub fn scale_stylesheet(stylesheet: &str, percent: i64) -> String {
    static FONT_SIZE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(font-size:\s*)(\d+)(px)").unwrap());
    static MIN_HEIGHT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(min-height:\s*)(\d+)(px)").unwrap());
    if percent == 100 {
        return stylesheet.to_string();
    }
    let scaled = |found: &Captures| match found[2].parse::<i64>() {
        Ok(size) => {
            let value = ((size * percent) as f64 / 100.0).round_ties_even() as i64;
            format!("{}{}{}", &found[1], value.max(1), &found[3])
        }
        Err(_) => found[0].to_string(),
    };
    let sheet = FONT_SIZE.replace_all(stylesheet, scaled).into_owned();
    if percent > 100 {
        MIN_HEIGHT.replace_all(&sheet, scaled).into_owned()
    } else {
        sheet
    }
}
