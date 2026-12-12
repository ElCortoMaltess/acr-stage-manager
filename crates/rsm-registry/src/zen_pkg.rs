//! Pure-Rust UE 5.6 Zen package header + NameMap parser and patcher for single-export `UDataTable` packages.

use std::collections::HashMap;

use crate::cityhash::ue_name_hash;
use crate::{RegistryError, Result};

pub const PACKAGE_FILE_TAG: u32 = 0x9E2A_83C1;
pub const EXPECTED_HASH_VERSION: u64 = 0x0000_0000_C164_0000;

/// Parsed UE 5.6 Zen `UDataTable` package ready for NameMap additions and export-data replacement.
#[derive(Debug, Clone)]
pub struct ZenDataTablePackage {
    summary_u32s: [u32; 15],
    orig_name_count: usize,
    pub names: Vec<String>,
    name_lookup: HashMap<String, u32>,
    /// Exact bytes from `imported_public_export_hashes_offset` through `header_size`.
    header_tail: Vec<u8>,
    /// Export data bytes (excluding the trailing 4-byte `PACKAGE_FILE_TAG`).
    pub export_data: Vec<u8>,
}

impl ZenDataTablePackage {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 80 {
            return Err(RegistryError::UnsupportedGameVersion(
                "Zen package shorter than 80 bytes".to_string(),
            ));
        }

        let tag = u32::from_le_bytes(data[data.len() - 4..].try_into().unwrap());
        if tag != PACKAGE_FILE_TAG {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "missing PACKAGE_FILE_TAG (got {tag:#x})"
            )));
        }

        let mut summary_u32s = [0u32; 15];
        for (i, slot) in summary_u32s.iter_mut().enumerate() {
            *slot = u32::from_le_bytes(data[i * 4..(i + 1) * 4].try_into().unwrap());
        }

        let has_ver = summary_u32s[0];
        if has_ver != 0 {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "unexpected bHasVersioningInfo={has_ver}"
            )));
        }

        let header_size = summary_u32s[1] as usize;
        let imp_pub_off = summary_u32s[6] as usize;
        let exp_map_off = summary_u32s[8] as usize;
        let exp_bnd_off = summary_u32s[9] as usize;

        if header_size > data.len() - 4 || imp_pub_off > header_size || exp_map_off < imp_pub_off {
            return Err(RegistryError::UnsupportedGameVersion(
                "invalid Zen package summary offsets".to_string(),
            ));
        }

        if exp_bnd_off < exp_map_off || (exp_bnd_off - exp_map_off) != 72 {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "expected single 72-byte ExportMap entry, got {} bytes",
                exp_bnd_off.saturating_sub(exp_map_off)
            )));
        }

        // Parse NameMap at offset 60
        let mut pos = 60usize;
        let count = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let _num_string_bytes = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap());
        let hash_version = u64::from_le_bytes(data[pos + 8..pos + 16].try_into().unwrap());
        if hash_version != EXPECTED_HASH_VERSION {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "unexpected NameMap hash_version {hash_version:#x}"
            )));
        }
        pos += 16;

        let hashes_end = pos
            .checked_add(count.checked_mul(8).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("NameMap count overflow".to_string())
            })?)
            .ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("NameMap offset overflow".to_string())
            })?;
        let headers_end = hashes_end
            .checked_add(count.checked_mul(2).ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("NameMap headers overflow".to_string())
            })?)
            .ok_or_else(|| {
                RegistryError::UnsupportedGameVersion("NameMap headers overflow".to_string())
            })?;
        if headers_end > imp_pub_off {
            return Err(RegistryError::UnsupportedGameVersion(
                "truncated NameMap".to_string(),
            ));
        }

        let cap = count.min((imp_pub_off.saturating_sub(pos)) / 10);
        let mut headers = Vec::with_capacity(cap);
        for i in 0..count {
            headers.push(u16::from_le_bytes(
                data[hashes_end + i * 2..hashes_end + (i + 1) * 2]
                    .try_into()
                    .unwrap(),
            ));
        }

        pos = headers_end;
        let mut names = Vec::with_capacity(cap);
        let mut name_lookup = HashMap::with_capacity(cap.saturating_mul(2));
        for (idx, h) in headers.into_iter().enumerate() {
            let b0 = (h & 0xff) as u8;
            let b1 = ((h >> 8) & 0xff) as u8;
            let is_wide = (b0 & 0x80) != 0;
            let slen = (((b0 & 0x7f) as usize) << 8) | (b1 as usize);
            let s = if is_wide {
                let nbytes = slen.checked_mul(2).ok_or_else(|| {
                    RegistryError::UnsupportedGameVersion("wide NameMap len overflow".to_string())
                })?;
                let end = pos.checked_add(nbytes).ok_or_else(|| {
                    RegistryError::UnsupportedGameVersion("wide NameMap offset overflow".to_string())
                })?;
                if end > imp_pub_off {
                    return Err(RegistryError::UnsupportedGameVersion(
                        "truncated wide NameMap entry".to_string(),
                    ));
                }
                let units: Vec<u16> = data[pos..end]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                pos = end;
                String::from_utf16_lossy(&units)
            } else {
                let end = pos.checked_add(slen).ok_or_else(|| {
                    RegistryError::UnsupportedGameVersion("narrow NameMap offset overflow".to_string())
                })?;
                if end > imp_pub_off {
                    return Err(RegistryError::UnsupportedGameVersion(
                        "truncated narrow NameMap entry".to_string(),
                    ));
                }
                let s: String = data[pos..end].iter().map(|&b| b as char).collect();
                pos = end;
                s
            };
            name_lookup
                .entry(s.to_ascii_lowercase())
                .or_insert(idx as u32);
            names.push(s);
        }

        // Verify ExportMap[0].CookedSerialSize matches export_data length
        let export_data = data[header_size..data.len() - 4].to_vec();
        let cooked_serial_size =
            u64::from_le_bytes(data[exp_map_off + 8..exp_map_off + 16].try_into().unwrap())
                as usize;
        if cooked_serial_size != export_data.len() {
            return Err(RegistryError::UnsupportedGameVersion(format!(
                "ExportMap CookedSerialSize ({cooked_serial_size}) != export_data len ({})",
                export_data.len()
            )));
        }

        let header_tail = data[imp_pub_off..header_size].to_vec();

        let orig_name_count = names.len();
        Ok(Self {
            summary_u32s,
            orig_name_count,
            names,
            name_lookup,
            header_tail,
            export_data,
        })
    }

    /// Look up or append a name in the Zen NameMap (case-insensitive per UE FName rules).
    pub fn intern_name(&mut self, name: &str) -> u32 {
        let key = name.to_ascii_lowercase();
        if let Some(&idx) = self.name_lookup.get(&key) {
            return idx;
        }
        let idx = self.names.len() as u32;
        self.names.push(name.to_string());
        self.name_lookup.insert(key, idx);
        idx
    }

    pub fn get_name(&self, idx: u32) -> Result<&str> {
        self.names
            .get(idx as usize)
            .map(|s| s.as_str())
            .ok_or_else(|| {
                RegistryError::UnsupportedGameVersion(format!("out-of-bounds FName index {idx}"))
            })
    }

    /// Serialize the patched Zen package back to raw bytes.
    /// Enforces FName length `<= 256` bytes to prevent Zen NameMap header truncation/corruption.
    pub fn serialize(&self) -> Result<Vec<u8>> {
        const MAX_FNAME_BYTES: usize = 256;
        // 1. Serialize NameMap
        let count = self.names.len() as u32;
        let mut hashes = Vec::with_capacity(self.names.len());
        let mut headers = Vec::with_capacity(self.names.len());
        let mut str_bytes = Vec::new();

        for s in &self.names {
            if s.len() > MAX_FNAME_BYTES {
                return Err(RegistryError::InvalidMenuCard(format!(
                    "FName exceeds maximum length of {MAX_FNAME_BYTES} bytes ({} bytes)",
                    s.len()
                )));
            }
            hashes.push(ue_name_hash(s));
            if s.is_ascii() {
                let len = s.len();
                let b0 = ((len >> 8) & 0x7f) as u8;
                let b1 = (len & 0xff) as u8;
                headers.push(u16::from_le_bytes([b0, b1]));
                str_bytes.extend_from_slice(s.as_bytes());
            } else {
                let units: Vec<u16> = s.encode_utf16().collect();
                if units.len() * 2 > MAX_FNAME_BYTES {
                    return Err(RegistryError::InvalidMenuCard(format!(
                        "wide FName exceeds maximum length of {MAX_FNAME_BYTES} bytes ({} UTF-16 bytes)",
                        units.len() * 2
                    )));
                }
                let len = units.len();
                let b0 = 0x80 | (((len >> 8) & 0x7f) as u8);
                let b1 = (len & 0xff) as u8;
                headers.push(u16::from_le_bytes([b0, b1]));
                for u in units {
                    str_bytes.extend_from_slice(&u.to_le_bytes());
                }
            }
        }

        let mut namemap = Vec::new();
        namemap.extend_from_slice(&count.to_le_bytes());
        namemap.extend_from_slice(&(str_bytes.len() as u32).to_le_bytes());
        namemap.extend_from_slice(&EXPECTED_HASH_VERSION.to_le_bytes());
        for h in hashes {
            namemap.extend_from_slice(&h.to_le_bytes());
        }
        for hdr in headers {
            namemap.extend_from_slice(&hdr.to_le_bytes());
        }
        namemap.extend_from_slice(&str_bytes);

        // 2. Align imported_public_export_hashes_offset to 8 bytes via (u64 pad_len + zeros + u64 bulk_data_map_size=0)
        let after_pad_field = 60 + namemap.len() + 8;
        let pad_len = (8 - (after_pad_field % 8)) % 8;
        let new_imp_pub_off = after_pad_field + pad_len + 8;

        let old_imp_pub_off = self.summary_u32s[6] as usize;
        let delta: i64 = new_imp_pub_off as i64 - old_imp_pub_off as i64;

        // Compute exact legacy FNameEntrySerialized delta for CookedHeaderSize (each added ASCII name adds
        // 4-byte FString len + string bytes + 1 NUL + 4-byte case/non-case hashes = len + 9; wide adds units*2 + 10).
        let legacy_name_delta: u64 = self
            .names
            .iter()
            .skip(self.orig_name_count)
            .map(|s| {
                if s.is_ascii() {
                    (s.len() + 9) as u64
                } else {
                    (s.encode_utf16().count() * 2 + 10) as u64
                }
            })
            .sum();

        let mut new_summary = self.summary_u32s;
        let shift = |v: u32| -> u32 { (v as i64 + delta) as u32 };
        new_summary[1] = shift(new_summary[1]); // header_size
        new_summary[5] = (new_summary[5] as u64 + legacy_name_delta) as u32; // cooked_header_size
        for slot in &mut new_summary[6..15] {
            *slot = shift(*slot);
        }

        // 3. Patch ExportMap[0].CookedSerialSize inside header_tail
        let mut tail = self.header_tail.clone();
        let rel_exp_map = self.summary_u32s[8] as usize - old_imp_pub_off;
        tail[rel_exp_map + 8..rel_exp_map + 16]
            .copy_from_slice(&(self.export_data.len() as u64).to_le_bytes());

        // 4. Assemble final Zen package
        let mut out =
            Vec::with_capacity(new_imp_pub_off + tail.len() + self.export_data.len() + 4);
        for v in new_summary {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&namemap);
        out.extend_from_slice(&(pad_len as u64).to_le_bytes());
        out.resize(out.len() + pad_len, 0);
        out.extend_from_slice(&0u64.to_le_bytes()); // BulkDataMapSize = 0
        debug_assert_eq!(out.len(), new_imp_pub_off);
        out.extend_from_slice(&tail);
        debug_assert_eq!(out.len(), new_summary[1] as usize);
        out.extend_from_slice(&self.export_data);
        out.extend_from_slice(&PACKAGE_FILE_TAG.to_le_bytes());
        Ok(out)
    }
}
