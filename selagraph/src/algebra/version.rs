//! Versions and version schemes (Extension 6, *Versions*; Extension 9,
//! *Versions*).
//!
//! A version is a version string parsed by a declarative version scheme. Two
//! versions of the same scheme compare by their components; versions of
//! different schemes do not order. The built-in scheme is `semver` (Semantic
//! Versioning 2.0.0): `MAJOR.MINOR.PATCH` with an optional pre-release and
//! build metadata.

use std::cmp::Ordering;

/// The version schemes the engine knows, in registration order.
pub const VERSION_SCHEMES: &[&str] = &["semver"];

/// Whether `scheme` is a registered version scheme.
pub fn is_known_scheme(scheme: &str) -> bool {
    VERSION_SCHEMES.contains(&scheme.trim())
}

/// The registered version schemes as the register message lists them.
pub fn register_listing() -> String {
    VERSION_SCHEMES.join(", ")
}

/// A version error: an unknown scheme or a string that does not parse under
/// its scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionError {
    /// The scheme is not a registered version scheme.
    UnknownScheme(String),
    /// The version string does not parse under the scheme.
    Invalid {
        /// The scheme the version declares.
        scheme: String,
        /// The version string.
        value: String,
        /// Why the string does not parse.
        reason: String,
    },
}

/// A pre-release identifier of a semantic version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreReleaseIdentifier {
    /// A numeric identifier (`1`, `2`).
    Numeric(u64),
    /// An alphanumeric identifier (`alpha`, `rc.1`'s `rc`).
    Alphanumeric(String),
}

impl Ord for PreReleaseIdentifier {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreReleaseIdentifier::Numeric(left), PreReleaseIdentifier::Numeric(right)) => {
                left.cmp(right)
            }
            (PreReleaseIdentifier::Numeric(_), PreReleaseIdentifier::Alphanumeric(_)) => {
                Ordering::Less
            }
            (PreReleaseIdentifier::Alphanumeric(_), PreReleaseIdentifier::Numeric(_)) => {
                Ordering::Greater
            }
            (
                PreReleaseIdentifier::Alphanumeric(left),
                PreReleaseIdentifier::Alphanumeric(right),
            ) => left.cmp(right),
        }
    }
}

impl PartialOrd for PreReleaseIdentifier {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The parsed components of a semantic version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Semver {
    /// The major version.
    pub major: u64,
    /// The minor version.
    pub minor: u64,
    /// The patch version.
    pub patch: u64,
    /// The pre-release identifiers, in order.
    pub pre_release: Vec<PreReleaseIdentifier>,
    /// The build metadata identifiers, in order (ignored for precedence).
    pub build: Vec<String>,
}

impl Semver {
    /// Parse a semantic version string.
    pub fn parse(text: &str) -> Result<Semver, String> {
        let (main, build) = match text.split_once('+') {
            Some((main, build)) => (main, Some(build)),
            None => (text, None),
        };
        if let Some(build) = build {
            if build.is_empty() || !valid_identifiers(build) {
                return Err(
                    "the build metadata is not a dot-separated list of identifiers".to_string(),
                );
            }
        }
        let (core, pre_release) = match main.split_once('-') {
            Some((core, pre_release)) => (core, Some(pre_release)),
            None => (main, None),
        };
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return Err("a semantic version has three components, `MAJOR.MINOR.PATCH`".to_string());
        }
        let mut numbers = [0u64; 3];
        for (index, part) in parts.iter().enumerate() {
            if part.is_empty() || !part.chars().all(|character| character.is_ascii_digit()) {
                return Err(format!("the component `{part}` is not a number"));
            }
            if part.len() > 1 && part.starts_with('0') {
                return Err(format!("the component `{part}` has a leading zero"));
            }
            numbers[index] = part
                .parse::<u64>()
                .map_err(|_| format!("the component `{part}` is out of range"))?;
        }
        let mut pre = Vec::new();
        if let Some(pre_release) = pre_release {
            if pre_release.is_empty() || !valid_identifiers(pre_release) {
                return Err(
                    "the pre-release is not a dot-separated list of identifiers".to_string()
                );
            }
            for identifier in pre_release.split('.') {
                let numeric = identifier
                    .chars()
                    .all(|character| character.is_ascii_digit());
                if numeric {
                    if identifier.len() > 1 && identifier.starts_with('0') {
                        return Err(format!(
                            "the pre-release identifier `{identifier}` has a leading zero"
                        ));
                    }
                    let number = identifier.parse::<u64>().map_err(|_| {
                        format!("the pre-release identifier `{identifier}` is out of range")
                    })?;
                    pre.push(PreReleaseIdentifier::Numeric(number));
                } else {
                    pre.push(PreReleaseIdentifier::Alphanumeric(identifier.to_string()));
                }
            }
        }
        let build = match build {
            Some(build) => build.split('.').map(str::to_string).collect(),
            None => Vec::new(),
        };
        Ok(Semver {
            major: numbers[0],
            minor: numbers[1],
            patch: numbers[2],
            pre_release: pre,
            build,
        })
    }

    /// The precedence of two semantic versions (Semantic Versioning 2.0.0).
    fn precedence(&self, other: &Semver) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(
                || match (self.pre_release.is_empty(), other.pre_release.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => self.pre_release.cmp(&other.pre_release),
                },
            )
    }
}

fn valid_identifiers(text: &str) -> bool {
    text.split('.').all(|identifier| {
        !identifier.is_empty()
            && identifier
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    })
}

/// The parsed components of a version under its scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionComponents {
    /// The components of a semantic version.
    Semver(Semver),
}

/// A version: a version string parsed under its scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// The identifier of the scheme (`semver`).
    pub scheme: String,
    /// The version string as written.
    pub value: String,
    /// The parsed components.
    pub components: VersionComponents,
}

impl Version {
    /// Parse `value` under `scheme`.
    pub fn parse(scheme: &str, value: &str) -> Result<Version, VersionError> {
        let scheme = scheme.trim();
        if !is_known_scheme(scheme) {
            return Err(VersionError::UnknownScheme(scheme.to_string()));
        }
        let value_trimmed = value.trim();
        match scheme {
            "semver" => Semver::parse(value_trimmed)
                .map(|components| Version {
                    scheme: scheme.to_string(),
                    value: value.trim().to_string(),
                    components: VersionComponents::Semver(components),
                })
                .map_err(|reason| VersionError::Invalid {
                    scheme: scheme.to_string(),
                    value: value.trim().to_string(),
                    reason,
                }),
            _ => Err(VersionError::UnknownScheme(scheme.to_string())),
        }
    }

    /// The version as written.
    pub fn render(&self) -> String {
        self.value.clone()
    }

    /// Order two versions of the same scheme by their components; two
    /// versions of different schemes do not order (`None`).
    pub fn compare(&self, other: &Version) -> Option<Ordering> {
        if self.scheme != other.scheme {
            return None;
        }
        match (&self.components, &other.components) {
            (VersionComponents::Semver(left), VersionComponents::Semver(right)) => {
                Some(left.precedence(right))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_components() {
        let old = Version::parse("semver", "1.2.3").unwrap();
        let new = Version::parse("semver", "1.3.0").unwrap();
        assert_eq!(old.compare(&new), Some(Ordering::Less));
        assert_eq!(old.compare(&old), Some(Ordering::Equal));
        assert_eq!(old.render(), "1.2.3");
    }

    #[test]
    fn a_prerelease_precedes_its_release() {
        let pre = Version::parse("semver", "1.0.0-alpha").unwrap();
        let alpha = Version::parse("semver", "1.0.0-alpha.1").unwrap();
        let release = Version::parse("semver", "1.0.0").unwrap();
        assert_eq!(pre.compare(&alpha), Some(Ordering::Less));
        assert_eq!(alpha.compare(&release), Some(Ordering::Less));
        let build = Version::parse("semver", "1.0.0+build.5").unwrap();
        assert_eq!(release.compare(&build), Some(Ordering::Equal));
        assert_ne!(release, build, "the build metadata is part of the content");
    }

    #[test]
    fn a_version_string_that_does_not_parse_is_a_diagnostic() {
        assert!(matches!(
            Version::parse("semver", "one.two.three"),
            Err(VersionError::Invalid { .. })
        ));
        assert!(matches!(
            Version::parse("semver", "1.2"),
            Err(VersionError::Invalid { .. })
        ));
        assert!(matches!(
            Version::parse("semver", "01.2.3"),
            Err(VersionError::Invalid { .. })
        ));
    }

    #[test]
    fn an_unknown_scheme_is_an_unknown_scheme_error() {
        assert_eq!(
            Version::parse("nosuch", "1.2.3"),
            Err(VersionError::UnknownScheme("nosuch".to_string()))
        );
        assert!(register_listing().contains("semver"));
    }

    #[test]
    fn versions_of_different_schemes_do_not_order() {
        let left = Version {
            scheme: "a".to_string(),
            value: "1.0.0".to_string(),
            components: VersionComponents::Semver(Semver::parse("1.0.0").unwrap()),
        };
        let right = Version {
            scheme: "b".to_string(),
            value: "1.0.0".to_string(),
            components: VersionComponents::Semver(Semver::parse("1.0.0").unwrap()),
        };
        assert_eq!(left.compare(&right), None);
    }
}
