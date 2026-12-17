//! Where the app keeps its files: the folder comes from the SDK, and the app adds
//! the folders and files of its own.

use std::path::{Path, PathBuf};

pub use kubescope_sdk::paths::{CONFIG_DIR_ENV, config_directory, config_directory_in};

/// The folder of the logs.
pub fn log_directory() -> PathBuf {
    config_directory().join("logs")
}

/// The file of the settings inside a config folder.
pub fn settings_file(config: &Path) -> PathBuf {
    config.join("settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_the_one_of_the_app() {
        assert_eq!(kubescope_sdk::paths::APP_FOLDER, crate::app::COMMAND);
        assert!(log_directory().ends_with("logs"));
        assert_eq!(
            settings_file(Path::new("/x")),
            PathBuf::from("/x/settings.json")
        );
    }
}
