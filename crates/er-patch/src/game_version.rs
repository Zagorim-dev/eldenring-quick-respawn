//! File version of the running game image, checked before installing version-specific hooks.

use crate::mem;

/// File version from the PE version resource of the running image.
pub fn exe_version() -> Option<(u16, u16, u16, u16)> {
    const RSRC_DIR: usize = 24 + 112 + 2 * 8;
    let base = mem::exe_base();
    if base == 0 {
        return None;
    }
    let add = |a: usize, b: usize| a.checked_add(b);
    let nt = add(base, mem::read::<u32>(add(base, 0x3c)?)? as usize)?;
    let root = add(base, mem::read::<u32>(add(nt, RSRC_DIR)?)? as usize)?;
    let entry = |dir: usize, id: Option<u32>| -> Option<u32> {
        let named = mem::read::<u16>(add(dir, 12)?)? as usize;
        let ids = mem::read::<u16>(add(dir, 14)?)? as usize;
        let count = named.checked_add(ids)?;
        if count > 4096 {
            return None;
        }
        (0..count).find_map(|k| {
            let e = add(add(dir, 16)?, k.checked_mul(8)?)?;
            let (name, off) = (mem::read::<u32>(e)?, mem::read::<u32>(add(e, 4)?)?);
            match id {
                Some(want) if k >= named && name == want => Some(off),
                None => Some(off),
                _ => None,
            }
        })
    };
    let sub = |off: u32| add(root, (off & 0x7fff_ffff) as usize);
    let l2 = sub(entry(root, Some(16))?)?;
    let l3 = sub(entry(l2, None)?)?;
    let data = add(root, entry(l3, None)? as usize)?;
    let rva = mem::read::<u32>(data)? as usize;
    let size = (mem::read::<u32>(add(data, 4)?)? as usize).min(4096);
    let mut blob = vec![0u8; size];
    if !mem::read_bytes(add(base, rva)?, &mut blob) {
        return None;
    }
    version_from_blob(&blob)
}

/// File version from a blob that contains a VS_FIXEDFILEINFO.
pub fn version_from_blob(blob: &[u8]) -> Option<(u16, u16, u16, u16)> {
    let at = blob
        .windows(4)
        .position(|w| w == 0xfeef_04bd_u32.to_le_bytes())?;
    let word = |offset: usize| -> Option<u32> {
        let start = at.checked_add(offset)?;
        Some(u32::from_le_bytes(
            blob.get(start..start.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let (ms, ls) = (word(8)?, word(12)?);
    Some(((ms >> 16) as u16, ms as u16, (ls >> 16) as u16, ls as u16))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A VS_FIXEDFILEINFO with `prefix` junk bytes before it.
    fn blob(prefix: usize, version: (u16, u16, u16, u16)) -> Vec<u8> {
        let mut out = vec![0xaa; prefix];
        out.extend_from_slice(&0xfeef_04bd_u32.to_le_bytes());
        out.extend_from_slice(&0x0001_0000_u32.to_le_bytes()); // struct version
        out.extend_from_slice(&((u32::from(version.0) << 16) | u32::from(version.1)).to_le_bytes());
        out.extend_from_slice(&((u32::from(version.2) << 16) | u32::from(version.3)).to_le_bytes());
        out
    }

    #[test]
    fn version_is_read_after_the_signature() {
        assert_eq!(
            version_from_blob(&blob(0, (2, 7, 2, 0))),
            Some((2, 7, 2, 0))
        );
        assert_eq!(
            version_from_blob(&blob(37, (1, 65535, 3, 4))),
            Some((1, 65535, 3, 4))
        );
    }

    #[test]
    fn missing_or_truncated_info_is_rejected() {
        assert_eq!(version_from_blob(&[]), None);
        assert_eq!(version_from_blob(&[0; 64]), None);
        let full = blob(3, (2, 7, 2, 0));
        assert_eq!(version_from_blob(&full[..full.len() - 1]), None);
    }
}
