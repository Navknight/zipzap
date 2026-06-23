use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use crc32fast::Hasher;
use std::io::{Cursor, Seek, SeekFrom, Write};
use thiserror::Error;

#[cfg(feature = "wasm")]
mod wasm;

#[derive(Debug, Error)]
pub enum ZipError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Parse(String),
}

const LOCAL_FILE_HEADER_SIGNATURE: u32 = 0x0403_4b50;
const CENTRAL_DIR_HEADER_SIGNATURE: u32 = 0x0201_4b50;
const END_OF_CENTRAL_DIR_SIGNATURE: u32 = 0x0605_4b50;

#[derive(Debug, Clone)]
struct ZipEntry<'a> {
    name: String,
    offset: u64,
    compressed_size: u32,
    uncompressed_size: u32,
    crc32: u32,
    compression_method: u16,
    last_mod_time: u16,
    last_mod_date: u16,
    extra_field: &'a [u8],
    comment: &'a [u8],
}

#[derive(Debug)]
struct Eocd {
    cd_offset: u64,
    total_entries: u16,
    eocd_offset: u64,
}

/// Replace or add multiple entries by appending new Local File Headers + data just before the
/// Central Directory, then rewriting the Central Directory + EOCD. New entries are stored
/// (no compression).
pub fn replace_or_add_multiple_stored(
    zip_buf: Vec<u8>,
    files: &[(&str, &[u8])],
    mod_time: Option<u16>,
    mod_date: Option<u16>,
) -> Result<Vec<u8>, ZipError> {
    log::debug!("ZIP append: replacing/adding {} files", files.len());

    if files.is_empty() {
        return Ok(zip_buf);
    }

    let eocd = find_eocd(&zip_buf)?;
    let entries = parse_central_dir(&zip_buf, eocd.cd_offset, eocd.total_entries)?;

    log::debug!(
        "ZIP append: {} existing entries, EOCD at offset {}",
        entries.len(),
        eocd.eocd_offset
    );

    let mut out = Vec::with_capacity(
        zip_buf.len()
            + files.len() * 100
            + files.iter().map(|(_, data)| data.len()).sum::<usize>(),
    );
    out.extend_from_slice(&zip_buf[..eocd.cd_offset as usize]);

    let mut new_file_offsets = std::collections::HashMap::new();

    for (file_name, new_content) in files {
        let new_lfh_offset = out.len() as u64;
        new_file_offsets.insert(file_name.to_string(), new_lfh_offset);

        let mut hasher = Hasher::new();
        hasher.update(new_content);
        let crc32 = hasher.finalize();

        let mut w = Cursor::new(&mut out);
        w.seek(SeekFrom::End(0))?;
        w.write_u32::<LittleEndian>(LOCAL_FILE_HEADER_SIGNATURE)?;
        w.write_u16::<LittleEndian>(20)?; // version needed
        w.write_u16::<LittleEndian>(0)?;  // flags
        w.write_u16::<LittleEndian>(0)?;  // stored
        w.write_u16::<LittleEndian>(mod_time.unwrap_or(0))?;
        w.write_u16::<LittleEndian>(mod_date.unwrap_or(0))?;
        w.write_u32::<LittleEndian>(crc32)?;
        w.write_u32::<LittleEndian>(new_content.len() as u32)?;
        w.write_u32::<LittleEndian>(new_content.len() as u32)?;
        w.write_u16::<LittleEndian>(file_name.len() as u16)?;
        w.write_u16::<LittleEndian>(0)?; // extra len
        w.write_all(file_name.as_bytes())?;
        w.write_all(new_content)?;

        log::debug!("ZIP append: wrote local file header for '{}'", file_name);
    }

    let cd_start = out.len() as u64;
    {
        let mut w = Cursor::new(&mut out);
        w.seek(SeekFrom::End(0))?;

        let file_names_set: std::collections::HashSet<&str> =
            files.iter().map(|(name, _)| *name).collect();
        let mut entries_written = 0u32;

        for e in &entries {
            if file_names_set.contains(e.name.as_str()) {
                continue;
            }

            w.write_u32::<LittleEndian>(CENTRAL_DIR_HEADER_SIGNATURE)?;
            w.write_u16::<LittleEndian>(0x031e)?; // version made by
            w.write_u16::<LittleEndian>(20)?;     // version needed
            w.write_u16::<LittleEndian>(0)?;      // flags
            w.write_u16::<LittleEndian>(e.compression_method)?;
            w.write_u16::<LittleEndian>(e.last_mod_time)?;
            w.write_u16::<LittleEndian>(e.last_mod_date)?;
            w.write_u32::<LittleEndian>(e.crc32)?;
            w.write_u32::<LittleEndian>(e.compressed_size)?;
            w.write_u32::<LittleEndian>(e.uncompressed_size)?;
            w.write_u16::<LittleEndian>(e.name.len() as u16)?;
            w.write_u16::<LittleEndian>(e.extra_field.len() as u16)?;
            w.write_u16::<LittleEndian>(e.comment.len() as u16)?;
            w.write_u16::<LittleEndian>(0)?; // disk
            w.write_u16::<LittleEndian>(0)?; // internal
            w.write_u32::<LittleEndian>(0)?; // external
            w.write_u32::<LittleEndian>(e.offset as u32)?;
            w.write_all(e.name.as_bytes())?;
            w.write_all(e.extra_field)?;
            w.write_all(e.comment)?;

            entries_written += 1;
        }

        for (file_name, new_content) in files {
            let new_lfh_offset = new_file_offsets[*file_name];

            let mut hasher = Hasher::new();
            hasher.update(new_content);
            let crc32 = hasher.finalize();

            w.write_u32::<LittleEndian>(CENTRAL_DIR_HEADER_SIGNATURE)?;
            w.write_u16::<LittleEndian>(0x031e)?; // version made by
            w.write_u16::<LittleEndian>(20)?;     // version needed
            w.write_u16::<LittleEndian>(0)?;      // flags
            w.write_u16::<LittleEndian>(0)?;      // stored
            w.write_u16::<LittleEndian>(mod_time.unwrap_or(0))?;
            w.write_u16::<LittleEndian>(mod_date.unwrap_or(0))?;
            w.write_u32::<LittleEndian>(crc32)?;
            w.write_u32::<LittleEndian>(new_content.len() as u32)?;
            w.write_u32::<LittleEndian>(new_content.len() as u32)?;
            w.write_u16::<LittleEndian>(file_name.len() as u16)?;
            w.write_u16::<LittleEndian>(0)?; // extra
            w.write_u16::<LittleEndian>(0)?; // comment
            w.write_u16::<LittleEndian>(0)?; // disk
            w.write_u16::<LittleEndian>(0)?; // internal
            w.write_u32::<LittleEndian>(0)?; // external
            w.write_u32::<LittleEndian>(new_lfh_offset as u32)?;
            w.write_all(file_name.as_bytes())?;

            entries_written += 1;
        }

        log::debug!("ZIP append: wrote {} central directory entries", entries_written);
    }
    let cd_end = out.len() as u64;
    let cd_size = cd_end - cd_start;

    {
        let mut w = Cursor::new(&mut out);
        w.seek(SeekFrom::End(0))?;
        w.write_u32::<LittleEndian>(END_OF_CENTRAL_DIR_SIGNATURE)?;
        w.write_u16::<LittleEndian>(0)?; // disk number
        w.write_u16::<LittleEndian>(0)?; // disk with CD

        let file_names_set: std::collections::HashSet<&str> =
            files.iter().map(|(name, _)| *name).collect();
        let replaced_count = entries
            .iter()
            .filter(|e| file_names_set.contains(e.name.as_str()))
            .count();
        let new_total = (entries.len() - replaced_count + files.len()) as u16;

        w.write_u16::<LittleEndian>(new_total)?; // entries this disk
        w.write_u16::<LittleEndian>(new_total)?; // total entries
        w.write_u32::<LittleEndian>(cd_size as u32)?;
        w.write_u32::<LittleEndian>(cd_start as u32)?;
        w.write_u16::<LittleEndian>(0)?; // comment len
    }

    log::debug!(
        "ZIP append: done — {} bytes (was {})",
        out.len(),
        zip_buf.len()
    );

    Ok(out)
}

/// Replace or add a single entry. Convenience wrapper around [`replace_or_add_multiple_stored`].
pub fn replace_or_add_stored(
    zip_buf: Vec<u8>,
    file_name: &str,
    new_content: &[u8],
    mod_time: Option<u16>,
    mod_date: Option<u16>,
) -> Result<Vec<u8>, ZipError> {
    replace_or_add_multiple_stored(zip_buf, &[(file_name, new_content)], mod_time, mod_date)
}

fn find_eocd(buf: &[u8]) -> Result<Eocd, ZipError> {
    let file_len = buf.len();
    if file_len < 22 {
        return Err(ZipError::Parse("file too small to contain EOCD".into()));
    }

    let primary_window = file_len.min(65557);
    let start_primary = file_len - primary_window;

    if let Some(eocd) = scan_eocd_window(buf, start_primary) {
        return Ok(eocd);
    }

    if let Some(eocd) = scan_eocd_window(buf, 0) {
        return Ok(eocd);
    }

    Err(ZipError::Parse("EOCD not found".into()))
}

fn scan_eocd_window(buf: &[u8], start_offset: usize) -> Option<Eocd> {
    const SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
    let window = &buf[start_offset..];
    if window.len() < 22 {
        return None;
    }

    for rel in (0..=window.len() - 22).rev() {
        if &window[rel..rel + 4] == SIG {
            let eocd_abs = start_offset + rel;
            let mut c = Cursor::new(&buf[eocd_abs..]);

            let _ = c.read_u32::<LittleEndian>().ok()?;
            let _disk_no = c.read_u16::<LittleEndian>().ok()?;
            let _disk_cd = c.read_u16::<LittleEndian>().ok()?;
            let _entries_disk = c.read_u16::<LittleEndian>().ok()?;
            let entries_total = c.read_u16::<LittleEndian>().ok()?;
            let cd_size = c.read_u32::<LittleEndian>().ok()? as u64;
            let cd_offset = c.read_u32::<LittleEndian>().ok()? as u64;
            let comment_len = c.read_u16::<LittleEndian>().ok()? as usize;

            if eocd_abs + 22 + comment_len > buf.len() {
                continue;
            }
            if (cd_offset + cd_size) > eocd_abs as u64 {
                continue;
            }
            if (cd_offset + cd_size) as usize > buf.len() {
                continue;
            }
            if entries_total == 0 && cd_size > 0 {
                continue;
            }

            return Some(Eocd {
                cd_offset,
                total_entries: entries_total,
                eocd_offset: eocd_abs as u64,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_zip() -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        v.extend_from_slice(&[0u8; 18]);
        v
    }

    #[test]
    fn roundtrip_single_entry() {
        let zip = empty_zip();
        let result =
            replace_or_add_stored(zip, "hello.txt", b"hello world", None, None).unwrap();

        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&result)).unwrap();
        assert_eq!(archive.len(), 1);
        let mut file = archive.by_name("hello.txt").unwrap();
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut buf).unwrap();
        assert_eq!(buf, b"hello world");
    }

    #[test]
    fn replace_existing_entry() {
        let zip = empty_zip();
        let zip = replace_or_add_stored(zip, "a.txt", b"original", None, None).unwrap();
        let zip = replace_or_add_stored(zip, "a.txt", b"replaced", None, None).unwrap();

        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&zip)).unwrap();
        assert_eq!(archive.len(), 1);
        let mut file = archive.by_name("a.txt").unwrap();
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut buf).unwrap();
        assert_eq!(buf, b"replaced");
    }
}

fn parse_central_dir<'a>(
    buf: &'a [u8],
    cd_offset: u64,
    total_entries: u16,
) -> Result<Vec<ZipEntry<'a>>, ZipError> {
    let mut entries = Vec::with_capacity(total_entries as usize);
    let mut cur = Cursor::new(&buf[cd_offset as usize..]);

    for _ in 0..total_entries {
        let sig = cur.read_u32::<LittleEndian>()?;
        if sig != CENTRAL_DIR_HEADER_SIGNATURE {
            return Err(ZipError::Parse("invalid central directory signature".into()));
        }
        let _ver_made = cur.read_u16::<LittleEndian>()?;
        let _ver_needed = cur.read_u16::<LittleEndian>()?;
        let _flags = cur.read_u16::<LittleEndian>()?;
        let compression_method = cur.read_u16::<LittleEndian>()?;
        let last_mod_time = cur.read_u16::<LittleEndian>()?;
        let last_mod_date = cur.read_u16::<LittleEndian>()?;
        let crc32 = cur.read_u32::<LittleEndian>()?;
        let compressed_size = cur.read_u32::<LittleEndian>()?;
        let uncompressed_size = cur.read_u32::<LittleEndian>()?;
        let name_len = cur.read_u16::<LittleEndian>()? as usize;
        let extra_len = cur.read_u16::<LittleEndian>()? as usize;
        let comment_len = cur.read_u16::<LittleEndian>()? as usize;
        let _disk_no = cur.read_u16::<LittleEndian>()?;
        let _internal = cur.read_u16::<LittleEndian>()?;
        let _external = cur.read_u32::<LittleEndian>()?;
        let lfh_offset = cur.read_u32::<LittleEndian>()? as u64;

        let name_pos = cur.position() as usize;
        let name_bytes =
            &buf[cd_offset as usize + name_pos..cd_offset as usize + name_pos + name_len];
        let name = String::from_utf8_lossy(name_bytes).to_string();

        let extra_start = name_pos + name_len;
        let extra_field =
            &buf[cd_offset as usize + extra_start..cd_offset as usize + extra_start + extra_len];

        let comment_start = extra_start + extra_len;
        let comment = &buf
            [cd_offset as usize + comment_start..cd_offset as usize + comment_start + comment_len];

        cur.seek(SeekFrom::Current(
            (name_len + extra_len + comment_len) as i64,
        ))?;

        entries.push(ZipEntry {
            name,
            offset: lfh_offset,
            compressed_size,
            uncompressed_size,
            crc32,
            compression_method,
            last_mod_time,
            last_mod_date,
            extra_field,
            comment,
        });
    }

    Ok(entries)
}
