//! What the app is called on this branch. The Rust port is installed beside the
//! Python app it replaces, so it has its own name, its own command and its own
//! folder for settings, logs and keys: nothing it writes is read by the other.

/// The name the person sees.
pub const NAME: &str = "Kubescope Next";
/// The command on the terminal and the name of the folders and files it keeps.
pub const COMMAND: &str = "kubescope-next";
