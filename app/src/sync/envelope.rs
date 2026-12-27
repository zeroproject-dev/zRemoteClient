//! Version 1. Authenticated header, fresh salt and nonce per publication.
use super::{CHANGED, INVALID, IO, Result};
use aws_lc_rs::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs,
    io::{self, Read, Write},
    num::NonZeroU32,
    path::Path,
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"ZRCSYNC1";
const HEADER: usize = 8 + 16 + 12;
const LIMIT: u64 = 8 * 1024 * 1024;

fn material(pass: &str, header: &[u8]) -> Result<(aead::LessSafeKey, aead::Nonce)> {
    let mut raw = Zeroizing::new([0u8; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        &header[8..24],
        pass.as_bytes(),
        raw.as_mut_slice(),
    );
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, raw.as_slice()).map_err(|_| INVALID)?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[24..HEADER]).map_err(|_| INVALID)?;
    Ok((aead::LessSafeKey::new(key), nonce))
}
pub fn seal(pass: &str, mut body: Vec<u8>) -> Result<Vec<u8>> {
    if body.len() + HEADER + 16 > LIMIT as usize {
        return Err(INVALID);
    }
    let mut header = [0u8; HEADER];
    header[..8].copy_from_slice(MAGIC);
    SystemRandom::new().fill(&mut header[8..]).map_err(|_| IO)?;
    let (key, nonce) = material(pass, &header)?;
    key.seal_in_place_append_tag(nonce, aead::Aad::from(&header), &mut body)
        .map_err(|_| IO)?;
    let mut sealed = Vec::with_capacity(HEADER + body.len());
    sealed.extend_from_slice(&header);
    sealed.append(&mut body);
    Ok(sealed)
}
pub fn open<'a>(pass: &str, blob: &'a mut [u8]) -> Result<&'a [u8]> {
    if blob.len() < HEADER + 16 || !blob.starts_with(MAGIC) || blob.len() > LIMIT as usize {
        return Err(INVALID);
    }
    let (header, body) = blob.split_at_mut(HEADER);
    let (key, nonce) = material(pass, header)?;
    let plain = key
        .open_in_place(nonce, aead::Aad::from(&*header), body)
        .map_err(|_| INVALID)?;
    Ok(plain)
}
pub fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= LIMIT => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(IO),
    };
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| IO)?;
    if bytes.len() > LIMIT as usize {
        return Err(INVALID);
    }
    Ok(Some(bytes))
}

pub fn publish(path: &Path, previous: Option<&[u8]>, encrypted: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or(IO)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("zrcsync.lock"))
        .map_err(|_| IO)?;
    lock.try_lock().map_err(|_| CHANGED)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|_| IO)?;
    tmp.write_all(encrypted)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|_| IO)?;
    if read(path)?.as_deref() != previous {
        return Err(CHANGED);
    }
    if previous.is_none() {
        tmp.persist_noclobber(path).map_err(|_| CHANGED)?;
    } else {
        tmp.persist(path).map_err(|_| IO)?;
    }
    Ok(())
}
