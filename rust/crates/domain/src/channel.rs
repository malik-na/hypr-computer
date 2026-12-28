//! Release channels (`stable`, `rc`, `edge`) and pure SemVer 2.0.0 parsing/ordering.

use std::cmp::Ordering;
use std::fmt;
use std::str::FromStr;

/// Release channel tracked by `install.sh` and `hypr-computer update`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Channel {
    #[default]
    Stable,
    Rc,
    Edge,
}

impl Channel {
    /// All supported release channels in order from most conservative to most recent.
    pub const ALL: [Channel; 3] = [Channel::Stable, Channel::Rc, Channel::Edge];

    /// Canonical lowercase name of this channel.
    pub const fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Rc => "rc",
            Channel::Edge => "edge",
        }
    }

    /// Parses a strict lowercase channel name (`stable`, `rc`, or `edge`).
    pub fn parse(raw: &str) -> Result<Self, BadChannel> {
        match raw {
            "stable" => Ok(Channel::Stable),
            "rc" => Ok(Channel::Rc),
            "edge" => Ok(Channel::Edge),
            _ => Err(BadChannel(())),
        }
    }

    /// Parses the contents of a saved channel file, trimming surrounding whitespace.
    pub fn parse_saved(contents: &str) -> Option<Self> {
        let trimmed = contents.trim();
        if trimmed.is_empty() {
            return None;
        }
        Self::parse(trimmed).ok()
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Channel {
    type Err = BadChannel;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Returned when a string is not a recognized release channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadChannel(());

impl fmt::Display for BadChannel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("release channel must be stable, rc, or edge")
    }
}

impl std::error::Error for BadChannel {}

/// A single dot-separated pre-release identifier per SemVer 2.0.0.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PreId {
    Numeric(u64),
    AlphaNumeric(String),
}

impl Ord for PreId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreId::Numeric(a), PreId::Numeric(b)) => a.cmp(b),
            // SemVer 2.0.0 §11.4.3: numeric identifiers always have lower precedence
            // than non-numeric identifiers.
            (PreId::Numeric(_), PreId::AlphaNumeric(_)) => Ordering::Less,
            (PreId::AlphaNumeric(_), PreId::Numeric(_)) => Ordering::Greater,
            (PreId::AlphaNumeric(a), PreId::AlphaNumeric(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for PreId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PreId::Numeric(n) => write!(f, "{n}"),
            PreId::AlphaNumeric(s) => f.write_str(s),
        }
    }
}

/// A parsed Semantic Version 2.0.0 (`MAJOR.MINOR.PATCH[-PRE][+BUILD]`), optionally
/// parsed from a tag with a single leading `v`.
///
/// Equality and ordering follow SemVer 2.0.0 precedence: build metadata is ignored,
/// pre-releases sort lower than their corresponding stable release, and numeric
/// pre-release identifiers compare numerically (`1.2.0-rc.2 < 1.2.0-rc.10 < 1.2.0`).
#[derive(Clone, Debug)]
pub struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Vec<PreId>,
    build: Option<String>,
}

impl SemVer {
    /// Parses `X.Y.Z[-PRE][+BUILD]` or `vX.Y.Z[-PRE][+BUILD]`.
    pub fn parse(raw: &str) -> Result<Self, BadVersion> {
        let s = raw.strip_prefix('v').unwrap_or(raw);
        let (core_and_pre, build) = match s.split_once('+') {
            Some((left, right)) => {
                if !is_valid_build(right) {
                    return Err(BadVersion(()));
                }
                (left, Some(right.to_owned()))
            }
            None => (s, None),
        };
        let (core, pre_raw) = match core_and_pre.split_once('-') {
            Some((left, right)) => (left, Some(right)),
            None => (core_and_pre, None),
        };
        let mut parts = core.split('.');
        let major = parse_num(parts.next().ok_or(BadVersion(()))?)?;
        let minor = parse_num(parts.next().ok_or(BadVersion(()))?)?;
        let patch = parse_num(parts.next().ok_or(BadVersion(()))?)?;
        if parts.next().is_some() {
            return Err(BadVersion(()));
        }
        let pre = match pre_raw {
            None => Vec::new(),
            Some(pre_str) => parse_pre(pre_str)?,
        };
        Ok(Self {
            major,
            minor,
            patch,
            pre,
            build,
        })
    }

    pub const fn major(&self) -> u64 {
        self.major
    }

    pub const fn minor(&self) -> u64 {
        self.minor
    }

    pub const fn patch(&self) -> u64 {
        self.patch
    }

    pub fn pre(&self) -> &[PreId] {
        &self.pre
    }

    pub fn build(&self) -> Option<&str> {
        self.build.as_deref()
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl PartialEq for SemVer {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for SemVer {}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| self.pre.is_empty().cmp(&other.pre.is_empty()))
            .then_with(|| self.pre.cmp(&other.pre))
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            f.write_str("-")?;
            for (i, id) in self.pre.iter().enumerate() {
                if i > 0 {
                    f.write_str(".")?;
                }
                write!(f, "{id}")?;
            }
        }
        if let Some(build) = &self.build {
            write!(f, "+{build}")?;
        }
        Ok(())
    }
}

impl FromStr for SemVer {
    type Err = BadVersion;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// Returned when a string is not a valid SemVer 2.0.0 version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadVersion(());

impl fmt::Display for BadVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid semantic version")
    }
}

impl std::error::Error for BadVersion {}

fn parse_num(part: &str) -> Result<u64, BadVersion> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(BadVersion(()));
    }
    if part.len() > 1 && part.starts_with('0') {
        return Err(BadVersion(()));
    }
    part.parse::<u64>().map_err(|_| BadVersion(()))
}

fn parse_pre(raw: &str) -> Result<Vec<PreId>, BadVersion> {
    if raw.is_empty() {
        return Err(BadVersion(()));
    }
    let mut ids = Vec::new();
    for part in raw.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(BadVersion(()));
        }
        if part.bytes().all(|b| b.is_ascii_digit()) {
            ids.push(PreId::Numeric(parse_num(part)?));
        } else {
            ids.push(PreId::AlphaNumeric(part.to_owned()));
        }
    }
    Ok(ids)
}

fn is_valid_build(raw: &str) -> bool {
    !raw.is_empty()
        && raw.split('.').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// Picks the highest SemVer tag suitable for the `rc` channel (comparing stable
/// releases and release candidates accurately while ignoring `edge` and invalid tags).
pub fn pick_latest_rc<'a>(tags: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<(SemVer, &'a str)> = None;
    for tag in tags {
        if tag == "edge" {
            continue;
        }
        let Ok(ver) = SemVer::parse(tag) else {
            continue;
        };
        if ver
            .pre()
            .iter()
            .any(|id| matches!(id, PreId::AlphaNumeric(s) if s == "edge"))
        {
            continue;
        }
        if best.as_ref().is_none_or(|(cur, _)| &ver > cur) {
            best = Some((ver, tag));
        }
    }
    best.map(|(_, tag)| tag)
}

/// Formats `hypr-computer version` output.
///
/// Normal stable installs print `pkg_version` verbatim (preserving existing CLI
/// contract). When a `build-version` file is present, the version carries an
/// `-edge` or `-rc` pre-release tag, or the saved channel is non-stable, the
/// channel is appended in parentheses (e.g. `1.6.0-edge.e59af91 (edge)` or
/// `1.7.0-rc.1 (rc)`).
pub fn format_version(
    pkg_version: &str,
    build_version: Option<&str>,
    saved_channel: Option<Channel>,
) -> String {
    let build = build_version.map(str::trim).filter(|s| !s.is_empty());
    let ver = build.unwrap_or(pkg_version);
    let inferred = if ver.contains("-edge") {
        Some(Channel::Edge)
    } else if ver.contains("-rc") {
        Some(Channel::Rc)
    } else {
        None
    };
    match (inferred, saved_channel) {
        (Some(ch), _) => format!("{ver} ({ch})"),
        (None, Some(ch)) if ch != Channel::Stable => format!("{ver} ({ch})"),
        (None, _) => ver.to_owned(),
    }
}
