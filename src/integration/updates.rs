//! Looks for a newer release on GitHub. Runs only when the user asks for it or opted in;
//! it sends nothing but the request itself and never downloads or installs anything.
use crate::config::Channel;
use crate::platform::windows::winhttp;
use serde::Deserialize;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// `owner/name`, taken from `repository` in Cargo.toml.
pub fn repository() -> &'static str {
    env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com/")
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    UpToDate,
    Available {
        version: String,
        url: String,
    },
    /// The repository has no release for this channel yet.
    NoReleases,
    Failed(String),
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// `v1.2.3-beta.4` → `(1, 2, 3, 4)`; a final version sorts after all its pre-releases.
fn parse_version(s: &str) -> Option<(u32, u32, u32, u32)> {
    let s = s.trim_start_matches(['v', 'V']);
    let s = s.split('+').next()?;
    let (core, pre) = s.split_once('-').map_or((s, None), |(c, p)| (c, Some(p)));
    let mut n = core.split('.').map(|p| p.parse::<u32>().ok());
    let v = (n.next()??, n.next()??, n.next()??);
    if n.next().is_some() {
        return None;
    }
    let pre = pre.map_or(u32::MAX, |p| p.rsplit('.').next().and_then(|d| d.parse().ok()).unwrap_or(0));
    Some((v.0, v.1, v.2, pre))
}

fn pick(body: &[u8], channel: Channel, current: &str) -> Outcome {
    let Ok(list) = serde_json::from_slice::<Vec<Release>>(body) else {
        return Outcome::Failed("unexpected response".into());
    };
    let best = list
        .into_iter()
        // Beta users also get stable releases, so they are never left behind.
        .filter(|r| !r.draft && (channel == Channel::Beta || !r.prerelease))
        .filter_map(|r| Some((parse_version(&r.tag_name)?, r)))
        .max_by_key(|(v, _)| *v);
    match best {
        None => Outcome::NoReleases,
        Some((v, r)) if Some(v) > parse_version(current) && r.html_url.starts_with("https://github.com/") => {
            Outcome::Available { version: r.tag_name, url: r.html_url }
        }
        Some(_) => Outcome::UpToDate,
    }
}

pub fn check(channel: Channel) -> Outcome {
    match winhttp::get("api.github.com", &format!("/repos/{}/releases?per_page=30", repository())) {
        Ok((200, body)) => pick(&body, channel, VERSION),
        Ok((404, _)) => Outcome::NoReleases,
        Ok((code, _)) => Outcome::Failed(format!("HTTP {code}")),
        Err(e) => Outcome::Failed(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order() {
        let v = |s| parse_version(s).unwrap();
        assert!(v("v1.0.0") > v("1.0.0-beta.9"));
        assert!(v("1.0.0-beta.10") > v("1.0.0-beta.9"));
        assert!(v("1.10.0") > v("1.9.9"));
        assert!(parse_version("nightly").is_none() && parse_version("1.2").is_none());
    }

    #[test]
    fn channel_filter() {
        let j = br#"[
            {"tag_name":"v0.3.0-beta.1","html_url":"https://github.com/a/b/1","prerelease":true},
            {"tag_name":"v0.2.0","html_url":"https://github.com/a/b/2"},
            {"tag_name":"v9.0.0","html_url":"https://github.com/a/b/3","draft":true}]"#;
        let is = |c, cur| match pick(j, c, cur) {
            Outcome::Available { version, .. } => version,
            o => format!("{o:?}"),
        };
        assert_eq!(is(Channel::Stable, "0.1.0"), "v0.2.0");
        assert_eq!(is(Channel::Beta, "0.1.0"), "v0.3.0-beta.1");
        assert_eq!(is(Channel::Stable, "0.2.0"), "UpToDate");
        assert_eq!(pick(b"[]", Channel::Beta, "0.1.0"), Outcome::NoReleases);
        assert!(matches!(pick(b"{", Channel::Beta, "0.1.0"), Outcome::Failed(_)));
    }

    #[test]
    #[ignore = "needs the internet; run with --ignored"]
    fn real_repository_answers() {
        for c in [Channel::Stable, Channel::Beta] {
            let r = check(c);
            println!("{c:?}: {r:?}");
            assert!(!matches!(r, Outcome::Failed(_)));
        }
    }
}
