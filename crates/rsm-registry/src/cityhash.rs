//! Exact Google / Unreal Engine CityHash64 implementation for UE5 Zen NameMap hashing
//! (`hash_version = 0x0000_0000_C164_0000`).

const K0: u64 = 0xc3a5c85c97cb3127;
const K1: u64 = 0xb492b66fbe98f273;
const K2: u64 = 0x9ae16a3b2f90404f;

#[inline]
fn fetch64(s: &[u8]) -> u64 {
    u64::from_le_bytes(s[0..8].try_into().unwrap())
}

#[inline]
fn fetch32(s: &[u8]) -> u32 {
    u32::from_le_bytes(s[0..4].try_into().unwrap())
}

#[inline]
fn rotate(val: u64, shift: u32) -> u64 {
    if shift == 0 {
        val
    } else {
        val.rotate_right(shift)
    }
}

#[inline]
fn shift_mix(val: u64) -> u64 {
    val ^ (val >> 47)
}

#[inline]
fn hash_len_16(u: u64, v: u64, mul: u64) -> u64 {
    let mut a = (u ^ v).wrapping_mul(mul);
    a ^= a >> 47;
    let mut b = (v ^ a).wrapping_mul(mul);
    b ^= b >> 47;
    b = b.wrapping_mul(mul);
    b
}

fn hash_len_0_to_16(s: &[u8]) -> u64 {
    let len = s.len();
    if len >= 8 {
        let mul = K2.wrapping_add((len as u64).wrapping_mul(2));
        let a = fetch64(s).wrapping_add(K2);
        let b = fetch64(&s[len - 8..]);
        let c = rotate(b, 37).wrapping_mul(mul).wrapping_add(a);
        let d = (rotate(a, 25).wrapping_add(b)).wrapping_mul(mul);
        hash_len_16(c, d, mul)
    } else if len >= 4 {
        let mul = K2.wrapping_add((len as u64).wrapping_mul(2));
        let a = fetch32(s) as u64;
        hash_len_16(
            (len as u64).wrapping_add(a << 3),
            fetch32(&s[len - 4..]) as u64,
            mul,
        )
    } else if len > 0 {
        let a = s[0] as u32;
        let b = s[len >> 1] as u32;
        let c = s[len - 1] as u32;
        let y = a.wrapping_add(b << 8);
        let z = (len as u32).wrapping_add(c << 2);
        shift_mix(((y as u64).wrapping_mul(K2)) ^ ((z as u64).wrapping_mul(K0))).wrapping_mul(K2)
    } else {
        K2
    }
}

fn hash_len_17_to_32(s: &[u8]) -> u64 {
    let len = s.len();
    let mul = K2.wrapping_add((len as u64).wrapping_mul(2));
    let a = fetch64(s).wrapping_mul(K1);
    let b = fetch64(&s[8..]);
    let c = fetch64(&s[len - 8..]).wrapping_mul(mul);
    let d = fetch64(&s[len - 16..]).wrapping_mul(K2);
    hash_len_16(
        rotate(a.wrapping_add(b), 43)
            .wrapping_add(rotate(c, 30))
            .wrapping_add(d),
        a.wrapping_add(rotate(b.wrapping_add(K2), 18)).wrapping_add(c),
        mul,
    )
}

fn hash_len_33_to_64(s: &[u8]) -> u64 {
    let len = s.len();
    let mul = K2.wrapping_add((len as u64).wrapping_mul(2));
    let a = fetch64(s).wrapping_mul(K2);
    let b = fetch64(&s[8..]);
    let c = fetch64(&s[len - 24..]);
    let d = fetch64(&s[len - 32..]);
    let e = fetch64(&s[16..]).wrapping_mul(K2);
    let f = fetch64(&s[24..]).wrapping_mul(9);
    let g = fetch64(&s[len - 8..]);
    let h = fetch64(&s[len - 16..]).wrapping_mul(mul);
    let u = rotate(a.wrapping_add(g), 43)
        .wrapping_add((rotate(b, 30).wrapping_add(c)).wrapping_mul(9));
    let v = ((a.wrapping_add(g)) ^ d).wrapping_add(f).wrapping_add(1);
    let w = (u.wrapping_add(v)).wrapping_mul(mul).swap_bytes().wrapping_add(h);
    let x = rotate(e.wrapping_add(f), 42).wrapping_add(c);
    let y = ((v.wrapping_add(w)).wrapping_mul(mul).swap_bytes().wrapping_add(g)).wrapping_mul(mul);
    let z = e.wrapping_add(f).wrapping_add(c);
    let a = (x.wrapping_add(z)).wrapping_mul(mul).wrapping_add(y).swap_bytes().wrapping_add(b);
    let b = shift_mix(
        (z.wrapping_add(a))
            .wrapping_mul(mul)
            .wrapping_add(d)
            .wrapping_add(h),
    )
    .wrapping_mul(mul);
    b.wrapping_add(x)
}

fn weak_hash_len_32_with_seeds_words(
    w: u64,
    x: u64,
    y: u64,
    z: u64,
    mut a: u64,
    mut b: u64,
) -> (u64, u64) {
    a = a.wrapping_add(w);
    b = rotate(b.wrapping_add(a).wrapping_add(z), 21);
    let c = a;
    a = a.wrapping_add(x);
    a = a.wrapping_add(y);
    b = b.wrapping_add(rotate(a, 44));
    (a.wrapping_add(z), b.wrapping_add(c))
}

fn weak_hash_len_32_with_seeds(s: &[u8], a: u64, b: u64) -> (u64, u64) {
    weak_hash_len_32_with_seeds_words(
        fetch64(s),
        fetch64(&s[8..]),
        fetch64(&s[16..]),
        fetch64(&s[24..]),
        a,
        b,
    )
}

#[inline]
fn hash_len_16_default(u: u64, v: u64) -> u64 {
    const K_MUL: u64 = 0x9ddfea08eb382d69;
    hash_len_16(u, v, K_MUL)
}

/// Exact CityHash64 over raw bytes.
pub fn cityhash64(s: &[u8]) -> u64 {
    let len = s.len();
    if len <= 16 {
        return hash_len_0_to_16(s);
    } else if len <= 32 {
        return hash_len_17_to_32(s);
    } else if len <= 64 {
        return hash_len_33_to_64(s);
    }

    let mut x = fetch64(&s[len - 40..]);
    let mut y = fetch64(&s[len - 16..]).wrapping_add(fetch64(&s[len - 56..]));
    let mut z = hash_len_16_default(
        fetch64(&s[len - 48..]).wrapping_add(len as u64),
        fetch64(&s[len - 24..]),
    );
    let mut v = weak_hash_len_32_with_seeds(&s[len - 64..], len as u64, z);
    let mut w = weak_hash_len_32_with_seeds(&s[len - 32..], y.wrapping_add(K1), x);
    x = x.wrapping_mul(K1).wrapping_add(fetch64(s));

    let mut pos = 0usize;
    let mut rem = (len - 1) & !63;
    while rem > 0 {
        let cur = &s[pos..];
        x = rotate(x.wrapping_add(y).wrapping_add(v.0).wrapping_add(fetch64(&cur[8..])), 37)
            .wrapping_mul(K1);
        y = rotate(y.wrapping_add(v.1).wrapping_add(fetch64(&cur[48..])), 42).wrapping_mul(K1);
        x ^= w.1;
        y = y.wrapping_add(v.0).wrapping_add(fetch64(&cur[40..]));
        z = rotate(z.wrapping_add(w.0), 33).wrapping_mul(K1);
        v = weak_hash_len_32_with_seeds(cur, v.1.wrapping_mul(K1), x.wrapping_add(w.0));
        w = weak_hash_len_32_with_seeds(
            &cur[32..],
            z.wrapping_add(w.1),
            y.wrapping_add(fetch64(&cur[16..])),
        );
        std::mem::swap(&mut z, &mut x);
        pos += 64;
        rem -= 64;
    }

    hash_len_16_default(
        hash_len_16_default(v.0, w.0)
            .wrapping_add(shift_mix(y).wrapping_mul(K1))
            .wrapping_add(z),
        hash_len_16_default(v.1, w.1).wrapping_add(x),
    )
}

/// Compute Unreal Engine 5 `FIoContainerId::FromName(Name)`:
/// `CityHash64` over lowercased **UTF-16LE** (`TCHAR` = 2 bytes/char on Windows/UE5) of the container stem
/// (e.g. `"zz_rsm_registry_P"` -> `0x67f32366f1193565`, `"pakchunk1-Windows"` -> `0x2fe6543b64771299`).
pub fn ue_container_id(container_name: &str) -> u64 {
    let mut bytes = Vec::with_capacity(container_name.len() * 2);
    for ch in container_name.chars() {
        for lc in ch.to_lowercase() {
            let mut buf = [0u16; 2];
            for u in lc.encode_utf16(&mut buf) {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
        }
    }
    cityhash64(&bytes)
}

/// Compute Unreal Engine 5 `FPackageId::FromName(Name)`:
/// `CityHash64` over lowercased **UTF-16LE** of the UE package path without extension
/// (e.g. `"/Game/RSM/Tdc/Causses917/RsmTdcCausses917"`).
/// Returns the 64-bit `FPackageId` as stored little-endian in `FIoChunkId[0..8]` and `ContainerHeader`.
pub fn ue_package_id(ue_package_path: &str) -> u64 {
    ue_container_id(ue_package_path)
}

/// Convenience helper returning the big-endian `chunk_id_be` representation expected by `PackageToPack`
/// for a relative UE5 `.utoc` path such as `"acr/Content/RSM/Tdc/Causses917/RsmTdcCausses917.umap"`.
pub fn ue_package_chunk_id_be(relative_path: &str) -> u64 {
    let norm = relative_path.replace('\\', "/");
    let stripped = norm
        .strip_prefix("../../../")
        .or_else(|| norm.strip_prefix("../../.."))
        .unwrap_or(&norm)
        .trim_start_matches('/');
    let lower = stripped.to_ascii_lowercase();
    let game_rel = lower.strip_prefix("acr/content/").unwrap_or(&lower);
    let no_ext = match game_rel.rfind('.') {
        Some(dot) if dot > game_rel.rfind('/').unwrap_or(0) => &game_rel[..dot],
        _ => game_rel,
    };
    let pkg_path = format!("/game/{no_ext}");
    let pkg_id_le = ue_package_id(&pkg_path);
    u64::from_be_bytes(pkg_id_le.to_le_bytes())
}

/// Compute Unreal Engine 5 NameMap hash (CityHash64 of ASCII-lowercased ANSI or UTF-16LE,
/// matching UE5.1+ `LowerAscii` FName hashing).
pub fn ue_name_hash(name: &str) -> u64 {
    if name.is_ascii() {
        let lower: Vec<u8> = name.bytes().map(|b| b.to_ascii_lowercase()).collect();
        cityhash64(&lower)
    } else {
        let mut bytes = Vec::with_capacity(name.len() * 2);
        for ch in name.chars() {
            let lc = ch.to_ascii_lowercase();
            let mut buf = [0u16; 2];
            for u in lc.encode_utf16(&mut buf) {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
        }
        cityhash64(&bytes)
    }
}
