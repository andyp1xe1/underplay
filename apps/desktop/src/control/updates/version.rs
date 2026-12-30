use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    #[cfg_attr(not(any(test, feature = "fake")), allow(dead_code))]
    pub const fn new(major: u32, minor: u32, patch: u32) -> Version {
        Version([major, minor, patch])
    }

    pub fn named(name: &str) -> Option<Version> {
        let parts: Option<Vec<u32>> = name.split('.').map(|part| part.parse().ok()).collect();
        Some(Version(parts?.try_into().ok()?))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_number() {
        let version = Version::named("0.10.2").unwrap();
        assert_eq!(version.to_string(), "0.10.2");
        assert!(version > Version::named("0.9.12").unwrap());
        for name in ["", "1", "1.2", "1.2.3.4", "1.2.x", "v1.2.3", "1.2.-3"] {
            assert_eq!(Version::named(name), None, "{name}");
        }
    }
}
