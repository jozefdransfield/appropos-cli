use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::error::Error;
use std::fmt;

#[cfg(target_os = "macos")]
#[path = "artifacts/macos.rs"]
mod platform;

#[cfg(target_os = "windows")]
#[path = "artifacts/windows.rs"]
mod platform;

/// An installed app, or why it couldn't be read.
pub type ArtifactResult = Result<Artifact, Box<dyn Error>>;

/// Every app installed on this computer.
pub fn list() -> Vec<ArtifactResult> {
    platform::list()
}

#[derive(Serialize)]
pub struct Artifact {
    pub name: String,
    pub id: String,
    pub version: String,
    pub source: Source,
    pub meta: HashMap<String, String>,
}

/// Where an app was installed from.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    AppStore,
    Homebrew,
    Sparkle,
    #[serde(rename = "*")]
    Unknown,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.serialize(f)
    }
}

/// Windows has no stable app identifier, so one is built as `name|vendor`.
/// The app's own version is dropped from the name ("7-Zip 24.08 (x64)"), as the id must survive updates.
#[cfg(any(target_os = "windows", test))]
fn windows_id(name: &str, version: &str, vendor: Option<&str>) -> String {
    let words: Vec<&str> = name
        .split_whitespace()
        .filter(|word| {
            let word = word.trim_matches(['(', ')']);
            word != version && word.strip_prefix('v') != Some(version)
        })
        .collect();
    let name = if words.is_empty() {
        name.trim().to_string()
    } else {
        words.join(" ")
    };

    match vendor.map(str::trim).filter(|vendor| !vendor.is_empty()) {
        Some(vendor) => format!("{name}|{vendor}"),
        None => name,
    }
}

#[cfg(test)]
mod tests {
    use super::windows_id;

    #[test]
    fn windows_id_is_name_and_vendor_without_the_version() {
        assert_eq!(
            windows_id("Mozilla Firefox (x64 en-US)", "128.0", Some("Mozilla")),
            "Mozilla Firefox (x64 en-US)|Mozilla"
        );
        assert_eq!(
            windows_id("7-Zip 24.08 (x64)", "24.08", Some("Igor Pavlov")),
            "7-Zip (x64)|Igor Pavlov"
        );
        assert_eq!(windows_id("Tool v1.2 ", "1.2", Some(" ")), "Tool");
        assert_eq!(windows_id("App", "1.0", None), "App");
        assert_eq!(windows_id("2048", "2048", Some("Games")), "2048|Games");
    }
}
