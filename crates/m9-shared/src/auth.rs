use serde::{Deserialize, Serialize};

/// Role-based authority levels matching `authority_levels` in PostgreSQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Authority {
    SuperAdmin,
    Admin,
    ReadOnly,
    Trawler,
    Falco,
    KubeBench,
    KubeHunter,
}

impl Authority {
    pub const fn id(self) -> i16 {
        match self {
            Self::SuperAdmin => 1,
            Self::Admin => 2,
            Self::ReadOnly => 3,
            Self::Trawler => 4,
            Self::Falco => 5,
            Self::KubeBench => 6,
            Self::KubeHunter => 7,
        }
    }

    pub const fn is_admin_or_above(self) -> bool {
        matches!(self, Self::SuperAdmin | Self::Admin)
    }
}

/// Vulnerability severity levels used across Trivy scans, policies, and exceptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IssueSeverity {
    Negligible,
    Low,
    Medium,
    High,
    Critical,
}

/// Supported exception types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExceptionType {
    Policy,
    Override,
    Gatekeeper,
}

/// Supported Docker/OCI registry authentication modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RegistryAuthType {
    None,
    Basic,
    /// Amazon Elastic Container Registry (preserved as `ACR` for v1 parity).
    Acr,
    /// Google Container Registry / Artifact Registry.
    Gcr,
    /// Azure Container Registry.
    Azcr,
}
