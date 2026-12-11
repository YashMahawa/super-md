//! Settings › About › Check for updates: asks GitHub which Windows release
//! is newest, as the GTK app's update check does, and offers its download
//! page. Nothing is downloaded or installed by the check itself.
//!
//! A stable build is offered stable releases only. A beta build is offered
//! newer betas too, since the Windows app ships as betas for now.

use std::cmp::Ordering;

pub const RELEASES_API: &str = "https://api.github.com/repos/YashMahawa/reze/releases?per_page=30";

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Pre {
    Number(u64),
    Word(String),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Version {
    numbers: (u64, u64, u64),
    pre: Vec<Pre>,
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.numbers.cmp(&other.numbers).then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => self.pre.cmp(&other.pre),
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn version(text: &str) -> Option<Version> {
    let text = text.trim().trim_start_matches('v');
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let numbers = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre {
        None => Vec::new(),
        Some(pre) => pre
            .split('.')
            .map(|part| {
                if part.is_empty() || !part.chars().all(|c| c.is_ascii_alphanumeric()) {
                    None
                } else if part.chars().all(|c| c.is_ascii_digit()) {
                    part.parse().ok().map(Pre::Number)
                } else {
                    Some(Pre::Word(part.to_owned()))
                }
            })
            .collect::<Option<Vec<_>>>()?,
    };
    Some(Version { numbers, pre })
}

/// The newest published release with a Windows download that is newer than
/// `current`: its tag and page.
pub fn newer(releases: &serde_json::Value, current: &str) -> Result<Option<(String, String)>, String> {
    let here = version(current).ok_or("This build's version is not valid.")?;
    let betas = !here.pre.is_empty();
    let list = releases.as_array().ok_or("The update service sent an unreadable reply.")?;
    let best = list
        .iter()
        .filter(|release| release["draft"].as_bool() != Some(true))
        .filter(|release| betas || release["prerelease"].as_bool() != Some(true))
        .filter(|release| {
            release["assets"].as_array().is_some_and(|assets| {
                assets.iter().any(|asset| asset["name"].as_str().is_some_and(|name| name.contains("-windows-x64")))
            })
        })
        .filter_map(|release| {
            let tag = release["tag_name"].as_str()?;
            Some((version(tag)?, tag.to_owned(), release["html_url"].as_str().unwrap_or_default().to_owned()))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    Ok(best.filter(|(latest, _, _)| *latest > here).map(|(_, tag, page)| (tag.trim_start_matches('v').to_owned(), page)))
}

/// Ask GitHub, with Windows' own curl.exe (Windows 10 1803 and later).
#[cfg(windows)]
pub fn fetch() -> Result<serde_json::Value, String> {
    use std::os::windows::process::CommandExt;
    // System32's curl by full path: a bare name could run a planted copy.
    let curl = crate::system::system_tool("curl.exe")
        .ok_or_else(|| "Could not check: curl.exe is missing. Open the release page instead.".to_owned())?;
    let output = std::process::Command::new(curl)
        .args([
            "--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--max-time", "30",
            "--max-filesize", "4000000", "--header", "Accept: application/vnd.github+json", "--user-agent",
            "Reze-updater", RELEASES_API,
        ])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map_err(|_| "Could not check: curl.exe is missing. Open the release page instead.".to_owned())?;
    if !output.status.success() {
        return Err("Could not reach the update service. Check your connection and try again.".into());
    }
    serde_json::from_slice(&output.stdout).map_err(|_| "The update service sent an unreadable reply.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, pre: bool, windows: bool) -> serde_json::Value {
        let asset = if windows { format!("Reze-{}-windows-x64.zip", &tag[1..]) } else { "Reze.AppImage".into() };
        json!({"tag_name": tag, "prerelease": pre, "draft": false, "html_url": format!("https://x/{tag}"), "assets": [{"name": asset}]})
    }

    #[test]
    fn versions_order_like_semver() {
        assert!(version("0.8.0-beta.2") > version("0.8.0-beta.1"));
        assert!(version("0.8.0-beta.10") > version("0.8.0-beta.9"));
        assert!(version("0.8.0") > version("0.8.0-beta.9"));
        assert!(version("v0.9.0-alpha.1") > version("0.8.0"));
        assert!(version("0.8") .is_none());
    }

    #[test]
    fn betas_see_betas_and_stable_sees_stable() {
        let list = json!([
            release("v0.8.0-beta.2", true, true),
            release("v0.8.0-beta.3", true, false),
            release("v0.7.0", false, true),
        ]);
        assert_eq!(newer(&list, "0.8.0-beta.1").unwrap().map(|(tag, _)| tag), Some("0.8.0-beta.2".into()));
        assert_eq!(newer(&list, "0.8.0-beta.2").unwrap(), None);
        assert_eq!(newer(&list, "0.6.34").unwrap().map(|(tag, _)| tag), Some("0.7.0".into()));
        assert_eq!(newer(&list, "0.7.0").unwrap(), None);
    }
}
