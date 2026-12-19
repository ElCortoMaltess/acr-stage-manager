//! Pure-Rust UE 5.6 Zen IoStore (`.utoc` / `.ucas` / `.pak` stub) reader and uncompressed writer.
//! Uses `oozextract` for pure-Rust Oodle decompression when reading stock `pakchunk1-Windows.{utoc,ucas}`,
//! requiring zero proprietary DLLs (`oo2core_9_win64.dll` is never loaded or bundled).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::zen_pkg::EXPECTED_HASH_VERSION;
use crate::{RegistryError, Result};

pub const TOC_MAGIC: &[u8; 16] = b"-==--==--==--==-";
pub const TOC_VERSION_V8: u8 = 8; // ReplaceIoChunkHashWithIoHash (UE 5.6)
pub const TOC_HEADER_SIZE: u32 = 144;
pub const COMPRESSION_BLOCK_SIZE: u32 = 65536;
pub const CONTAINER_HEADER_SIGNATURE: u32 = 0x496f_436e; // "nCoI"
pub const CONTAINER_HEADER_VERSION_V5: u32 = 5; // SoftPackageReferencesOffset
pub const CHUNK_TYPE_EXPORT_BUNDLE_DATA: u8 = 1;
pub const CHUNK_TYPE_BULK_DATA_DEFAULT: u8 = 2;
pub const CHUNK_TYPE_BULK_DATA_OPTIONAL: u8 = 3;
pub const CHUNK_TYPE_CONTAINER_HEADER: u8 = 6;
pub const CONTAINER_FLAG_ENCRYPTED: u8 = 1 << 1;
pub const CONTAINER_FLAG_INDEXED: u8 = 1 << 3;
pub const MAX_PAK_STUB_BYTES: usize = 64 * 1024;

/// Exact 347-byte empty UE5 Pak v11 stub (mount point `../../../`) paired with uncompressed Zen IoStore containers.
/// `FPakInfo::PakFile_Magic` (`0x5A6F12E1` = `e1 12 6f 5a`, version `11`) sits at exact offset 143 (`EOF - 204`).
/// SHA-256: `75e7144577253917f6da7312ef5e585b12fb728226a22b0938323751a6b555cd` (matches stock UE5 / `retoc` pak stubs).
pub const EMPTY_PAK_STUB_347: [u8; 347] = [
    0x0a, 0x00, 0x00, 0x00, 0x2e, 0x2e, 0x2f, 0x2e, 0x2e, 0x2f, 0x2e, 0x2e, 0x2f, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x72, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0xfe,
    0x40, 0x57, 0x53, 0x16, 0x6f, 0x12, 0x55, 0x59, 0xe7, 0xc9, 0xac, 0x55, 0x86, 0x54, 0xf1, 0x07,
    0xc7, 0xe9, 0x01, 0x00, 0x00, 0x00, 0x7a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x90, 0x69, 0xca, 0x78, 0xe7, 0x45, 0x0a, 0x28, 0x51, 0x73,
    0x43, 0x1b, 0x3e, 0x52, 0xc5, 0xc2, 0x52, 0x99, 0xe4, 0x73, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe1,
    0x12, 0x6f, 0x5a, 0x0b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x72,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xac, 0xe8, 0x57, 0xfc, 0x06, 0x8a, 0x79, 0x1c, 0xa3,
    0x24, 0xa9, 0x9e, 0x38, 0x4f, 0x06, 0x29, 0xd1, 0x8c, 0x6c, 0x4d, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

/// Construct a 12-byte `FIoChunkId` from a 64-bit ID (stored little-endian in bytes 0..8), chunk index, and chunk type.
pub fn make_chunk_id(id: u64, chunk_index: u16, chunk_type: u8) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..8].copy_from_slice(&id.to_le_bytes());
    out[8..10].copy_from_slice(&chunk_index.to_le_bytes());
    out[10] = 0;
    out[11] = chunk_type;
    out
}

/// Construct a 12-byte `FIoChunkId` from a package ID hex string (big-endian display as printed by `retoc`,
/// e.g. `"9f289b23a7a50a23"` -> bytes `9f 28 9b 23 a7 a5 0a 23 00 00 00 01`).
pub fn make_package_chunk_id(pkg_id_be_bytes: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[0..8].copy_from_slice(&pkg_id_be_bytes.to_be_bytes());
    out[11] = CHUNK_TYPE_EXPORT_BUNDLE_DATA;
    out
}

/// Convert the raw 8-byte `FIoChunkId` prefix (as printed in hex by `retoc`) to the LE `u64` PackageId
/// stored in `ContainerHeader`.
pub fn chunk_prefix_to_package_id(pkg_id_be_bytes: u64) -> u64 {
    u64::from_le_bytes(pkg_id_be_bytes.to_be_bytes())
}

#[derive(Debug, Clone, Copy)]
struct CompressionBlock {
    offset: u64,
    compressed_size: u32,
    uncompressed_size: u32,
    compression_method_index: u8,
}

/// Read-only UE 5.6 Zen IoStore reader (`.utoc` + `.ucas`).
pub struct IoStoreReader {
    ucas_base: PathBuf,
    pub container_id: u64,
    compression_block_size: u64,
    partition_size: u64,
    chunk_index: BTreeMap<[u8; 12], (u64, u64)>,
    blocks: Vec<CompressionBlock>,
    compression_methods: Vec<String>,
}

impl IoStoreReader {
    pub fn open(utoc_path: &Path) -> Result<Self> {
        let data = fs::read(utoc_path)?;
        if data.len() < TOC_HEADER_SIZE as usize {
            return Err(RegistryError::UnsupportedGameVersion(
                "utoc shorter than 144-byte header".to_string(),
            ));
        }
        if &data[0..16] != TOC_MAGIC {
            return Err(RegistryError::UnsupportedGameVersion(
                "invalid utoc magic".to_string(),
            ));
        }
        let version = data[16];
        if version != TOC_VERSION_V8 {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "unsupported utoc version {version} (expected {TOC_VERSION_V8})"
            )));
        }

        let r_u32 = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
        let r_u64 = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().unwrap());

        let header_size = r_u32(20) as usize;
        let entry_count = r_u32(24) as usize;
        let block_count = r_u32(28) as usize;
        let block_entry_size = r_u32(32) as usize;
        let comp_method_count = r_u32(36) as usize;
        let comp_method_name_len = r_u32(40) as usize;
        let compression_block_size = r_u32(44) as u64;
        let container_id = r_u64(56);
        let seeds_count = r_u32(84) as usize;
        let partition_size = r_u64(88);
        let no_ph_count = r_u32(96) as usize;

        if header_size != TOC_HEADER_SIZE as usize
            || block_entry_size != 12
            || compression_block_size == 0
        {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "unexpected utoc header_size={header_size} block_entry_size={block_entry_size} compression_block_size={compression_block_size}"
            )));
        }

        let mut off = header_size;
        let chunk_ids_end = off
            .checked_add(entry_count.checked_mul(12).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("utoc entry_count overflow".to_string())
            })?)
            .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
        let offset_lengths_end = chunk_ids_end
            .checked_add(entry_count.checked_mul(10).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("utoc offset_lengths overflow".to_string())
            })?)
            .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
        let seeds_end = offset_lengths_end
            .checked_add(seeds_count.checked_mul(4).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("utoc seeds overflow".to_string())
            })?)
            .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
        let no_ph_end = seeds_end
            .checked_add(no_ph_count.checked_mul(4).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("utoc no_ph overflow".to_string())
            })?)
            .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
        let blocks_end = no_ph_end
            .checked_add(block_count.checked_mul(12).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("utoc blocks overflow".to_string())
            })?)
            .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
        let comp_names_end = blocks_end
            .checked_add(comp_method_count.checked_mul(comp_method_name_len).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("utoc comp_methods overflow".to_string())
            })?)
            .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;

        if comp_names_end > data.len() {
            return Err(RegistryError::UnsupportedGameVersion(
                "truncated utoc body".to_string(),
            ));
        }

        let mut chunk_index = BTreeMap::new();
        for i in 0..entry_count {
            let mut cid = [0u8; 12];
            cid.copy_from_slice(&data[off + i * 12..off + (i + 1) * 12]);
            let ol_off = chunk_ids_end + i * 10;
            let chunk_off = read_be_u40(&data[ol_off..ol_off + 5]);
            let chunk_len = read_be_u40(&data[ol_off + 5..ol_off + 10]);
            chunk_index.insert(cid, (chunk_off, chunk_len));
        }

        off = no_ph_end;
        let mut blocks = Vec::with_capacity(block_count);
        for i in 0..block_count {
            let b = &data[off + i * 12..off + (i + 1) * 12];
            let offset = read_le_u40(&b[0..5]);
            let compressed_size = read_le_u24(&b[5..8]);
            let uncompressed_size = read_le_u24(&b[8..11]);
            let compression_method_index = b[11];
            blocks.push(CompressionBlock {
                offset,
                compressed_size,
                uncompressed_size,
                compression_method_index,
            });
        }

        off = blocks_end;
        let mut compression_methods = Vec::with_capacity(comp_method_count);
        for i in 0..comp_method_count {
            let slice = &data[off + i * comp_method_name_len..off + (i + 1) * comp_method_name_len];
            let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
            compression_methods.push(String::from_utf8_lossy(&slice[..end]).into_owned());
        }

        let ucas_base = utoc_path.with_extension("ucas");
        Ok(Self {
            ucas_base,
            container_id,
            compression_block_size,
            partition_size,
            chunk_index,
            blocks,
            compression_methods,
        })
    }

    pub fn has_chunk(&self, chunk_id: &[u8; 12]) -> bool {
        self.chunk_index.contains_key(chunk_id)
    }

    pub fn read_chunk(&self, chunk_id: &[u8; 12]) -> Result<Vec<u8>> {
        let &(chunk_off, chunk_len) = self.chunk_index.get(chunk_id).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion(format!(
                "missing expected chunk {}",
                hex::encode(chunk_id)
            ))
        })?;

        let first_block = (chunk_off / self.compression_block_size) as usize;
        let offset_in_first = (chunk_off % self.compression_block_size) as usize;
        let needed_total = offset_in_first + chunk_len as usize;

        let mut assembled = Vec::with_capacity(needed_total);
        let mut block_idx = first_block;
        let mut extractor = oozextract::Extractor::new();

        while assembled.len() < needed_total {
            let blk = self.blocks.get(block_idx).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("block index out of bounds".to_string())
            })?;

            let (part_path, part_offset) = if self.partition_size == u64::MAX
                || self.partition_size == 0
                || blk.offset < self.partition_size
            {
                (self.ucas_base.clone(), blk.offset)
            } else {
                let part_idx = blk.offset / self.partition_size;
                let part_off = blk.offset % self.partition_size;
                let stem = self
                    .ucas_base
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("pakchunk");
                let p = self
                    .ucas_base
                    .with_file_name(format!("{stem}_s{part_idx}.ucas"));
                (p, part_off)
            };

            let mut f = File::open(&part_path)?;
            f.seek(SeekFrom::Start(part_offset))?;
            let mut comp_buf = vec![0u8; blk.compressed_size as usize];
            f.read_exact(&mut comp_buf)?;

            if blk.compression_method_index == 0 {
                assembled.extend_from_slice(&comp_buf);
            } else {
                let method = self
                    .compression_methods
                    .get((blk.compression_method_index - 1) as usize)
                    .map(|s| s.as_str())
                    .unwrap_or("");
                if method.eq_ignore_ascii_case("Oodle") {
                    let mut uncomp = vec![0u8; blk.uncompressed_size as usize];
                    extractor
                        .read_from_slice(&comp_buf, &mut uncomp)
                        .map_err(|e| {
                            RegistryError::Decompression(format!(
                                "Oodle decompression failed at block {block_idx}: {e:?}"
                            ))
                        })?;
                    assembled.extend_from_slice(&uncomp);
                } else {
                    return Err(RegistryError::UnsupportedGameVersion(format!(
                        "unsupported compression method '{method}'"
                    )));
                }
            }
            block_idx += 1;
        }

        Ok(assembled[offset_in_first..offset_in_first + chunk_len as usize].to_vec())
    }

    /// Read the container header chunk and return `package_id -> imported_package_ids` map.
    pub fn read_package_imports(&self) -> Result<BTreeMap<u64, Vec<u64>>> {
        let header_cid = make_chunk_id(self.container_id, 0, CHUNK_TYPE_CONTAINER_HEADER);
        let data = self.read_chunk(&header_cid)?;
        parse_container_header_imports(&data)
    }

    /// List all `(mount_point, relative_paths)` stored in this `.utoc`'s `FIoDirectoryIndexResource`.
    pub fn list_files(&self) -> Result<(String, Vec<String>)> {
        let utoc_path = self.ucas_base.with_extension("utoc");
        let data = fs::read(&utoc_path)?;
        parse_utoc_directory_index_from_bytes(&data)
    }
}

/// Compression block metadata parsed from a `.utoc` header for sandbox/ucas scanning.
#[derive(Debug, Clone, Copy)]
pub struct CompressionBlockInfo {
    pub offset: u64,
    pub compressed_size: u32,
    pub uncompressed_size: u32,
    pub compression_method_index: u8,
}

/// Complete `.utoc` TOC & DirectoryIndex structure returned for Layer 1 sandbox & `.ucas` scanning.
#[derive(Debug, Clone)]
pub struct UtocSandboxInfo {
    pub container_id: u64,
    pub container_flags: u8,
    pub compression_block_size: u64,
    pub partition_size: u64,
    pub chunk_ids: Vec<[u8; 12]>,
    pub offset_lengths: Vec<(u64, u64)>,
    pub blocks: Vec<CompressionBlockInfo>,
    pub compression_methods: Vec<String>,
    pub mount_point: String,
    /// Pairs of `(relative_path, toc_entry_index)` from `FIoDirectoryIndexResource`.
    pub dir_files: Vec<(String, u32)>,
}

/// Statistics returned by `scan_ucas_zen_packages_and_header`.
#[derive(Debug, Clone, Copy, Default)]
pub struct UcasScanStats {
    pub zen_packages_scanned: usize,
    pub names_scanned: usize,
    pub container_header_packages_verified: usize,
}

/// Parse a UE 5.6 Zen `.utoc` header, `TocChunkIds`, compression blocks, and `FIoDirectoryIndexResource`
/// directly from in-memory bytes. Fails CLOSED on:
/// - `entry_count == 0`
/// - `dir_index_size == 0`
/// - `Encrypted` container flag set
/// - `Indexed` container flag missing
/// - `compression_block_size == 0`
/// - empty `dirs` or `files` in directory index.
pub fn parse_utoc_sandbox_info_from_bytes(data: &[u8]) -> Result<UtocSandboxInfo> {
    if data.len() < TOC_HEADER_SIZE as usize {
        return Err(RegistryError::UnsupportedGameVersion(
            "utoc shorter than 144-byte header".to_string(),
        ));
    }
    if &data[0..16] != TOC_MAGIC {
        return Err(RegistryError::UnsupportedGameVersion(
            "invalid utoc magic".to_string(),
        ));
    }
    let version = data[16];
    if version != TOC_VERSION_V8 {
        return Err(RegistryError::UnsupportedGameVersion(format!(
            "unsupported utoc version {version} (expected {TOC_VERSION_V8})"
        )));
    }

    let r_u32 = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    let r_u64 = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().unwrap());
    let header_size = r_u32(20) as usize;
    let entry_count = r_u32(24) as usize;
    let block_count = r_u32(28) as usize;
    let block_entry_size = r_u32(32) as usize;
    let comp_method_count = r_u32(36) as usize;
    let comp_method_name_len = r_u32(40) as usize;
    let compression_block_size = r_u32(44) as u64;
    let dir_index_size = r_u32(48) as usize;
    let container_id = r_u64(56);
    let container_flags = data[80];
    let seeds_count = r_u32(84) as usize;
    let partition_size = r_u64(88);
    let no_ph_count = r_u32(96) as usize;

    if header_size != TOC_HEADER_SIZE as usize || block_entry_size != 12 {
        return Err(RegistryError::UnsupportedGameVersion(format!(
            "unexpected utoc header_size={header_size} block_entry_size={block_entry_size}"
        )));
    }
    if compression_block_size == 0 {
        return Err(RegistryError::UnsupportedGameVersion(
            "utoc compression_block_size must be > 0".to_string(),
        ));
    }
    if entry_count == 0 {
        return Err(RegistryError::UnsupportedGameVersion(
            "utoc entry_count is 0 (empty container rejected)".to_string(),
        ));
    }
    if (container_flags & CONTAINER_FLAG_ENCRYPTED) != 0 {
        return Err(RegistryError::UnsupportedGameVersion(
            "encrypted .utoc containers are forbidden by stage sandbox".to_string(),
        ));
    }
    if (container_flags & CONTAINER_FLAG_INDEXED) == 0 {
        return Err(RegistryError::UnsupportedGameVersion(
            "unindexed .utoc containers (missing CONTAINER_FLAG_INDEXED) are forbidden by stage sandbox"
                .to_string(),
        ));
    }
    if dir_index_size == 0 {
        return Err(RegistryError::UnsupportedGameVersion(
            "utoc dir_index_size is 0 (missing directory index rejected)".to_string(),
        ));
    }

    let chunk_ids_end = header_size
        .checked_add(entry_count.checked_mul(12).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("utoc entry_count overflow".to_string())
        })?)
        .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
    let offset_lengths_end = chunk_ids_end
        .checked_add(entry_count.checked_mul(10).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("utoc offset_lengths overflow".to_string())
        })?)
        .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
    let seeds_end = offset_lengths_end
        .checked_add(seeds_count.checked_mul(4).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("utoc seeds overflow".to_string())
        })?)
        .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
    let no_ph_end = seeds_end
        .checked_add(no_ph_count.checked_mul(4).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("utoc no_ph overflow".to_string())
        })?)
        .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
    let blocks_end = no_ph_end
        .checked_add(block_count.checked_mul(12).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("utoc blocks overflow".to_string())
        })?)
        .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
    let dir_off = blocks_end
        .checked_add(
            comp_method_count
                .checked_mul(comp_method_name_len)
                .ok_or_else(|| {
                    RegistryError::UnsupportedGameVersion("utoc comp_methods overflow".to_string())
                })?,
        )
        .ok_or_else(|| RegistryError::UnsupportedGameVersion("utoc offset overflow".to_string()))?;
    let dir_end = dir_off
        .checked_add(dir_index_size)
        .ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("utoc dir_index overflow".to_string())
        })?;
    if dir_end > data.len() {
        return Err(RegistryError::UnsupportedGameVersion(
            "truncated utoc directory index".to_string(),
        ));
    }

    let mut chunk_ids = Vec::with_capacity(entry_count.min((chunk_ids_end - header_size) / 12));
    let mut offset_lengths =
        Vec::with_capacity(entry_count.min((offset_lengths_end - chunk_ids_end) / 10));
    for i in 0..entry_count {
        let mut cid = [0u8; 12];
        cid.copy_from_slice(&data[header_size + i * 12..header_size + (i + 1) * 12]);
        chunk_ids.push(cid);
        let ol_off = chunk_ids_end + i * 10;
        let chunk_off = read_be_u40(&data[ol_off..ol_off + 5]);
        let chunk_len = read_be_u40(&data[ol_off + 5..ol_off + 10]);
        offset_lengths.push((chunk_off, chunk_len));
    }

    let mut blocks = Vec::with_capacity(block_count.min((blocks_end - no_ph_end) / 12));
    for i in 0..block_count {
        let b = &data[no_ph_end + i * 12..no_ph_end + (i + 1) * 12];
        blocks.push(CompressionBlockInfo {
            offset: read_le_u40(&b[0..5]),
            compressed_size: read_le_u24(&b[5..8]),
            uncompressed_size: read_le_u24(&b[8..11]),
            compression_method_index: b[11],
        });
    }

    let mut compression_methods = Vec::with_capacity(comp_method_count.min(64));
    for i in 0..comp_method_count {
        let slice =
            &data[blocks_end + i * comp_method_name_len..blocks_end + (i + 1) * comp_method_name_len];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        compression_methods.push(String::from_utf8_lossy(&slice[..end]).into_owned());
    }

    let (mount_point, dir_files) = parse_directory_index_with_userdata(&data[dir_off..dir_end])?;
    if dir_files.is_empty() {
        return Err(RegistryError::UnsupportedGameVersion(
            "utoc directory index contains zero files (rejected)".to_string(),
        ));
    }

    Ok(UtocSandboxInfo {
        container_id,
        container_flags,
        compression_block_size,
        partition_size,
        chunk_ids,
        offset_lengths,
        blocks,
        compression_methods,
        mount_point,
        dir_files,
    })
}

/// Pure-Rust parser for a UE 5.6 Zen `.utoc` `FIoDirectoryIndexResource` directly from in-memory bytes.
/// Fails closed on missing/empty directory index, encrypted containers, or unindexed containers.
pub fn parse_utoc_directory_index_from_bytes(data: &[u8]) -> Result<(String, Vec<String>)> {
    let info = parse_utoc_sandbox_info_from_bytes(data)?;
    let mut paths: Vec<String> = info.dir_files.into_iter().map(|(p, _)| p).collect();
    paths.sort();
    Ok((info.mount_point, paths))
}

fn parse_directory_index_with_userdata(buf: &[u8]) -> Result<(String, Vec<(String, u32)>)> {
    const NONE: u32 = u32::MAX;
    let mut pos = 0usize;

    let read_u32 = |buf: &[u8], pos: &mut usize| -> Result<u32> {
        let end = pos.checked_add(4).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("directory index offset overflow".to_string())
        })?;
        if end > buf.len() {
            return Err(RegistryError::UnsupportedGameVersion(
                "truncated directory index u32".to_string(),
            ));
        }
        let v = u32::from_le_bytes(buf[*pos..end].try_into().unwrap());
        *pos = end;
        Ok(v)
    };

    let read_fstring = |buf: &[u8], pos: &mut usize| -> Result<String> {
        let raw_len = read_u32(buf, pos)? as i32;
        if raw_len == 0 {
            return Ok(String::new());
        }
        if raw_len > 0 {
            let n = raw_len as usize;
            let end = pos.checked_add(n).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("directory index fstring overflow".to_string())
            })?;
            if end > buf.len() {
                return Err(RegistryError::UnsupportedGameVersion(
                    "truncated directory index fstring".to_string(),
                ));
            }
            let slice = buf[*pos..end].strip_suffix(&[0]).unwrap_or(&buf[*pos..end]);
            *pos = end;
            Ok(String::from_utf8_lossy(slice).into_owned())
        } else {
            let neg = raw_len.checked_neg().ok_or_else(|| {
                RegistryError::UnsupportedGameVersion(
                    "invalid i32::MIN wide directory index fstring length".to_string(),
                )
            })?;
            let chars = neg as usize;
            let nbytes = chars.checked_mul(2).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("wide fstring overflow".to_string())
            })?;
            let end = pos.checked_add(nbytes).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("wide fstring overflow".to_string())
            })?;
            if end > buf.len() {
                return Err(RegistryError::UnsupportedGameVersion(
                    "truncated wide directory index fstring".to_string(),
                ));
            }
            let mut units: Vec<u16> = buf[*pos..end]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            if units.last() == Some(&0) {
                units.pop();
            }
            *pos = end;
            Ok(String::from_utf16_lossy(&units))
        }
    };

    let mount_point = read_fstring(buf, &mut pos)?;

    let dir_count = read_u32(buf, &mut pos)? as usize;
    if dir_count == 0 || dir_count > 500_000 {
        return Err(RegistryError::UnsupportedGameVersion(format!(
            "invalid directory node count {dir_count} in utoc"
        )));
    }
    let rem_dirs = buf.len().saturating_sub(pos) / 16;
    if dir_count > rem_dirs {
        return Err(RegistryError::UnsupportedGameVersion(
            "truncated directory node table in utoc".to_string(),
        ));
    }
    let mut dirs = Vec::with_capacity(dir_count);
    for _ in 0..dir_count {
        let name_idx = read_u32(buf, &mut pos)?;
        let first_child = read_u32(buf, &mut pos)?;
        let next_sibling = read_u32(buf, &mut pos)?;
        let first_file = read_u32(buf, &mut pos)?;
        dirs.push((name_idx, first_child, next_sibling, first_file));
    }

    let file_count = read_u32(buf, &mut pos)? as usize;
    if file_count == 0 || file_count > 2_000_000 {
        return Err(RegistryError::UnsupportedGameVersion(format!(
            "invalid file node count {file_count} in utoc"
        )));
    }
    let rem_files = buf.len().saturating_sub(pos) / 12;
    if file_count > rem_files {
        return Err(RegistryError::UnsupportedGameVersion(
            "truncated file node table in utoc".to_string(),
        ));
    }
    let mut files = Vec::with_capacity(file_count);
    for _ in 0..file_count {
        let name_idx = read_u32(buf, &mut pos)?;
        let next_file = read_u32(buf, &mut pos)?;
        let user_data = read_u32(buf, &mut pos)?;
        files.push((name_idx, next_file, user_data));
    }

    let str_count = read_u32(buf, &mut pos)? as usize;
    if str_count > 2_000_000 {
        return Err(RegistryError::UnsupportedGameVersion(
            "excessive string table count in utoc".to_string(),
        ));
    }
    let rem_strs = buf.len().saturating_sub(pos) / 4;
    if str_count > rem_strs {
        return Err(RegistryError::UnsupportedGameVersion(
            "truncated string table in utoc".to_string(),
        ));
    }
    let mut strings = Vec::with_capacity(str_count);
    for _ in 0..str_count {
        strings.push(read_fstring(buf, &mut pos)?);
    }

    let mut out_files = Vec::with_capacity(file_count);
    let mut visited_dirs = vec![false; dir_count];
    let mut stack: Vec<(usize, String, usize)> = vec![(0, String::new(), 0)];

    while let Some((di, prefix, depth)) = stack.pop() {
        if depth > 64 || di >= dir_count || visited_dirs[di] {
            return Err(RegistryError::UnsupportedGameVersion(
                "invalid or cyclic directory tree in utoc".to_string(),
            ));
        }
        visited_dirs[di] = true;
        let (name_idx, first_child, _next_sibling, first_file) = dirs[di];
        let cur_prefix = if name_idx == NONE {
            prefix
        } else {
            let seg = strings.get(name_idx as usize).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("out-of-bounds dir string idx".to_string())
            })?;
            if prefix.is_empty() {
                seg.clone()
            } else {
                format!("{prefix}/{seg}")
            }
        };

        let mut f = first_file;
        let mut f_steps = 0usize;
        while f != NONE {
            if f_steps > file_count || (f as usize) >= file_count {
                return Err(RegistryError::UnsupportedGameVersion(
                    "invalid or cyclic file list in utoc".to_string(),
                ));
            }
            f_steps += 1;
            let (fn_idx, next_file, ud) = files[f as usize];
            let fname = strings.get(fn_idx as usize).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("out-of-bounds file string idx".to_string())
            })?;
            let full = if cur_prefix.is_empty() {
                fname.clone()
            } else {
                format!("{cur_prefix}/{fname}")
            };
            out_files.push((full, ud));
            f = next_file;
        }

        let mut c = first_child;
        let mut c_steps = 0usize;
        while c != NONE {
            if c_steps > dir_count || (c as usize) >= dir_count {
                return Err(RegistryError::UnsupportedGameVersion(
                    "invalid or cyclic sibling chain in utoc".to_string(),
                ));
            }
            c_steps += 1;
            let next_sib = dirs[c as usize].2;
            stack.push((c as usize, cur_prefix.clone(), depth + 1));
            c = next_sib;
        }
    }

    Ok((mount_point, out_files))
}

/// Validate that a stage `.pak` file is an empty UE5 Pak stub (`<= 64 KiB`, unencrypted, `0` mounted files).
/// Fast-paths exact `EMPTY_PAK_STUB_347` match and otherwise verifies an unencrypted UE Pak v8–v11 footer
/// whose primary index declares `entry_count == 0`.
pub fn validate_empty_pak_stub_bytes(pak_bytes: &[u8]) -> Result<()> {
    if pak_bytes.len() > MAX_PAK_STUB_BYTES {
        return Err(RegistryError::UnsupportedGameVersion(format!(
            ".pak exceeds maximum empty stub size ({} > {MAX_PAK_STUB_BYTES} bytes)",
            pak_bytes.len()
        )));
    }
    if pak_bytes == EMPTY_PAK_STUB_347 {
        return Ok(());
    }

    // Check known UE Pak v8..v11 footer sizes where FPakInfo::Magic (0x5A6F12E1) sits right after
    // EncryptionKeyGuid(16) + bEncryptedIndex(1).
    const PAK_MAGIC: u32 = 0x5A6F_12E1;
    let footer_sizes: &[usize] = &[204, 221, 196, 195, 164];
    for &fsz in footer_sizes {
        if pak_bytes.len() < fsz {
            continue;
        }
        let f_start = pak_bytes.len() - fsz;
        // Try both layout with leading 17-byte (guid+enc) and layout where magic starts at f_start
        for magic_rel in [0usize, 17usize] {
            let m_off = f_start + magic_rel;
            if m_off + 24 > pak_bytes.len() {
                continue;
            }
            let magic = u32::from_le_bytes(pak_bytes[m_off..m_off + 4].try_into().unwrap());
            if magic != PAK_MAGIC {
                continue;
            }
            if magic_rel == 17 && pak_bytes[f_start + 16] != 0 {
                return Err(RegistryError::UnsupportedGameVersion(
                    "encrypted .pak index is forbidden".to_string(),
                ));
            }
            // Also check byte before magic when magic_rel == 0 and f_start >= 1
            if magic_rel == 0 && f_start >= 1 && pak_bytes[f_start - 1] != 0 {
                return Err(RegistryError::UnsupportedGameVersion(
                    "encrypted .pak index is forbidden".to_string(),
                ));
            }
            let version = u32::from_le_bytes(pak_bytes[m_off + 4..m_off + 8].try_into().unwrap());
            if !(8..=11).contains(&version) {
                continue;
            }
            let idx_off =
                u64::from_le_bytes(pak_bytes[m_off + 8..m_off + 16].try_into().unwrap()) as usize;
            let idx_sz =
                u64::from_le_bytes(pak_bytes[m_off + 16..m_off + 24].try_into().unwrap()) as usize;
            if idx_off.checked_add(idx_sz).is_none_or(|end| end > f_start) || idx_sz < 8 {
                return Err(RegistryError::UnsupportedGameVersion(
                    "invalid .pak primary index bounds".to_string(),
                ));
            }
            // Primary index starts with MountPoint (FString: i32 len + bytes) followed by NumEntries (i32)
            let idx_buf = &pak_bytes[idx_off..idx_off + idx_sz];
            let mp_len = i32::from_le_bytes(idx_buf[0..4].try_into().unwrap());
            let mp_bytes = if mp_len >= 0 {
                mp_len as usize
            } else {
                let Some(neg) = mp_len.checked_neg() else {
                    return Err(RegistryError::UnsupportedGameVersion(
                        "invalid .pak mount point length".to_string(),
                    ));
                };
                neg.saturating_mul(2) as usize
            };
            let cnt_off = 4usize.saturating_add(mp_bytes);
            if cnt_off + 4 > idx_buf.len() {
                return Err(RegistryError::UnsupportedGameVersion(
                    "truncated .pak primary index".to_string(),
                ));
            }
            let entry_count = i32::from_le_bytes(idx_buf[cnt_off..cnt_off + 4].try_into().unwrap());
            if entry_count != 0 {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    ".pak contains {entry_count} mounted file(s); stage .pak must be an empty 0-file stub"
                )));
            }
            return Ok(());
        }
    }

    Err(RegistryError::UnsupportedGameVersion(
        ".pak is not a valid empty UE5 Pak stub (expected EMPTY_PAK_STUB_347 or 0-entry unencrypted UE Pak)".to_string(),
    ))
}

fn read_utoc_chunk_prefix<R: Read + Seek>(
    utoc: &UtocSandboxInfo,
    ucas: &mut R,
    ucas_base_offset: u64,
    chunk_idx: usize,
    max_bytes: usize,
    extractor: &mut oozextract::Extractor,
) -> Result<Vec<u8>> {
    let &(chunk_off, chunk_len) = utoc.offset_lengths.get(chunk_idx).ok_or_else(|| {
        RegistryError::UnsupportedGameVersion("chunk index out of bounds".to_string())
    })?;
    let want_len = (chunk_len as usize).min(max_bytes);
    if want_len == 0 {
        return Ok(Vec::new());
    }

    let first_block = (chunk_off / utoc.compression_block_size) as usize;
    let offset_in_first = (chunk_off % utoc.compression_block_size) as usize;
    let needed_total = offset_in_first.checked_add(want_len).ok_or_else(|| {
        RegistryError::UnsupportedGameVersion("chunk read length overflow".to_string())
    })?;

    let mut assembled = Vec::with_capacity(needed_total.min(max_bytes + 65536));
    let mut block_idx = first_block;

    while assembled.len() < needed_total {
        let blk = utoc.blocks.get(block_idx).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("utoc block index out of bounds".to_string())
        })?;
        let seek_pos = ucas_base_offset.checked_add(blk.offset).ok_or_else(|| {
            RegistryError::UnsupportedGameVersion("ucas seek offset overflow".to_string())
        })?;
        ucas.seek(SeekFrom::Start(seek_pos))?;
        let mut comp_buf = vec![0u8; blk.compressed_size as usize];
        ucas.read_exact(&mut comp_buf)?;

        if blk.compression_method_index == 0 {
            assembled.extend_from_slice(&comp_buf);
        } else {
            let method = utoc
                .compression_methods
                .get((blk.compression_method_index - 1) as usize)
                .map(|s| s.as_str())
                .unwrap_or("");
            if method.eq_ignore_ascii_case("Oodle") {
                let mut uncomp = vec![0u8; blk.uncompressed_size as usize];
                extractor
                    .read_from_slice(&comp_buf, &mut uncomp)
                    .map_err(|e| {
                        RegistryError::Decompression(format!(
                            "Oodle decompression failed at block {block_idx}: {e:?}"
                        ))
                    })?;
                assembled.extend_from_slice(&uncomp);
            } else {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    "unsupported compression method '{method}'"
                )));
            }
        }
        block_idx += 1;
    }

    Ok(assembled[offset_in_first..offset_in_first + want_len].to_vec())
}

fn find_forbidden_in_raw_bytes(data: &[u8], forbidden_lower: &[&str]) -> Option<String> {
    let ascii_lower: Vec<u8> = data.iter().map(|b| b.to_ascii_lowercase()).collect();
    for &kw in forbidden_lower {
        let kb = kw.as_bytes();
        if !kb.is_empty() && ascii_lower.windows(kb.len()).any(|w| w == kb) {
            return Some(kw.to_string());
        }
        // Also check UTF-16LE encoding
        let wide: Vec<u8> = kb.iter().flat_map(|&b| [b, 0u8]).collect();
        if !wide.is_empty() && ascii_lower.windows(wide.len()).any(|w| w == wide.as_slice()) {
            return Some(kw.to_string());
        }
    }
    None
}

/// Scan the `.ucas` backing a validated `UtocSandboxInfo`:
/// 1. Verifies every `FPackageId` inside `ContainerHeader` (`chunk_type == 6`) is in `allowed_pkg_ids`.
/// 2. Parses the Zen `NameMap` of every `ExportBundleData` chunk (`chunk_type == 1`) and hard-rejects
///    any reference to `forbidden_names_lower` (e.g. `ExecuteConsoleCommand`, `LaunchURL`, `FPlatformProcess`, ...).
pub fn scan_ucas_zen_packages_and_header<R: Read + Seek>(
    utoc: &UtocSandboxInfo,
    ucas: &mut R,
    ucas_base_offset: u64,
    allowed_pkg_ids: &BTreeSet<u64>,
    forbidden_names_lower: &[&str],
) -> Result<UcasScanStats> {
    let empty_req: BTreeMap<usize, &str> = BTreeMap::new();
    scan_ucas_zen_packages_with_required_names(
        utoc,
        ucas,
        ucas_base_offset,
        allowed_pkg_ids,
        forbidden_names_lower,
        &empty_req,
    )
}

/// Extended variant of [`scan_ucas_zen_packages_and_header`] that additionally asserts every chunk
/// index present in `required_names_lower` is a valid UE5 Zen package whose NameMap contains the
/// required lowercase FName (e.g. `"texture2d"` for custom country flag assets).
pub fn scan_ucas_zen_packages_with_required_names<R: Read + Seek>(
    utoc: &UtocSandboxInfo,
    ucas: &mut R,
    ucas_base_offset: u64,
    allowed_pkg_ids: &BTreeSet<u64>,
    forbidden_names_lower: &[&str],
    required_names_lower: &BTreeMap<usize, &str>,
) -> Result<UcasScanStats> {
    const MAX_HEADER_SCAN_BYTES: usize = 4 * 1024 * 1024; // 4 MiB cap per package header
    const MAX_CONTAINER_HEADER_BYTES: usize = 16 * 1024 * 1024;
    let mut extractor = oozextract::Extractor::new();
    let mut stats = UcasScanStats::default();

    for (idx, cid) in utoc.chunk_ids.iter().enumerate() {
        let chunk_type = cid[11];
        if chunk_type == CHUNK_TYPE_CONTAINER_HEADER {
            let hdr_bytes = read_utoc_chunk_prefix(
                utoc,
                ucas,
                ucas_base_offset,
                idx,
                MAX_CONTAINER_HEADER_BYTES,
                &mut extractor,
            )?;
            let imports = parse_container_header_imports(&hdr_bytes)?;
            for &pid in imports.keys() {
                if !allowed_pkg_ids.contains(&pid) {
                    return Err(RegistryError::UnsupportedGameVersion(format!(
                        "ContainerHeader references unindexed or disallowed PackageId {pid:#018x}"
                    )));
                }
                stats.container_header_packages_verified += 1;
            }
            continue;
        }

        if chunk_type != CHUNK_TYPE_EXPORT_BUNDLE_DATA {
            continue;
        }

        // Fast-read first 64 KiB (covers >99% of UE5 Zen package headers in 1 seek)
        let mut data = read_utoc_chunk_prefix(
            utoc,
            ucas,
            ucas_base_offset,
            idx,
            65536,
            &mut extractor,
        )?;

        if data.len() < 76 {
            if let Some(hit) = find_forbidden_in_raw_bytes(&data, forbidden_names_lower) {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    "dangerous execution sink '{hit}' detected in chunk #{idx}"
                )));
            }
            continue;
        }

        let has_ver = u32::from_le_bytes(data[0..4].try_into().unwrap());
        let imp_pub_off = u32::from_le_bytes(data[24..28].try_into().unwrap()) as usize;

        if imp_pub_off > data.len() && imp_pub_off <= MAX_HEADER_SCAN_BYTES {
            data = read_utoc_chunk_prefix(
                utoc,
                ucas,
                ucas_base_offset,
                idx,
                imp_pub_off,
                &mut extractor,
            )?;
        }

        let nm_start_opt: Option<usize> = if has_ver == 0 {
            if data.len() >= 76
                && u64::from_le_bytes(data[68..76].try_into().unwrap()) == EXPECTED_HASH_VERSION
            {
                Some(60)
            } else {
                None
            }
        } else {
            let mut found = None;
            if data.len() >= 72 {
                let cv_cnt = u32::from_le_bytes(data[68..72].try_into().unwrap()) as usize;
                if let Some(p) = cv_cnt
                    .checked_mul(20)
                    .and_then(|v| v.checked_add(80))
                {
                    if p + 16 <= data.len()
                        && u64::from_le_bytes(data[p + 8..p + 16].try_into().unwrap())
                            == EXPECTED_HASH_VERSION
                    {
                        found = Some(p);
                    }
                }
            }
            if found.is_none() {
                let needle = EXPECTED_HASH_VERSION.to_le_bytes();
                let search_end = data.len().min(imp_pub_off.max(256));
                if search_end > 68 {
                    if let Some(rel) = data[60..search_end]
                        .windows(8)
                        .position(|w| w == needle)
                    {
                        let hv_pos = 60 + rel;
                        if hv_pos >= 68 {
                            found = Some(hv_pos - 8);
                        }
                    }
                }
            }
            found
        };

        let Some(nm_start) = nm_start_opt else {
            // Non-Zen synthetic stub (used in unit tests) or malformed payload:
            // scan raw bytes for forbidden symbols and reject large unparseable blobs.
            if let Some(hit) = find_forbidden_in_raw_bytes(&data, forbidden_names_lower) {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    "dangerous execution sink '{hit}' detected in chunk #{idx}"
                )));
            }
            if let Some(&req_name) = required_names_lower.get(&idx) {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    "chunk #{idx} is not a valid UE5 Zen package (missing NameMap / required '{req_name}')"
                )));
            }
            if data.len() > 4096 {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    "unparseable non-Zen ExportBundleData chunk #{idx} ({} bytes) rejected by sandbox",
                    data.len()
                )));
            }
            continue;
        };

        let count = u32::from_le_bytes(data[nm_start..nm_start + 4].try_into().unwrap()) as usize;
        let Some(hashes_end) = nm_start
            .checked_add(16)
            .and_then(|p| count.checked_mul(8).and_then(|n| p.checked_add(n)))
        else {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "NameMap count overflow in chunk #{idx}"
            )));
        };
        let Some(headers_end) = count
            .checked_mul(2)
            .and_then(|n| hashes_end.checked_add(n))
        else {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "NameMap headers overflow in chunk #{idx}"
            )));
        };
        if headers_end > data.len() {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "truncated Zen NameMap in chunk #{idx}"
            )));
        }

        let mut pos = headers_end;
        let required_for_chunk = required_names_lower.get(&idx).copied();
        let mut found_required = required_for_chunk.is_none();
        stats.zen_packages_scanned += 1;
        for i in 0..count {
            let h = u16::from_le_bytes(
                data[hashes_end + i * 2..hashes_end + (i + 1) * 2]
                    .try_into()
                    .unwrap(),
            );
            let b0 = (h & 0xff) as u8;
            let b1 = ((h >> 8) & 0xff) as u8;
            let is_wide = (b0 & 0x80) != 0;
            let slen = (((b0 & 0x7f) as usize) << 8) | (b1 as usize);

            let name_lower = if is_wide {
                let nbytes = slen.checked_mul(2).ok_or_else(|| {
                    RegistryError::UnsupportedGameVersion("wide NameMap len overflow".to_string())
                })?;
                let end = pos.checked_add(nbytes).ok_or_else(|| {
                    RegistryError::UnsupportedGameVersion("wide NameMap off overflow".to_string())
                })?;
                if end > data.len() {
                    return Err(RegistryError::UnsupportedGameVersion(format!(
                        "truncated wide NameMap entry in chunk #{idx}"
                    )));
                }
                let units: Vec<u16> = data[pos..end]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                pos = end;
                String::from_utf16_lossy(&units).to_ascii_lowercase()
            } else {
                let end = pos.checked_add(slen).ok_or_else(|| {
                    RegistryError::UnsupportedGameVersion("narrow NameMap off overflow".to_string())
                })?;
                if end > data.len() {
                    return Err(RegistryError::UnsupportedGameVersion(format!(
                        "truncated narrow NameMap entry in chunk #{idx}"
                    )));
                }
                let s: String = data[pos..end]
                    .iter()
                    .map(|&b| (b as char).to_ascii_lowercase())
                    .collect();
                pos = end;
                s
            };
            stats.names_scanned += 1;

            if let Some(req) = required_for_chunk {
                if name_lower == req {
                    found_required = true;
                }
            }

            for &kw in forbidden_names_lower {
                if name_lower.contains(kw) {
                    return Err(RegistryError::UnsupportedGameVersion(format!(
                        "forbidden dangerous symbol '{kw}' found in Zen package chunk #{idx} NameMap entry '{name_lower}'"
                    )));
                }
            }
        }
        if let Some(req) = required_for_chunk {
            if !found_required {
                return Err(RegistryError::UnsupportedGameVersion(format!(
                    "Zen package chunk #{idx} missing required NameMap entry '{req}'"
                )));
            }
        }
    }

    Ok(stats)
}

fn parse_container_header_imports(data: &[u8]) -> Result<BTreeMap<u64, Vec<u64>>> {
    if data.len() < 20 {
        return Err(RegistryError::UnsupportedGameVersion(
            "container header too short".to_string(),
        ));
    }
    let sig = u32::from_le_bytes(data[0..4].try_into().unwrap());
    if sig != CONTAINER_HEADER_SIGNATURE {
        return Err(RegistryError::UnsupportedGameVersion(format!(
            "unexpected container header signature {sig:#x}"
        )));
    }
    let pkg_count = u32::from_le_bytes(data[16..20].try_into().unwrap()) as usize;
    let mut off = 20;
    if off + pkg_count * 8 + 4 > data.len() {
        return Err(RegistryError::UnsupportedGameVersion(
            "truncated container header package ids".to_string(),
        ));
    }
    let mut pkg_ids = Vec::with_capacity(pkg_count);
    for i in 0..pkg_count {
        pkg_ids.push(u64::from_le_bytes(
            data[off + i * 8..off + (i + 1) * 8].try_into().unwrap(),
        ));
    }
    off += pkg_count * 8;
    let store_entries_size = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
    off += 4;
    if off + store_entries_size > data.len() {
        return Err(RegistryError::UnsupportedGameVersion(
            "truncated container header store entries".to_string(),
        ));
    }
    let se = &data[off..off + store_entries_size];
    let mut map = BTreeMap::new();
    for (i, &pid) in pkg_ids.iter().enumerate() {
        let entry_off = i * 16;
        if entry_off + 16 > se.len() {
            break;
        }
        let imp_cnt = u32::from_le_bytes(se[entry_off..entry_off + 4].try_into().unwrap()) as usize;
        let imp_rel =
            u32::from_le_bytes(se[entry_off + 4..entry_off + 8].try_into().unwrap()) as usize;
        let mut imports = Vec::with_capacity(imp_cnt);
        if imp_cnt > 0 {
            let arr_off = entry_off + imp_rel;
            if arr_off + imp_cnt * 8 <= se.len() {
                for j in 0..imp_cnt {
                    imports.push(u64::from_le_bytes(
                        se[arr_off + j * 8..arr_off + (j + 1) * 8]
                            .try_into()
                            .unwrap(),
                    ));
                }
            }
        }
        map.insert(pid, imports);
    }
    Ok(map)
}

/// Package entry to pack into an uncompressed Zen IoStore container.
pub struct PackageToPack {
    /// Raw 8-byte chunk ID prefix as displayed in hex by `retoc` (big-endian u64, e.g. `0x9f289b23a7a50a23`).
    pub chunk_id_be: u64,
    /// Relative path under mount point `../../../`, e.g. `"acr/Content/Data/Database/Main/Common/DT_Levels.uasset"`.
    pub relative_path: String,
    /// Imported package IDs for `FFilePackageStoreEntry` in `ContainerHeader`.
    pub imported_packages: Vec<u64>,
    /// Serialized Zen package bytes.
    pub data: Vec<u8>,
}

/// Write an uncompressed UE 5.6 Zen IoStore container (`<stem>.utoc`, `<stem>.ucas`, `<stem>.pak`).
pub fn write_uncompressed_registry_container(
    out_dir: &Path,
    base_name: &str,
    packages: &[PackageToPack],
) -> Result<(PathBuf, PathBuf, PathBuf)> {
    fs::create_dir_all(out_dir)?;
    let utoc_path = out_dir.join(format!("{base_name}.utoc"));
    let ucas_path = out_dir.join(format!("{base_name}.ucas"));
    let pak_path = out_dir.join(format!("{base_name}.pak"));

    // Deterministic UE5 FIoContainerId::FromName(base_name) = CityHash64(UTF-16LE(lowercase(base_name))).
    // CRITICAL: UE5 FPackageStore looks up ContainerHeader using this exact UTF-16LE CityHash64!
    let container_id = crate::cityhash::ue_container_id(base_name);

    // Build ContainerHeader chunk (version 5 = SoftPackageReferencesOffset).
    let container_header_bytes = build_container_header_v5(container_id, packages);
    let container_header_cid = make_chunk_id(container_id, 0, CHUNK_TYPE_CONTAINER_HEADER);

    // Collect all chunks: the packages + the ContainerHeader chunk.
    struct ChunkItem<'a> {
        cid: [u8; 12],
        path: Option<&'a str>,
        data: &'a [u8],
    }

    let mut chunks: Vec<ChunkItem<'_>> = Vec::with_capacity(packages.len() + 1);
    for pkg in packages {
        chunks.push(ChunkItem {
            cid: make_package_chunk_id(pkg.chunk_id_be),
            path: Some(&pkg.relative_path),
            data: &pkg.data,
        });
    }
    chunks.push(ChunkItem {
        cid: container_header_cid,
        path: None,
        data: &container_header_bytes,
    });

    // Write .ucas and record uncompressed 65536-byte blocks + chunk offset/lengths + BLAKE3-160 FIoHash.
    let mut ucas_file = File::create(&ucas_path)?;
    let mut blocks: Vec<CompressionBlock> = Vec::new();
    let mut offset_lengths: Vec<(u64, u64)> = Vec::with_capacity(chunks.len());
    let mut chunk_metas: Vec<[u8; 24]> = Vec::with_capacity(chunks.len());
    let mut ucas_cursor: u64 = 0;

    for ch in &chunks {
        let chunk_start_block = blocks.len() as u64;
        let chunk_uncomp_offset = chunk_start_block * COMPRESSION_BLOCK_SIZE as u64;
        let chunk_len = ch.data.len() as u64;
        offset_lengths.push((chunk_uncomp_offset, chunk_len));

        // Split chunk into <= 65536-byte uncompressed blocks.
        if ch.data.is_empty() {
            blocks.push(CompressionBlock {
                offset: ucas_cursor,
                compressed_size: 0,
                uncompressed_size: 0,
                compression_method_index: 0,
            });
        } else {
            for slice in ch.data.chunks(COMPRESSION_BLOCK_SIZE as usize) {
                ucas_file.write_all(slice)?;
                blocks.push(CompressionBlock {
                    offset: ucas_cursor,
                    compressed_size: slice.len() as u32,
                    uncompressed_size: slice.len() as u32,
                    compression_method_index: 0,
                });
                ucas_cursor += slice.len() as u64;
            }
        }

        // FIoStoreTocEntryMeta (v8 = 24 bytes: 20-byte BLAKE3-160 FIoHash + 1-byte flags + 3 pad)
        let hash = blake3::hash(ch.data);
        let mut meta = [0u8; 24];
        meta[0..20].copy_from_slice(&hash.as_bytes()[0..20]);
        meta[20] = 0; // EIoChunkMetaFlags::None
        chunk_metas.push(meta);
    }
    ucas_file.flush()?;
    drop(ucas_file);

    // Build DirectoryIndex for all chunks with paths.
    let mut file_entries: Vec<(&str, u32)> = Vec::new();
    for (idx, ch) in chunks.iter().enumerate() {
        if let Some(p) = ch.path {
            file_entries.push((p, idx as u32));
        }
    }
    let dir_index_bytes = build_directory_index("../../../", &file_entries);

    // Serialize .utoc (v8)
    let mut utoc = Vec::new();
    // 144-byte FIoStoreTocHeader
    utoc.extend_from_slice(TOC_MAGIC); // 0..16
    utoc.push(TOC_VERSION_V8); // 16
    utoc.push(0); // 17
    utoc.extend_from_slice(&0u16.to_le_bytes()); // 18..20
    utoc.extend_from_slice(&TOC_HEADER_SIZE.to_le_bytes()); // 20..24
    utoc.extend_from_slice(&(chunks.len() as u32).to_le_bytes()); // 24..28
    utoc.extend_from_slice(&(blocks.len() as u32).to_le_bytes()); // 28..32
    utoc.extend_from_slice(&12u32.to_le_bytes()); // 32..36
    utoc.extend_from_slice(&0u32.to_le_bytes()); // 36..40 (0 compression methods = uncompressed)
    utoc.extend_from_slice(&32u32.to_le_bytes()); // 40..44
    utoc.extend_from_slice(&COMPRESSION_BLOCK_SIZE.to_le_bytes()); // 44..48
    utoc.extend_from_slice(&(dir_index_bytes.len() as u32).to_le_bytes()); // 48..52
    utoc.extend_from_slice(&1u32.to_le_bytes()); // 52..56 partition_count
    utoc.extend_from_slice(&container_id.to_le_bytes()); // 56..64
    utoc.extend_from_slice(&[0u8; 16]); // 64..80 encryption_key_guid
    utoc.push(CONTAINER_FLAG_INDEXED); // 80
    utoc.extend_from_slice(&[0u8; 3]); // 81..84
    utoc.extend_from_slice(&0u32.to_le_bytes()); // 84..88 perfect_hash_seeds_count
    utoc.extend_from_slice(&u64::MAX.to_le_bytes()); // 88..96 partition_size
    utoc.extend_from_slice(&0u32.to_le_bytes()); // 96..100 chunks_without_perfect_hash_count
    utoc.extend_from_slice(&[0u8; 44]); // 100..144 reserved
    debug_assert_eq!(utoc.len(), 144);

    // Chunk IDs
    for ch in &chunks {
        utoc.extend_from_slice(&ch.cid);
    }
    // Offset & lengths (big-endian u40 + u40)
    for &(off, len) in &offset_lengths {
        write_be_u40(&mut utoc, off);
        write_be_u40(&mut utoc, len);
    }
    // Compression blocks (12 bytes each)
    for blk in &blocks {
        write_le_u40(&mut utoc, blk.offset);
        write_le_u24(&mut utoc, blk.compressed_size);
        write_le_u24(&mut utoc, blk.uncompressed_size);
        utoc.push(blk.compression_method_index);
    }
    // Directory index
    utoc.extend_from_slice(&dir_index_bytes);
    // Chunk metas (24 bytes each)
    for meta in &chunk_metas {
        utoc.extend_from_slice(meta);
    }

    fs::write(&utoc_path, &utoc)?;
    fs::write(&pak_path, EMPTY_PAK_STUB_347)?;

    Ok((utoc_path, ucas_path, pak_path))
}

fn build_container_header_v5(container_id: u64, packages: &[PackageToPack]) -> Vec<u8> {
    // CRITICAL (UE5 FIoStorePackageStore): ContainerHeader.PackageIds MUST be strictly sorted
    // ascending as u64 (and StoreEntries in the matching sorted order) for Algo::BinarySearch!
    let mut sorted_pkgs: Vec<(u64, &PackageToPack)> = packages
        .iter()
        .map(|pkg| (chunk_prefix_to_package_id(pkg.chunk_id_be), pkg))
        .collect();
    sorted_pkgs.sort_by_key(|&(pid, _)| pid);

    let mut out = Vec::new();
    out.extend_from_slice(&CONTAINER_HEADER_SIGNATURE.to_le_bytes());
    out.extend_from_slice(&CONTAINER_HEADER_VERSION_V5.to_le_bytes());
    out.extend_from_slice(&container_id.to_le_bytes());
    out.extend_from_slice(&(sorted_pkgs.len() as u32).to_le_bytes());

    for &(pid, _) in &sorted_pkgs {
        out.extend_from_slice(&pid.to_le_bytes());
    }

    // Build StoreEntries buffer: sorted_pkgs.len() * 16 bytes header + trailing imported_packages u64s
    let header_table_bytes = sorted_pkgs.len() * 16;
    let mut extra_data = Vec::new();
    let mut entries_buf = Vec::with_capacity(header_table_bytes);

    for (i, &(_, pkg)) in sorted_pkgs.iter().enumerate() {
        let entry_pos = i * 16;
        if pkg.imported_packages.is_empty() {
            entries_buf.extend_from_slice(&0u32.to_le_bytes());
            entries_buf.extend_from_slice(&0u32.to_le_bytes());
        } else {
            let target_pos = header_table_bytes + extra_data.len();
            let rel_off = (target_pos - entry_pos) as u32;
            entries_buf.extend_from_slice(&(pkg.imported_packages.len() as u32).to_le_bytes());
            entries_buf.extend_from_slice(&rel_off.to_le_bytes());
            for &imp in &pkg.imported_packages {
                extra_data.extend_from_slice(&imp.to_le_bytes());
            }
        }
        // shader_map_hashes_count = 0, offset = 0
        entries_buf.extend_from_slice(&0u32.to_le_bytes());
        entries_buf.extend_from_slice(&0u32.to_le_bytes());
    }
    entries_buf.extend_from_slice(&extra_data);

    out.extend_from_slice(&(entries_buf.len() as u32).to_le_bytes());
    out.extend_from_slice(&entries_buf);

    // OptionalSegmentPackageIds (0), OptionalSegmentStoreEntries (0), RedirectsNameMap (0),
    // CulturePackageMap (0), PackageRedirects (0)
    for _ in 0..5 {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    // SoftPackageReferencesOffset (u64 offset to the 4-byte empty array at the end)
    let soft_refs_offset = (out.len() + 16) as u64;
    out.extend_from_slice(&soft_refs_offset.to_le_bytes());
    out.extend_from_slice(&4u64.to_le_bytes()); // size = 4 bytes
    out.extend_from_slice(&0u32.to_le_bytes()); // 0 soft package references

    // Match retoc UE 5.6 ContainerHeader 16-byte alignment (all 11 working retoc containers have len % 16 == 0).
    while out.len() % 16 != 0 {
        out.push(0);
    }

    out
}

/// Build UE5 IoStore `FIoDirectoryIndexResource`.
fn build_directory_index(mount_point: &str, files: &[(&str, u32)]) -> Vec<u8> {
    const NONE: u32 = u32::MAX;

    struct DirNode {
        name_idx: u32,
        first_child: u32,
        next_sibling: u32,
        first_file: u32,
    }
    struct FileNode {
        name_idx: u32,
        next_file: u32,
        user_data: u32,
    }

    let mut string_table: Vec<String> = Vec::new();
    let mut string_map: BTreeMap<String, u32> = BTreeMap::new();
    let mut intern = |s: &str| -> u32 {
        if let Some(&idx) = string_map.get(s) {
            return idx;
        }
        let idx = string_table.len() as u32;
        string_table.push(s.to_string());
        string_map.insert(s.to_string(), idx);
        idx
    };

    let mut dirs: Vec<DirNode> = vec![DirNode {
        name_idx: NONE,
        first_child: NONE,
        next_sibling: NONE,
        first_file: NONE,
    }];
    let mut file_nodes: Vec<FileNode> = Vec::new();

    for &(rel_path, user_data) in files {
        let parts: Vec<&str> = rel_path.split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            continue;
        }
        let mut cur_dir = 0usize;
        for &dir_name in &parts[..parts.len() - 1] {
            let name_idx = intern(dir_name);
            // Search existing children of cur_dir
            let mut found = None;
            let mut child = dirs[cur_dir].first_child;
            while child != NONE {
                if dirs[child as usize].name_idx == name_idx {
                    found = Some(child as usize);
                    break;
                }
                child = dirs[child as usize].next_sibling;
            }
            if let Some(existing) = found {
                cur_dir = existing;
            } else {
                let new_idx = dirs.len() as u32;
                let prev_first = dirs[cur_dir].first_child;
                dirs.push(DirNode {
                    name_idx,
                    first_child: NONE,
                    next_sibling: prev_first,
                    first_file: NONE,
                });
                dirs[cur_dir].first_child = new_idx;
                cur_dir = new_idx as usize;
            }
        }
        let file_name_idx = intern(parts[parts.len() - 1]);
        let new_file_idx = file_nodes.len() as u32;
        let prev_first_file = dirs[cur_dir].first_file;
        file_nodes.push(FileNode {
            name_idx: file_name_idx,
            next_file: prev_first_file,
            user_data,
        });
        dirs[cur_dir].first_file = new_file_idx;
    }

    let mut out = Vec::new();
    write_fstring(&mut out, mount_point);
    out.extend_from_slice(&(dirs.len() as u32).to_le_bytes());
    for d in &dirs {
        out.extend_from_slice(&d.name_idx.to_le_bytes());
        out.extend_from_slice(&d.first_child.to_le_bytes());
        out.extend_from_slice(&d.next_sibling.to_le_bytes());
        out.extend_from_slice(&d.first_file.to_le_bytes());
    }
    out.extend_from_slice(&(file_nodes.len() as u32).to_le_bytes());
    for f in &file_nodes {
        out.extend_from_slice(&f.name_idx.to_le_bytes());
        out.extend_from_slice(&f.next_file.to_le_bytes());
        out.extend_from_slice(&f.user_data.to_le_bytes());
    }
    out.extend_from_slice(&(string_table.len() as u32).to_le_bytes());
    for s in &string_table {
        write_fstring(&mut out, s);
    }
    out
}

fn write_fstring(out: &mut Vec<u8>, s: &str) {
    let len = (s.len() + 1) as i32;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    out.push(0);
}

fn read_be_u40(b: &[u8]) -> u64 {
    ((b[0] as u64) << 32)
        | ((b[1] as u64) << 24)
        | ((b[2] as u64) << 16)
        | ((b[3] as u64) << 8)
        | (b[4] as u64)
}

fn write_be_u40(out: &mut Vec<u8>, v: u64) {
    out.push(((v >> 32) & 0xff) as u8);
    out.push(((v >> 24) & 0xff) as u8);
    out.push(((v >> 16) & 0xff) as u8);
    out.push(((v >> 8) & 0xff) as u8);
    out.push((v & 0xff) as u8);
}

fn read_le_u40(b: &[u8]) -> u64 {
    (b[0] as u64)
        | ((b[1] as u64) << 8)
        | ((b[2] as u64) << 16)
        | ((b[3] as u64) << 24)
        | ((b[4] as u64) << 32)
}

fn write_le_u40(out: &mut Vec<u8>, v: u64) {
    out.push((v & 0xff) as u8);
    out.push(((v >> 8) & 0xff) as u8);
    out.push(((v >> 16) & 0xff) as u8);
    out.push(((v >> 24) & 0xff) as u8);
    out.push(((v >> 32) & 0xff) as u8);
}

fn read_le_u24(b: &[u8]) -> u32 {
    (b[0] as u32) | ((b[1] as u32) << 8) | ((b[2] as u32) << 16)
}

fn write_le_u24(out: &mut Vec<u8>, v: u32) {
    out.push((v & 0xff) as u8);
    out.push(((v >> 8) & 0xff) as u8);
    out.push(((v >> 16) & 0xff) as u8);
}
