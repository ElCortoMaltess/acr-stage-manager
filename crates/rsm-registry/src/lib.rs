pub mod cityhash;
pub mod iostore;
pub mod menu_card;
pub mod merger;
pub mod unversioned;
pub mod zen_pkg;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum RegistryError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("unsupported game version or unrecognized stock DataTable layout: {0}")]
    UnsupportedGameVersion(String),

    #[error("decompression error: {0}")]
    Decompression(String),

    #[error("invalid menu_card.json: {0}")]
    InvalidMenuCard(String),

    #[error("template row '{row}' not found in stock table '{table}'")]
    MissingTemplateRow { table: String, row: String },

    #[error("duplicate row '{row}' in table '{table}'")]
    DuplicateRow { table: String, row: String },
}

pub type Result<T> = std::result::Result<T, RegistryError>;

pub use cityhash::{ue_container_id, ue_package_chunk_id_be, ue_package_id};
pub use iostore::{
    parse_utoc_directory_index_from_bytes, parse_utoc_sandbox_info_from_bytes,
    scan_ucas_zen_packages_and_header, scan_ucas_zen_packages_with_required_names,
    validate_empty_pak_stub_bytes, write_uncompressed_registry_container, IoStoreReader,
    PackageToPack, UcasScanStats, UtocSandboxInfo,
};
pub use menu_card::{
    CustomCountryCard, FlagTextureCard, LevelCard, LocationCard, MenuCard, StageChannel,
    StageMenuInput, SurfacePreset, TerrainAccuracy, TextureEntry, TrackCard, VariantCard,
    TERRAIN_ACCURACY_SCHEMA,
};
pub use merger::{
    find_stock_utoc_with_menu_tables, rebuild_registry, rebuild_registry_from_utoc,
    rebuild_registry_from_utoc_with_foreign, rebuild_registry_with_foreign, ForeignMergeReport,
};
