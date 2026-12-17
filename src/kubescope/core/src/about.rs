//! About the app: its version and its addresses, ported from `kubescope.about`.

/// The version of the app, the one of the crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const PROJECT_URL: &str = "https://github.com/dcotecnologia/kubescope";
pub const COMPANY_URL: &str = "https://dcotecnologia.com";
pub const SPONSOR_URL: &str = "https://github.com/sponsors/danilogco";
pub const LICENSE_URL: &str = "https://github.com/dcotecnologia/kubescope/blob/main/LICENSE";

/// The social profiles of the company: the name, the address and the icon
/// (`assets/social/<icon>.png`, a mask the theme colors).
pub const SOCIAL: [(&str, &str, &str); 4] = [
    ("X", "https://x.com/dcotecnologia", "x"),
    (
        "Instagram",
        "https://www.instagram.com/dcotecnologia/",
        "instagram",
    ),
    (
        "Facebook",
        "https://www.facebook.com/dcotecnologia/",
        "facebook",
    ),
    (
        "LinkedIn",
        "https://www.linkedin.com/company/86377820/",
        "linkedin",
    ),
];
