use crate::artifacts::{Artifact, ArtifactResult, Source};
use serde::Deserialize;
use std::collections::HashMap;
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
    sparkle_url: Option<String>,
}

/// Where apps are installed, for everyone and for just this user.
/// Those in /System/Applications are left out, as they're part of macOS and only change when it's updated.
fn app_folders() -> Vec<PathBuf> {
    let mut folders = vec![PathBuf::from("/Applications")];
    folders.extend(std::env::home_dir().map(|home| home.join("Applications")));
    folders
}

pub fn list() -> Vec<ArtifactResult> {
    let mut paths = Vec::new();

    for folder in app_folders() {
        scan_dir(&folder, &mut paths);
    }

    paths.sort();

    let casks: HashMap<PathBuf, String> = CASKROOMS
        .iter()
        .flat_map(|caskroom| homebrew_casks(Path::new(caskroom)))
        .collect();

    let mut results = Vec::new();

    for path in &paths {
        let mut result = parse(path);
        if let (Ok(artifact), Some(cask)) = (&mut result, casks.get(path)) {
            // Homebrew never installs App Store copies, so its link must be left over from an earlier install.
            if artifact.source != Source::AppStore {
                artifact.source = Source::Homebrew;
                artifact
                    .meta
                    .insert("homebrew_cask".to_string(), cask.clone());
            }
        }
        results.push(result);
    }
    results
}

/// Maps each app installed by Homebrew to its cask, using the links Homebrew leaves behind:
/// `Caskroom/<cask>/<version>/<name>.app -> /Applications/<name>.app`
fn homebrew_casks(caskroom: &Path) -> HashMap<PathBuf, String> {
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
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect()
}

/// Finds the apps in a folder and the folders below it, but not those inside other apps.
/// Links to folders aren't followed, as they could lead anywhere, even back here.
fn scan_dir(dir: &Path, apps: &mut Vec<PathBuf>) {
    for path in read_dir(dir) {
        if path.extension().is_some_and(|extension| extension == "app") {
            apps.push(path);
        } else if path.is_dir() && !path.is_symlink() {
            scan_dir(&path, apps);
        }
    }
}

fn parse(app: &Path) -> ArtifactResult {
    let info: InfoPlist = plist::from_file(app.join("Contents/Info.plist"))
        .map_err(|e| format!("Failed to parse plist: {} due to [{e}]", app.display()))?;

    let id = info.bundle_id.ok_or("missing CFBundleIdentifier")?;
    let version = info.version.ok_or("missing CFBundleShortVersionString")?;
    let name = info
        .bundle_name
        .or(info.display_name)
        .or(info.bundle_executable)
        .ok_or("missing CFBundleName")?;

    let source = if app.join("Contents/_MASReceipt/receipt").exists() {
        Source::AppStore
    } else if info.sparkle_url.is_some() {
        Source::Sparkle
    } else {
        Source::Unknown
    };

    let mut meta = HashMap::new();
    if let Some(sparkle_url) = info.sparkle_url {
        meta.insert("sparkle_url".to_string(), sparkle_url);
    }

    Ok(Artifact {
        name,
        id,
        version,
        source,
        meta,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn homebrew_casks_are_found_by_their_link_to_the_app() {
        let caskroom =
            std::env::temp_dir().join(format!("appropos-caskroom-{}", std::process::id()));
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

        assert_eq!(
            casks,
            HashMap::from([(
                PathBuf::from("/Applications/Blender.app"),
                "blender".to_string()
            )])
        );
        assert!(missing.is_empty());
    }

    #[test]
    fn apps_are_found_at_any_depth_but_not_inside_other_apps() {
        let folder = std::env::temp_dir().join(format!("appropos-scan-{}", std::process::id()));
        let top = folder.join("Top.app");
        let deep = folder.join("Utilities/Vendor/Tools/Deep.app");
        fs::create_dir_all(top.join("Contents/Helpers/Helper.app")).unwrap();
        fs::create_dir_all(&deep).unwrap();
        symlink(&folder, folder.join("Utilities/loop")).unwrap();

        let mut apps = Vec::new();
        scan_dir(&folder, &mut apps);
        scan_dir(&folder.join("missing"), &mut apps);
        fs::remove_dir_all(&folder).unwrap();

        apps.sort();
        assert_eq!(apps, [top, deep]);
    }

    /// Creates an app in a temporary folder, returning what `parse` makes of it.
    fn parse_app(name: &str, plist_keys: &str, app_store: bool) -> Result<Artifact, String> {
        let app = std::env::temp_dir().join(format!("appropos-{}-{name}.app", std::process::id()));
        fs::create_dir_all(app.join("Contents/_MASReceipt")).unwrap();
        fs::write(
            app.join("Contents/Info.plist"),
            format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>{plist_keys}</dict></plist>"#),
        )
        .unwrap();
        if app_store {
            fs::write(app.join("Contents/_MASReceipt/receipt"), "").unwrap();
        }

        let result = parse(&app).map_err(|e| e.to_string());
        fs::remove_dir_all(&app).unwrap();
        result
    }

    const PLIST: &str = "<key>CFBundleIdentifier</key><string>com.example.app</string>\
        <key>CFBundleName</key><string>Example</string>\
        <key>CFBundleShortVersionString</key><string>2.1.0</string>";

    #[test]
    fn apps_are_read_from_their_plist() {
        let app = parse_app("plain", PLIST, false).unwrap();

        assert_eq!(app.id, "com.example.app");
        assert_eq!(app.name, "Example");
        assert_eq!(app.version, "2.1.0");
        assert_eq!(app.source, Source::Unknown);
        assert!(app.meta.is_empty());
    }

    #[test]
    fn the_source_comes_from_the_receipt_then_the_sparkle_feed() {
        let sparkle =
            format!("{PLIST}<key>SUFeedURL</key><string>https://example.com/appcast.xml</string>");

        let app = parse_app("sparkle", &sparkle, false).unwrap();
        assert_eq!(app.source, Source::Sparkle);
        assert_eq!(app.meta["sparkle_url"], "https://example.com/appcast.xml");

        assert_eq!(
            parse_app("store", &sparkle, true).unwrap().source,
            Source::AppStore
        );
    }

    #[test]
    fn apps_without_an_id_are_an_error() {
        let error = parse_app(
            "no-id",
            "<key>CFBundleName</key><string>Example</string>",
            false,
        )
        .err();

        assert_eq!(error.as_deref(), Some("missing CFBundleIdentifier"));
    }
}
