use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const UPSTREAM_REPO: &str = "Michael-OvO/TokenMonitor";
const HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether `channel` is `main` or a GitHub `owner/repo`. The channel goes into
/// URLs and a cache file name, so nothing else may reach those.
pub fn is_valid_channel(channel: &str) -> bool {
    if channel == "main" {
        return true;
    }
    let part_ok = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    match channel.split_once('/') {
        Some((owner, repo)) => part_ok(owner) && part_ok(repo),
        None => false,
    }
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .build()
        .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelInfo {
    pub id: String,
    pub label: String,
    pub owner: String,
    pub repo: String,
    pub has_releases: bool,
}

#[derive(Debug, Deserialize)]
struct GithubFork {
    full_name: String,
    owner: GithubOwner,
}

#[derive(Debug, Deserialize)]
struct GithubOwner {
    login: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    #[allow(dead_code)]
    tag_name: String,
    #[allow(dead_code)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    #[allow(dead_code)]
    name: String,
}

/// Forks asked whether they publish releases. Each costs one request of the
/// 60 an hour GitHub allows an anonymous address, so not every fork is asked.
const FORKS_CHECKED: usize = 30;

pub async fn discover_channels() -> Vec<ChannelInfo> {
    let mut channels = vec![ChannelInfo {
        id: "main".into(),
        label: format!("{} (official)", UPSTREAM_REPO),
        owner: "Michael-OvO".into(),
        repo: "TokenMonitor".into(),
        has_releases: true,
    }];

    let Ok(client) = http_client() else {
        return channels;
    };
    let forks: Vec<GithubFork> = fetch_forks(&client)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|fork| is_valid_channel(&fork.full_name))
        .collect();

    // Asked together, so the list takes one timeout at most, not one per fork.
    let mut checks = tokio::task::JoinSet::new();
    for (index, fork) in forks.iter().enumerate() {
        let client = client.clone();
        let full_name = fork.full_name.clone();
        checks.spawn(async move { (index, check_has_releases(&client, &full_name).await) });
    }
    let mut with_releases = Vec::new();
    while let Some(Ok((index, has_releases))) = checks.join_next().await {
        if has_releases {
            with_releases.push(index);
        }
    }
    with_releases.sort_unstable();

    for index in with_releases {
        let fork = &forks[index];
        let Some((_, repo)) = fork.full_name.split_once('/') else {
            continue;
        };
        channels.push(ChannelInfo {
            id: fork.full_name.clone(),
            label: fork.full_name.clone(),
            owner: fork.owner.login.clone(),
            repo: repo.to_string(),
            has_releases: true,
        });
    }

    channels
}

async fn fetch_forks(client: &reqwest::Client) -> Result<Vec<GithubFork>, String> {
    // NOTE: the GitHub "List forks" endpoint only accepts sort values
    // `newest` | `oldest` | `stargazers`. Passing `pushed` returns HTTP 400,
    // which previously collapsed the fork list to empty (so no fork channels
    // ever appeared in the updater channel selector).
    let url = format!(
        "https://api.github.com/repos/{}/forks?per_page={}&sort=newest",
        UPSTREAM_REPO, FORKS_CHECKED
    );
    let resp = client
        .get(&url)
        .header("User-Agent", "TokenMonitor")
        .header("Accept", "application/vnd.github.v3+json")
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("GitHub API returned {}", resp.status()));
    }

    resp.json::<Vec<GithubFork>>()
        .await
        .map_err(|e| e.to_string())
}

async fn check_has_releases(client: &reqwest::Client, full_name: &str) -> bool {
    let url = format!(
        "https://api.github.com/repos/{}/releases?per_page=1",
        full_name
    );
    let resp = client
        .get(&url)
        .header("User-Agent", "TokenMonitor")
        .header("Accept", "application/vnd.github.v3+json")
        .send()
        .await;

    match resp {
        Ok(r) if r.status().is_success() => r
            .json::<Vec<GithubRelease>>()
            .await
            .map(|releases| !releases.is_empty())
            .unwrap_or(false),
        _ => false,
    }
}

/// The text of the fork's `updater-pubkey.txt`, byte for byte, so its
/// fingerprint is the SHA-256 the fork's owner gets from the same file.
pub async fn fetch_fork_pubkey(channel: &str) -> Result<String, String> {
    if channel == "main" || !is_valid_channel(channel) {
        return Err(format!("Not a fork channel: {channel}"));
    }
    let url = format!(
        "https://github.com/{}/releases/latest/download/updater-pubkey.txt",
        channel
    );
    let resp = http_client()?
        .get(&url)
        .header("User-Agent", "TokenMonitor")
        .send()
        .await
        .map_err(|e| format!("Failed to fetch pubkey: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!(
            "No updater-pubkey.txt found in {channel} releases (HTTP {})",
            resp.status()
        ));
    }

    let key = resp
        .text()
        .await
        .map_err(|e| format!("Failed to read pubkey: {e}"))?;

    if !is_signing_key(&key) {
        return Err(format!("{channel} does not publish a valid signing key"));
    }

    Ok(key)
}

/// Whether `text` is an updater public key: base64 of a minisign key file,
/// whose key line starts with `RW`.
pub fn is_signing_key(text: &str) -> bool {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .is_some_and(|file| file.lines().any(|line| line.starts_with("RW")))
}

/// SHA-256 of the key file as lowercase hex: what `shasum -a 256
/// updater-pubkey.txt` prints for the fork's owner.
pub fn pubkey_fingerprint(pubkey: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, pubkey.as_bytes());
    digest.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Keys the user confirmed. Keys an older build saved without asking live in
/// `channel-pubkeys` and are not read: those channels ask once.
fn pubkey_cache_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(crate::paths::UPDATER_CHANNEL_KEYS_DIR)
}

fn pubkey_path(app_data_dir: &Path, channel: &str) -> Option<PathBuf> {
    if channel == "main" || !is_valid_channel(channel) {
        return None;
    }
    let safe_name = channel.replace('/', "__");
    Some(pubkey_cache_dir(app_data_dir).join(format!("{safe_name}.pub")))
}

pub fn load_cached_pubkey(app_data_dir: &Path, channel: &str) -> Option<String> {
    let key = std::fs::read_to_string(pubkey_path(app_data_dir, channel)?).ok()?;
    is_signing_key(&key).then_some(key)
}

pub fn save_cached_pubkey(app_data_dir: &Path, channel: &str, pubkey: &str) -> Result<(), String> {
    let path = pubkey_path(app_data_dir, channel)
        .ok_or_else(|| format!("Not a fork channel: {channel}"))?;
    if !is_signing_key(pubkey) {
        return Err("Not a valid signing key".into());
    }
    std::fs::create_dir_all(pubkey_cache_dir(app_data_dir)).map_err(|e| e.to_string())?;
    std::fs::write(path, pubkey).map_err(|e| e.to_string())
}

/// Forget the key confirmed for a fork channel, so it asks again.
pub fn remove_cached_pubkey(app_data_dir: &Path, channel: &str) -> Result<(), String> {
    let path = pubkey_path(app_data_dir, channel)
        .ok_or_else(|| format!("Not a fork channel: {channel}"))?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_key() -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .encode("untrusted comment: minisign public key: ABCD\nRWQabcdef\n")
            + "\n"
    }

    #[test]
    fn fingerprint_is_the_sha256_of_the_file_as_published() {
        // `printf 'abc\n' | shasum -a 256`
        assert_eq!(
            pubkey_fingerprint("abc\n"),
            "edeaaff3f1774ad2888673770c6d64097e391bc362d7d6fb34982ddf0efd18cb"
        );
        assert_ne!(pubkey_fingerprint("abc\n"), pubkey_fingerprint("abc"));
    }

    #[test]
    fn only_a_minisign_key_is_a_signing_key() {
        assert!(is_signing_key(&sample_key()));
        assert!(!is_signing_key(""));
        assert!(!is_signing_key("<html>Not Found</html>"));
        assert!(!is_signing_key("aGVsbG8="));
    }

    #[test]
    fn a_confirmed_key_is_kept_until_forgotten() {
        let dir = tempfile::TempDir::new().unwrap();
        let key = sample_key();
        assert!(save_cached_pubkey(dir.path(), "main", &key).is_err());
        assert!(save_cached_pubkey(dir.path(), "a/b", "junk").is_err());
        save_cached_pubkey(dir.path(), "a/b", &key).unwrap();
        assert_eq!(load_cached_pubkey(dir.path(), "a/b"), Some(key));
        remove_cached_pubkey(dir.path(), "a/b").unwrap();
        assert_eq!(load_cached_pubkey(dir.path(), "a/b"), None);
    }

    #[test]
    fn channel_must_be_main_or_owner_repo() {
        assert!(is_valid_channel("main"));
        assert!(is_valid_channel("some-user/TokenMonitor"));
        assert!(is_valid_channel("user/repo.rs"));
        for bad in [
            "",
            "repo",
            "../x",
            "a/..",
            "a/b/c",
            "a\\b/c",
            "a/b?x=1",
            "a/b#f",
            "a /b",
            ".hidden/repo",
        ] {
            assert!(!is_valid_channel(bad), "{bad}");
        }
    }
}
