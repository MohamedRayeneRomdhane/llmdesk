//! Whether there is a newer version of LLMDesk. Only asked when the user turned this on.

use std::path::PathBuf;

use serde::Deserialize;

use crate::process;

const PROJECT: &str = "MohamedRayeneRomdhane/llmdesk";

/// Where people can read about a version and download it.
pub fn page(version: &str) -> String {
    format!("https://github.com/{PROJECT}/releases/tag/v{version}")
}

/// Asks GitHub for the newest version. `None` if this is it. Takes a moment.
///
/// Windows brings `curl`, which spares the app a whole encryption library. GitHub learns the address
/// of this computer, like with any visit, and nothing else.
pub fn newer() -> Result<Option<String>, String> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
    }
    let windows = std::env::var_os("SYSTEMROOT").map(PathBuf::from).unwrap_or_default();
    let curl = windows.join("System32").join("curl.exe");
    if !curl.is_file() {
        return Err("Windows has no curl.exe, which LLMDesk needs for this.".into());
    }
    let address = format!("https://api.github.com/repos/{PROJECT}/releases/latest");
    // `-q` first ignores the user's own curl settings.
    let args = ["-q", "--silent", "--fail", "--max-time", "15", "--max-filesize", "1000000", "--proto", "=https"];
    let output = process::quiet(&curl).args(args).args(["--user-agent", "LLMDesk", &address]).output();
    let output = output.ok().filter(|output| output.status.success()).ok_or("GitHub did not answer.")?;
    let release: Release =
        serde_json::from_slice(&output.stdout).map_err(|_| "GitHub sent an answer LLMDesk does not understand.")?;
    let found = release.tag_name.trim_start_matches('v').to_owned();
    Ok(is_newer(&found, env!("CARGO_PKG_VERSION")).then_some(found))
}

/// Compares versions such as `0.10.1`. Anything else is never newer.
pub fn is_newer(found: &str, own: &str) -> bool {
    let parts = |text: &str| -> Option<[u32; 3]> {
        let parts: Option<Vec<u32>> = text.split('.').map(|part| part.parse().ok()).collect();
        parts?.try_into().ok()
    };
    matches!((parts(found), parts(own)), (Some(found), Some(own)) if found > own)
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("0.10.0", "0.9.9") && is_newer("1.0.0", "0.99.0"));
        assert!(!is_newer("0.4.0", "0.4.0") && !is_newer("0.3.9", "0.4.0"));
        assert!(!is_newer("0.5.0-beta", "0.4.0") && !is_newer("../evil", "0.4.0") && !is_newer("1.0", "0.4.0"));
    }
}
