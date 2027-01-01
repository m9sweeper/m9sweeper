use std::fmt;

use serde::{Deserialize, Serialize};

pub const DEFAULT_REGISTRY: &str = "docker.io";
pub const DEFAULT_LIBRARY_PREFIX: &str = "library";
pub const DEFAULT_TAG: &str = "latest";

#[derive(Debug, PartialEq, Eq)]
pub enum ImageRefError {
    Empty,
    ContainsWhitespace,
    EmptyRepository,
}

impl fmt::Display for ImageRefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("image reference cannot be empty"),
            Self::ContainsWhitespace => f.write_str("image reference contains invalid whitespace"),
            Self::EmptyRepository => f.write_str("image reference has empty repository name"),
        }
    }
}

impl std::error::Error for ImageRefError {}

/// Canonical parsed OCI/Docker image reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRef {
    pub host: String,
    pub name: String,
    pub tag: String,
    pub digest: Option<String>,
}

impl ImageRef {
    /// Parses an OCI/Docker image reference into canonical `(host, name, tag, digest)`.
    pub fn parse(raw: &str) -> Result<Self, ImageRefError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(ImageRefError::Empty);
        }
        if trimmed.chars().any(char::is_whitespace) {
            return Err(ImageRefError::ContainsWhitespace);
        }

        // Split optional @digest first.
        let (without_digest, digest) = match trimmed.split_once('@') {
            Some((left, right)) if !right.is_empty() => (left, Some(right.to_string())),
            Some((left, _)) => (left, None),
            None => (trimmed, None),
        };

        // Determine host vs repository path.
        let (host, rest) = match without_digest.split_once('/') {
            Some((first, remainder))
                if first.contains('.') || first.contains(':') || first == "localhost" =>
            {
                let normalized_host = if first.eq_ignore_ascii_case("index.docker.io")
                    || first.eq_ignore_ascii_case("registry-1.docker.io")
                {
                    DEFAULT_REGISTRY.to_string()
                } else {
                    first.to_ascii_lowercase()
                };
                (normalized_host, remainder)
            }
            _ => (DEFAULT_REGISTRY.to_string(), without_digest),
        };

        // Split optional :tag on the repository portion (after host).
        let (repo_raw, tag) = match rest.rsplit_once(':') {
            Some((repo, tag_part)) if !tag_part.contains('/') && !tag_part.is_empty() => {
                (repo, tag_part.to_string())
            }
            _ => (rest, DEFAULT_TAG.to_string()),
        };

        if repo_raw.is_empty() {
            return Err(ImageRefError::EmptyRepository);
        }

        let name = if host == DEFAULT_REGISTRY && !repo_raw.contains('/') {
            format!("{DEFAULT_LIBRARY_PREFIX}/{repo_raw}")
        } else {
            repo_raw.to_string()
        };

        Ok(Self {
            host,
            name,
            tag,
            digest,
        })
    }

    pub fn full_reference(&self) -> String {
        match &self.digest {
            Some(d) => format!("{}/{}:{}@{}", self.host, self.name, self.tag, d),
            None => format!("{}/{}:{}", self.host, self.name, self.tag),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parses_implicit_docker_hub_library_image() {
        let parsed = ImageRef::parse("nginx").unwrap();
        assert_eq!(parsed.host, "docker.io");
        assert_eq!(parsed.name, "library/nginx");
        assert_eq!(parsed.tag, "latest");
        assert_eq!(parsed.digest, None);
    }

    #[test]
    fn normalizes_index_docker_io_alias() {
        let parsed = ImageRef::parse("index.docker.io/alpine:3.21").unwrap();
        assert_eq!(parsed.host, "docker.io");
        assert_eq!(parsed.name, "library/alpine");
        assert_eq!(parsed.tag, "3.21");
    }

    #[test]
    fn parses_localhost_with_port_and_digest() {
        let parsed = ImageRef::parse("localhost:5000/team/app:v1.2@sha256:abcdef123456").unwrap();
        assert_eq!(parsed.host, "localhost:5000");
        assert_eq!(parsed.name, "team/app");
        assert_eq!(parsed.tag, "v1.2");
        assert_eq!(parsed.digest.as_deref(), Some("sha256:abcdef123456"));
    }

    #[test]
    fn rejects_empty_and_whitespace() {
        assert_eq!(ImageRef::parse(""), Err(ImageRefError::Empty));
        assert_eq!(
            ImageRef::parse("nginx:latest --evil"),
            Err(ImageRefError::ContainsWhitespace)
        );
    }

    proptest! {
        #[test]
        fn valid_references_never_panic_and_round_trip(
            repo in "[a-z0-9]{1,12}/[a-z0-9]{1,12}",
            tag in "[a-zA-Z0-9._-]{1,16}"
        ) {
            let input = format!("ghcr.io/{repo}:{tag}");
            let parsed = ImageRef::parse(&input).unwrap();
            prop_assert_eq!(&parsed.host, "ghcr.io");
            prop_assert_eq!(&parsed.name, &repo);
            prop_assert_eq!(&parsed.tag, &tag);
            prop_assert_eq!(parsed.full_reference(), input);
        }
    }
}
