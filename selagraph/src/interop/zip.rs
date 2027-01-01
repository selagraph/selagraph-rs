//! A minimal deterministic ZIP archive reader and writer for the iiRDS
//! `.iirds` package container (iiRDS 1.3, *Package container*).
//!
//! The writer stores every entry uncompressed with UTF-8 names and fixed
//! timestamps, so the same entries produce the same bytes; the reader accepts
//! stored and deflated entries, verifies size and CRC-32, and rejects
//! encrypted or ZIP64 archives with a message. It is deliberately small and
//! is not a general-purpose archive library.

/// One file of a ZIP archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    /// The entry path, using `/` separators.
    pub name: String,
    /// The entry content.
    pub data: Vec<u8>,
}

const LOCAL_SIGNATURE: u32 = 0x0403_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const UTF8_FLAG: u16 = 0x0800;
const DOS_DATE_1980_01_01: u16 = 0x0021;

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| "the ZIP archive is truncated".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "the ZIP archive is truncated".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Read every entry of a ZIP archive.
pub fn read(bytes: &[u8]) -> Result<Vec<ZipEntry>, String> {
    if bytes.len() < 22 {
        return Err("the ZIP archive is too short".to_string());
    }
    // The end-of-central-directory record is at the end, followed by an
    // optional comment of at most 65535 bytes.
    let search_start = bytes.len().saturating_sub(22 + 65535);
    let mut eocd = None;
    for offset in (search_start..=bytes.len() - 22).rev() {
        if read_u32(bytes, offset)? == EOCD_SIGNATURE {
            eocd = Some(offset);
            break;
        }
    }
    let eocd =
        eocd.ok_or_else(|| "the ZIP archive has no end-of-central-directory record".to_string())?;
    let total_entries = read_u16(bytes, eocd + 10)? as usize;
    let directory_size = read_u32(bytes, eocd + 12)? as usize;
    let directory_offset = read_u32(bytes, eocd + 16)? as usize;
    if directory_offset + directory_size > bytes.len() {
        return Err("the ZIP central directory lies outside the archive".to_string());
    }
    let mut entries = Vec::new();
    let mut cursor = directory_offset;
    for _ in 0..total_entries {
        if read_u32(bytes, cursor)? != CENTRAL_SIGNATURE {
            return Err("the ZIP central directory record signature is invalid".to_string());
        }
        let flags = read_u16(bytes, cursor + 8)?;
        let method = read_u16(bytes, cursor + 10)?;
        let crc = read_u32(bytes, cursor + 16)?;
        let compressed_size = read_u32(bytes, cursor + 20)? as usize;
        let uncompressed_size = read_u32(bytes, cursor + 24)? as usize;
        let name_len = read_u16(bytes, cursor + 28)? as usize;
        let extra_len = read_u16(bytes, cursor + 30)? as usize;
        let comment_len = read_u16(bytes, cursor + 32)? as usize;
        let local_offset = read_u32(bytes, cursor + 42)? as usize;
        let name_bytes = bytes
            .get(cursor + 46..cursor + 46 + name_len)
            .ok_or_else(|| "the ZIP entry name is truncated".to_string())?;
        let name = String::from_utf8(name_bytes.to_vec())
            .map_err(|_| "a ZIP entry name is not UTF-8".to_string())?;
        if flags & 0x0001 != 0 {
            return Err(format!("the ZIP entry `{name}` is encrypted"));
        }
        if compressed_size == u32::MAX as usize || uncompressed_size == u32::MAX as usize {
            return Err("ZIP64 archives are not supported".to_string());
        }
        if read_u32(bytes, local_offset)? != LOCAL_SIGNATURE {
            return Err(format!("the local header of `{name}` is invalid"));
        }
        let local_name_len = read_u16(bytes, local_offset + 26)? as usize;
        let local_extra_len = read_u16(bytes, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + local_name_len + local_extra_len;
        let compressed = bytes
            .get(data_start..data_start + compressed_size)
            .ok_or_else(|| format!("the data of `{name}` is truncated"))?;
        let data = match method {
            0 => compressed.to_vec(),
            8 => {
                use std::io::Read;
                let mut decoder = flate2::read::DeflateDecoder::new(compressed);
                let mut out = Vec::with_capacity(uncompressed_size);
                decoder.read_to_end(&mut out).map_err(|error| {
                    format!("the deflated entry `{name}` cannot be read: {error}")
                })?;
                out
            }
            other => {
                return Err(format!(
                    "the ZIP entry `{name}` uses unsupported compression method {other}"
                ))
            }
        };
        if data.len() != uncompressed_size {
            return Err(format!(
                "the ZIP entry `{name}` has size {} but declares {uncompressed_size}",
                data.len()
            ));
        }
        if crc32fast::hash(&data) != crc {
            return Err(format!("the ZIP entry `{name}` fails its CRC-32 check"));
        }
        entries.push(ZipEntry { name, data });
        cursor += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

/// Write entries as a deterministic ZIP archive: stored (uncompressed) with
/// UTF-8 names and fixed timestamps. Entry order is preserved (the iiRDS
/// `mimetype` entry must be first).
pub fn write(entries: &[ZipEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for entry in entries {
        let name = entry.name.as_bytes();
        let offset = out.len() as u32;
        let crc = crc32fast::hash(&entry.data);
        let size = entry.data.len() as u32;
        // Local file header.
        out.extend_from_slice(&LOCAL_SIGNATURE.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&UTF8_FLAG.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes()); // time
        out.extend_from_slice(&DOS_DATE_1980_01_01.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra length
        out.extend_from_slice(name);
        out.extend_from_slice(&entry.data);
        // Central directory record.
        central.extend_from_slice(&CENTRAL_SIGNATURE.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&UTF8_FLAG.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // stored
        central.extend_from_slice(&0u16.to_le_bytes()); // time
        central.extend_from_slice(&DOS_DATE_1980_01_01.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra length
        central.extend_from_slice(&0u16.to_le_bytes()); // comment length
        central.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        central.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let directory_offset = out.len() as u32;
    let directory_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk
    out.extend_from_slice(&0u16.to_le_bytes()); // central directory disk
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&directory_size.to_le_bytes());
    out.extend_from_slice(&directory_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment length
    out
}
