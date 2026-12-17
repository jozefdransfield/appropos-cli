use std::collections::HashMap;
use serde::Serialize;

pub fn list() -> Vec<Result<BundleVersion, Box<dyn std::error::Error>>> {
    platform::list()
}


#[derive(Serialize)]
pub struct BundleVersion {
    pub name: String,
    pub id: String,
    pub version: String,
    pub source: String,
    pub meta: HashMap<String, String>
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
    let name = if words.is_empty() { name.trim().to_string() } else { words.join(" ") };

    match vendor.map(str::trim).filter(|vendor| !vendor.is_empty()) {
        Some(vendor) => format!("{name}|{vendor}"),
        None => name,
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::collections::HashMap;
    use crate::bundles::BundleVersion;
    use serde::Deserialize;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// Where Homebrew keeps its casks on Apple Silicon and Intel.
    const CASKROOMS: [&str; 2] = ["/opt/homebrew/Caskroom", "/usr/local/Caskroom"];

    #[derive(Deserialize)]
    struct InfoPlist {
        #[serde(rename = "CFBundleDisplayName")]
        display_name: Option<String>,
        #[serde(rename = "CFBundleName")]
        bundle_name: Option<String>,
        #[serde(rename = "CFBundleExecutable")]
        bundle_executable: Option<String>,
        #[serde(rename = "CFBundleIdentifier")]
        bundle_id: Option<String>,
        #[serde(rename = "CFBundleShortVersionString")]
        version: Option<String>,
        #[serde(rename = "SUFeedURL")]
        sparkle_url: Option<String>
    }

    pub fn list() -> Vec<Result<BundleVersion, Box<dyn std::error::Error>>> {
        let mut paths = Vec::new();

        scan_dir("/Applications", &mut paths, true);

        paths.sort();

        let casks: HashMap<PathBuf, String> = CASKROOMS
            .iter()
            .flat_map(|caskroom| homebrew_casks(Path::new(caskroom)))
            .collect();

        let mut results: Vec<Result<BundleVersion, Box<dyn std::error::Error>>> = Vec::new();

        for path in &paths {
            let mut result = parse(path);
            if let (Ok(bundle), Some(cask)) = (&mut result, casks.get(Path::new(path))) {
                // Homebrew never installs App Store copies, so its link must be left over from an earlier install.
                if bundle.source != "appStore" {
                    bundle.source = "homebrew".to_string();
                    bundle.meta.insert("homebrew_cask".to_string(), cask.clone());
                }
            }
            results.push(result)
        }
        results
    }

    /// Maps each app installed by Homebrew to its cask, using the links Homebrew leaves behind:
    /// `Caskroom/<cask>/<version>/<name>.app -> /Applications/<name>.app`
    pub(super) fn homebrew_casks(caskroom: &Path) -> HashMap<PathBuf, String> {
        let mut casks = HashMap::new();
        for cask in read_dir(caskroom) {
            for version in read_dir(&cask) {
                for item in read_dir(&version) {
                    if item.extension().is_some_and(|extension| extension == "app")
                        && let Ok(app) = fs::read_link(&item)
                        && let Some(name) = cask.file_name()
                    {
                        casks.insert(app, name.to_string_lossy().to_string());
                    }
                }
            }
        }
        casks
    }

    /// The paths in a folder, or nothing if it can't be read.
    fn read_dir(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
    }

    fn scan_dir(dir: &str, paths: &mut Vec<String>, read_nested: bool) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".app") {
                paths.push(entry.path().to_string_lossy().to_string());
            } else if entry.file_type().map(|t| t.is_dir() && read_nested).unwrap_or(false) {
                scan_dir(&entry.path().to_string_lossy(), paths, false);
            }
        }
    }

    pub(super) fn parse(path: &String) -> Result<BundleVersion, Box<dyn std::error::Error>> { //  e.to_string()
        let info: InfoPlist = plist::from_file(format!("{path}/Contents/Info.plist")).map_err(|e| format!("Failed to parse plist: {path} due to [{e}]"))?;

        let id = info.bundle_id.ok_or("missing CFBundleIdentifier")?;
        let version = info.version.ok_or("missing CFBundleShortVersionString")?;
        let sparkle_url = info.sparkle_url;

        let receipt = std::path::Path::new(&path).join("Contents/_MASReceipt/receipt");

        let source = String::from(if receipt.exists() { "appStore" } else if sparkle_url.is_some() { "sparkle" } else { "*" });

        let name = info.bundle_name.or(info.display_name).or(info.bundle_executable).ok_or("missing CFBundleName")?;

        let mut meta: HashMap<String, String> = HashMap::new();

        if sparkle_url.is_some() {
            meta.insert("sparkle_url".to_string(), sparkle_url.unwrap().to_string());
        }

        Ok(BundleVersion {
            name,
            id,
            version,
            source,
            meta
        })
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use crate::bundles::{windows_id, BundleVersion};
    use std::collections::{HashMap, HashSet};
    use winreg::enums::*;
    use winreg::RegKey;

    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

    pub fn list() -> Vec<Result<BundleVersion, Box<dyn std::error::Error>>> {
        let locations = [
            (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_64KEY), // 64-bit apps, all users
            (HKEY_LOCAL_MACHINE, KEY_READ | KEY_WOW64_32KEY), // 32-bit apps, all users
            (HKEY_CURRENT_USER, KEY_READ),                    // apps installed for this user only
        ];

        // The same app can be registered in more than one location.
        let mut seen = HashSet::new();

        locations
            .into_iter()
            // A location that doesn't exist has no apps.
            .filter_map(|(root, access)| RegKey::predef(root).open_subkey_with_flags(UNINSTALL, access).ok())
            .flat_map(|uninstall| {
                uninstall
                    .enum_keys()
                    .flatten()
                    .map(|key_name| parse(&uninstall, &key_name))
                    .collect::<Vec<_>>()
            })
            .filter(|result| match result {
                Ok(bundle) => seen.insert((bundle.id.clone(), bundle.version.clone())),
                Err(_) => true,
            })
            .collect()
    }

    fn parse(uninstall: &RegKey, key_name: &str) -> Result<BundleVersion, Box<dyn std::error::Error>> {
        let subkey = uninstall.open_subkey(key_name)?;

        let name: String = subkey.get_value("DisplayName")?;
        let version: String = subkey.get_value("DisplayVersion")?;
        let publisher: Option<String> = subkey.get_value("Publisher").ok();
        let id = windows_id(&name, &version, publisher.as_deref());

        let mut meta = HashMap::new();
        if let Some(publisher) = publisher {
            meta.insert("publisher".to_string(), publisher);
        }

        Ok(BundleVersion {
            name,
            id,
            version,
            source: String::from("*"),
            meta,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::platform::parse;
    use super::windows_id;

    #[test]
    fn windows_id_is_name_and_vendor_without_the_version() {
        assert_eq!(windows_id("Mozilla Firefox (x64 en-US)", "128.0", Some("Mozilla")), "Mozilla Firefox (x64 en-US)|Mozilla");
        assert_eq!(windows_id("7-Zip 24.08 (x64)", "24.08", Some("Igor Pavlov")), "7-Zip (x64)|Igor Pavlov");
        assert_eq!(windows_id("Tool v1.2 ", "1.2", Some(" ")), "Tool");
        assert_eq!(windows_id("App", "1.0", None), "App");
        assert_eq!(windows_id("2048", "2048", Some("Games")), "2048|Games");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn homebrew_casks_are_found_by_their_link_to_the_app() {
        use super::platform::homebrew_casks;
        use std::{collections::HashMap, fs, os::unix::fs::symlink, path::PathBuf};

        let caskroom = std::env::temp_dir().join(format!("apropos-caskroom-{}", std::process::id()));
        let blender = caskroom.join("blender/5.3.1");
        let ngrok = caskroom.join("ngrok/3.0"); // a command line tool, so it has no app
        fs::create_dir_all(&blender).unwrap();
        fs::create_dir_all(&ngrok).unwrap();
        fs::create_dir_all(caskroom.join("blender/.metadata")).unwrap();
        symlink("/Applications/Blender.app", blender.join("Blender.app")).unwrap();
        fs::write(ngrok.join("ngrok"), "").unwrap();

        let casks = homebrew_casks(&caskroom);
        let missing = homebrew_casks(&caskroom.join("missing"));
        fs::remove_dir_all(&caskroom).unwrap();

        assert_eq!(casks, HashMap::from([(PathBuf::from("/Applications/Blender.app"), "blender".to_string())]));
        assert!(missing.is_empty());
    }

    #[test]
    fn test_parse_plist() {
        let path = "/Applications/Adobe After Effects 2025/Adobe After Effects 2025.app/Contents/Info.plist".to_string();
        parse(&path).expect("failed to parse test plist");

        // let bundle = parse(&path).expect("failed to parse test plist");
        // assert_eq!(bundle.id, "com.example.testapp");
        // assert_eq!(bundle.name, "TestApp");
        // assert_eq!(bundle.version, "2.1.0");
        // assert_eq!(bundle.source, "sparkle");
        // assert_eq!(bundle.meta.get("sparkle_url").map(String::as_str), Some("https://example.com/appcast.xml"));
    }
}