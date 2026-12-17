use thiserror::Error;

/// Unified error type for `rsm-core`.
#[derive(Debug, Error)]
pub enum RsmError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("registry error: {0}")]
    Registry(#[from] rsm_registry::RegistryError),

    #[error("invalid build number '{0}': expected format b<N>-YYYYMMDD-HHMM")]
    InvalidBuildNumber(String),

    #[error("invalid manifest: {0}")]
    InvalidManifest(String),

    #[error("unsafe or disallowed archive path '{0}': {1}")]
    UnsafePath(String, String),

    #[error("disallowed file extension in '{0}'")]
    DisallowedExtension(String),

    #[error("disallowed compression method in '{0}': only STORE (uncompressed) is allowed")]
    DisallowedCompression(String),

    #[error("size limit exceeded for '{0}': {1} bytes (max {2} bytes)")]
    SizeLimitExceeded(String, u64, u64),

    #[error("too many media images: found {0} (max {1})")]
    TooManyMediaImages(usize, usize),

    #[error("integrity check failed for '{0}': expected {1}, got {2}")]
    ChecksumMismatch(String, String, String),

    #[error("size mismatch for '{0}': expected {1} bytes, got {2} bytes")]
    SizeMismatch(String, u64, u64),

    #[error("archive entry mismatch: {0}")]
    ArchiveMismatch(String),

    #[error("invalid maker URL '{0}': {1}")]
    InvalidMakerUrl(String, String),

    #[error("fixed attribution block integrity check failed: expected {expected}, got {actual}")]
    FixedBlockTampered { expected: String, actual: String },

    #[error("game is currently running ({0}); refusing to modify game files")]
    GameRunning(String),

    #[error("insufficient free disk space: need {required} bytes, only {available} bytes available")]
    InsufficientDiskSpace { required: u64, available: u64 },

    #[error("foreign conflicting registry detected in ~mods: {0}")]
    ForeignRegistryConflict(String),

    #[error("legacy single-stage ES5 registry detected in ~mods: {0}")]
    LegacyRegistryConflict(String),

    #[error("stage '{0}' is not installed")]
    StageNotInstalled(String),

    #[error("journal error: {0}")]
    Journal(String),

    #[error("security sandbox rejected pack: {0}")]
    SandboxViolation(String),

    #[error("SIGNATURE TAMPERED — INSTALL BLOCKED: {0}")]
    SignatureTampered(String),

    #[error("PACK REVOKED BY OFFICIAL TRUST CATALOG — INSTALL BLOCKED: {0}")]
    PackRevoked(String),

    #[error("menu art approval gate failed: {0}")]
    MenuArtApprovalFailed(String),

    #[error("clean-room recipe pack requires local user tools ({missing_tools}): {guidance}")]
    RecipeToolsMissing {
        missing_tools: String,
        guidance: String,
    },

    #[error("pack check cancelled by the user")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, RsmError>;
