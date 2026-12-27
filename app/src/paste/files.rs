//! CLIPRDR file streams. Only explicit local selections grant read handles.
//! Received paths are relative to a fresh, private staging directory.
use ironrdp_cliprdr::pdu::{
    ClipboardFileAttributes as Attr, FileContentsFlags as Flags, FileContentsRequest as Request,
    FileDescriptor as Descriptor, PackedFileList,
};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Instant,
};
use tempfile::TempDir;
type Result<T> = std::result::Result<T, &'static str>;
pub const COUNT: usize = 512;
pub const MAX_LIST: usize = 4 + COUNT * 592;
const TOTAL: u64 = 256 * 1024 * 1024;
pub const MAX_REQUEST: u32 = 4 * 1024 * 1024;
pub const BLOCK: u32 = 256 * 1024;
const INVALID: &str = "Archivo o ruta no admitida";
const TOO_BIG: &str = "Máximo 512 elementos o 256 MiB";
const IO: &str = "No se pudo transferir el archivo";
const BROKEN: &str = "Transferencia incompleta";
fn safe(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && name.encode_utf16().count() <= 255
        && !name
            .chars()
            .any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c))
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
        })
}
fn path_of(file: &Descriptor) -> Result<PathBuf> {
    let mut path = PathBuf::new();
    if let Some(parent) = &file.relative_path {
        for part in parent.split(['\\', '/']) {
            if !safe(part) {
                return Err(INVALID);
            }
            path.push(part);
        }
    }
    if !safe(&file.name) {
        return Err(INVALID);
    }
    path.push(&file.name);
    if path.components().count() > 32 || path.to_string_lossy().encode_utf16().count() > 259 {
        return Err(INVALID);
    }
    Ok(path)
}
fn is_dir(file: &Descriptor) -> bool {
    file.attributes.is_some_and(|a| a.contains(Attr::DIRECTORY))
}
fn private_dir() -> Result<TempDir> {
    let mut b = tempfile::Builder::new();
    b.prefix("zremote-clipboard-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        b.permissions(fs::Permissions::from_mode(0o700));
    }
    b.tempdir().map_err(|_| IO)
}

pub struct Upload {
    pub list: PackedFileList,
    handles: Vec<Option<Mutex<File>>>,
}
impl Upload {
    pub fn from_paths(paths: &[PathBuf]) -> Result<Self> {
        let mut up = Self {
            list: PackedFileList { files: Vec::new() },
            handles: Vec::new(),
        };
        let mut total = 0;
        let mut seen = HashSet::new();
        for p in paths {
            if !p.is_absolute() {
                return Err(INVALID);
            }
            #[cfg(windows)]
            if p.to_string_lossy().starts_with(r"\\") {
                return Err(INVALID);
            }
            up.add(p, None, &mut total, &mut seen)?;
        }
        if up.handles.is_empty() {
            return Err(INVALID);
        }
        Ok(up)
    }
    fn add(
        &mut self,
        path: &Path,
        parent: Option<String>,
        total: &mut u64,
        seen: &mut HashSet<String>,
    ) -> Result<()> {
        if self.handles.len() >= COUNT {
            return Err(TOO_BIG);
        }
        let meta = fs::symlink_metadata(path).map_err(|_| IO)?;
        if !meta.is_file() && !meta.is_dir() {
            return Err(INVALID);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(INVALID);
            }
        }
        let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
        let mut desc = Descriptor::new(name);
        desc.relative_path = parent;
        let relative = path_of(&desc)?.to_string_lossy().replace('/', "\\");
        if !seen.insert(relative.to_lowercase()) {
            return Err(INVALID);
        }
        if meta.is_dir() {
            self.list.files.push(desc.with_attributes(Attr::DIRECTORY));
            self.handles.push(None);
            for item in fs::read_dir(path).map_err(|_| IO)? {
                self.add(
                    &item.map_err(|_| IO)?.path(),
                    Some(relative.clone()),
                    total,
                    seen,
                )?;
            }
        } else {
            let handle = File::open(path).map_err(|_| IO)?;
            let size = handle.metadata().map_err(|_| IO)?.len();
            *total = total
                .checked_add(size)
                .filter(|n| *n <= TOTAL)
                .ok_or(TOO_BIG)?;
            self.list
                .files
                .push(desc.with_attributes(Attr::NORMAL).with_file_size(size));
            self.handles.push(Some(Mutex::new(handle)));
        }
        Ok(())
    }
    pub fn read(&self, r: &Request) -> Option<Vec<u8>> {
        let index = usize::try_from(r.index).ok()?;
        let size = self.list.files.get(index)?.file_size?;
        if r.flags == Flags::SIZE {
            return Some(size.to_le_bytes().to_vec());
        }
        if r.flags != Flags::RANGE || r.position > size || r.requested_size > MAX_REQUEST {
            return None;
        }
        let count = (size - r.position).min(u64::from(r.requested_size)) as usize;
        let mut file = self.handles.get(index)?.as_ref()?.lock().ok()?;
        file.seek(SeekFrom::Start(r.position)).ok()?;
        let mut data = vec![0; count];
        file.read_exact(&mut data).ok()?;
        Some(data)
    }
}

pub struct Staged {
    pub root: TempDir,
    pub paths: Vec<PathBuf>,
}

pub struct Download {
    pending: Option<Request>,
    index: usize,
    position: u64,
    total: u64,
    current: Option<File>,
    files: Vec<Descriptor>,
    staged: Staged,
    pub activity: Instant,
}
impl Download {
    pub fn new(files: Vec<Descriptor>) -> Result<Self> {
        if files.is_empty() || files.len() > COUNT {
            return Err(TOO_BIG);
        }
        let mut seen = HashMap::new();
        let mut total = 0u64;
        let mut roots = Vec::new();
        let mut top = HashSet::new();
        for file in &files {
            let path = path_of(file)?;
            let key = path.to_string_lossy().to_lowercase();
            if seen.insert(key, is_dir(file)).is_some() {
                return Err(INVALID);
            }
            if !is_dir(file) {
                total = total
                    .checked_add(file.file_size.unwrap_or(0))
                    .filter(|n| *n <= TOTAL)
                    .ok_or(TOO_BIG)?;
            }
            let first = path.iter().next().ok_or(INVALID)?;
            if top.insert(first.to_string_lossy().to_lowercase()) {
                roots.push(first.to_owned());
            }
        }
        let root = private_dir()?;
        for file in &files {
            let path = path_of(file)?;
            for parent in path
                .ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
            {
                if seen.get(&parent.to_string_lossy().to_lowercase()) == Some(&false) {
                    return Err(INVALID);
                }
            }
            let full = root.path().join(path);
            let dir = if is_dir(file) {
                &full
            } else {
                full.parent().ok_or(INVALID)?
            };
            fs::create_dir_all(dir).map_err(|_| IO)?;
        }
        let paths = roots.into_iter().map(|r| root.path().join(r)).collect();
        Ok(Self {
            pending: None,
            index: 0,
            position: 0,
            total,
            current: None,
            files,
            staged: Staged { root, paths },
            activity: Instant::now(),
        })
    }
    pub fn next(&mut self, stream_id: u32) -> Result<Option<Request>> {
        while let Some(file) = self.files.get(self.index) {
            if !is_dir(file) {
                let (flags, requested_size) = match file.file_size {
                    None => (Flags::SIZE, 8),
                    Some(size) => {
                        if self.current.is_none() {
                            let path = self.staged.root.path().join(path_of(file)?);
                            self.current = Some(File::create_new(path).map_err(|_| IO)?);
                        }
                        if self.position == size {
                            self.current = None;
                            self.index += 1;
                            self.position = 0;
                            continue;
                        }
                        (
                            Flags::RANGE,
                            (size - self.position).min(u64::from(BLOCK)) as u32,
                        )
                    }
                };
                let req = Request {
                    stream_id,
                    index: self.index as i32,
                    flags,
                    position: self.position,
                    requested_size,
                    data_id: None,
                };
                self.pending = Some(req.clone());
                return Ok(Some(req));
            }
            self.index += 1;
        }
        Ok(None)
    }
    pub fn matches(&self, id: u32) -> bool {
        self.pending.as_ref().is_some_and(|r| r.stream_id == id)
    }
    pub fn accept(&mut self, bytes: Option<&[u8]>) -> Result<()> {
        let req = self.pending.take().ok_or(BROKEN)?;
        let data = bytes.ok_or(BROKEN)?;
        if data.is_empty() || data.len() > req.requested_size as usize {
            return Err(BROKEN);
        }
        if req.flags == Flags::SIZE {
            let size = u64::from_le_bytes(data.try_into().map_err(|_| BROKEN)?);
            self.total = self
                .total
                .checked_add(size)
                .filter(|n| *n <= TOTAL)
                .ok_or(TOO_BIG)?;
            self.files[self.index].file_size = Some(size);
        } else {
            self.current
                .as_mut()
                .ok_or(BROKEN)?
                .write_all(data)
                .map_err(|_| IO)?;
            self.position += data.len() as u64;
        }
        self.activity = Instant::now();
        Ok(())
    }
    pub fn finish(self) -> Staged {
        self.staged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_unsafe_trees_and_enforce_combined_limits() {
        for part in [
            "..", ".", "a:stream", "COM1", "NUL.txt", "file.", "a/b", "x\\y", "   ",
        ] {
            assert!(
                Download::new(vec![Descriptor::new(part)]).is_err(),
                "{part}"
            );
        }
        for path in [
            r"C:\private",
            r"\\server\file",
            "/tmp",
            r"..\bad",
            "x/../y",
            "dir//other",
        ] {
            assert!(
                Download::new(vec![Descriptor::new("x").with_relative_path(path)]).is_err(),
                "{path}"
            );
        }
        let a = Descriptor::new("a").with_file_size(TOTAL);
        let b = Descriptor::new("b").with_file_size(1);
        assert!(Download::new(vec![a.clone(), b.clone()]).is_err());
        assert!(Download::new(vec![a.clone(), Descriptor::new("A")]).is_err());
        assert!(Download::new(vec![a.clone(), b.with_relative_path("a")]).is_err());
        assert!(Download::new(vec![a; COUNT + 1]).is_err());
    }
    #[test]
    fn unknown_size_then_short_blocks_and_empty_sibling() {
        let mut d = Download::new(vec![
            Descriptor::new("uno"),
            Descriptor::new("dos").with_file_size(0),
        ])
        .unwrap();
        assert_eq!(d.next(1).unwrap().unwrap().flags, Flags::SIZE);
        d.accept(Some(&4u64.to_le_bytes())).unwrap();
        assert_eq!(d.next(2).unwrap().unwrap().position, 0);
        d.accept(Some(b"AB")).unwrap();
        let r = d.next(3).unwrap().unwrap();
        assert_eq!((r.position, r.requested_size), (2, 2));
        d.accept(Some(b"CD")).unwrap();
        assert!(d.next(4).unwrap().is_none());
        let staged = d.finish();
        let root = staged.root.path().to_owned();
        assert_eq!(fs::read(root.join("uno")).unwrap(), b"ABCD");
        assert_eq!(fs::metadata(root.join("dos")).unwrap().len(), 0);
        drop(staged);
        assert!(!root.exists());
    }
    #[test]
    fn oversized_blocks_and_interrupted_transfers_are_not_published() {
        let mut d = Download::new(vec![Descriptor::new("x").with_file_size(2)]).unwrap();
        let path = d.staged.root.path().to_owned();
        assert_eq!(d.next(5).unwrap().unwrap().requested_size, 2);
        assert!(d.accept(Some(b"123")).is_err());
        drop(d);
        assert!(!path.exists());
        let mut d = Download::new(vec![Descriptor::new("y")]).unwrap();
        d.next(1).unwrap();
        assert!(d.accept(Some(&(TOTAL + 1).to_le_bytes())).is_err());
    }
}
