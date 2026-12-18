use crate::artifacts::{Artifact, ArtifactResult, Source, windows_id};
use std::collections::{HashMap, HashSet};
use winreg::RegKey;
use winreg::enums::*;

const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

pub fn list() -> Vec<ArtifactResult> {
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
        .filter_map(|(root, access)| {
            RegKey::predef(root)
                .open_subkey_with_flags(UNINSTALL, access)
                .ok()
        })
        .flat_map(|uninstall| {
            uninstall
                .enum_keys()
                .flatten()
                .filter(|key_name| !is_hidden(&uninstall, key_name))
                .map(|key_name| parse(&uninstall, &key_name))
                .collect::<Vec<_>>()
        })
        .filter(|result| match result {
            Ok(artifact) => seen.insert((artifact.id.clone(), artifact.version.clone())),
            Err(_) => true,
        })
        .collect()
}

/// Whether Windows leaves this out of its own list of installed apps, as it's only a part of one.
/// The .NET SDK, for example, registers its templates separately.
fn is_hidden(uninstall: &RegKey, key_name: &str) -> bool {
    uninstall
        .open_subkey(key_name)
        .and_then(|subkey| subkey.get_value::<u32, _>("SystemComponent"))
        .is_ok_and(|value| value == 1)
}

fn parse(uninstall: &RegKey, key_name: &str) -> ArtifactResult {
    let subkey = uninstall.open_subkey(key_name)?;

    let name: String = subkey.get_value("DisplayName")?;
    let version: String = subkey.get_value("DisplayVersion")?;
    let publisher: Option<String> = subkey.get_value("Publisher").ok();
    let id = windows_id(&name, &version, publisher.as_deref());

    let mut meta = HashMap::new();
    if let Some(publisher) = publisher {
        meta.insert("publisher".to_string(), publisher);
    }

    Ok(Artifact {
        name,
        id,
        version,
        source: Source::Unknown,
        meta,
    })
}
