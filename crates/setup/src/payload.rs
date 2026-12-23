//! The files the installer carries, appended to its own exe.
//!
//! ```text
//! setup exe = [the program][payload][footer]
//! payload   = u32 LE header length, header (JSON), then the compressed chunks back to back
//! header    = { app_version, files: [{ path, size }], chunks: [{ clen, ulen, crc }] }
//! footer    = "DBXSETUP" | u32 format | u32 0 | u64 payload offset | u64 payload length  (32 bytes)
//! ```
//!
//! The files' bytes are concatenated in header order and cut into chunks of 8 MB, each compressed
//! with Windows' own LZMS compressor (cabinet.dll, `Compress`/`Decompress` in buffer mode), so
//! nothing beyond Windows is needed and extraction can report progress chunk by chunk.
//!
//! The uninstaller is this program without the payload: `program_bytes()` cuts it off.

use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use windows::Win32::Storage::Compression::*;

const MAGIC: &[u8; 8] = b"DBXSETUP";
const FORMAT: u32 = 1;
const FOOTER: usize = 32;
const CHUNK: usize = 8 << 20;

/// Paths in the payload and install manifest are relative Win32 file names.
pub(crate) fn valid_relative_path(path: &str) -> bool {
    path.split(['\\', '/']).all(|part| {
        !part.is_empty() && !part.ends_with(['.', ' ']) && !part.chars().any(|c| c < ' ' || ":*?\"<>|".contains(c))
    })
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileEntry {
    /// Relative path with backslashes, e.g. `en-us\Microsoft.ui.xaml.dll.mui`.
    pub path: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Chunk {
    pub clen: u64,
    pub ulen: u64,
    pub crc: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Header {
    pub app_version: String,
    pub files: Vec<FileEntry>,
    pub chunks: Vec<Chunk>,
}

impl Header {
    pub fn total(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// The payload of `exe`, if it has one: its header and where the chunk data starts.
pub struct Payload {
    pub exe: PathBuf,
    pub header: Header,
    /// Offset of the first chunk in the exe.
    data_at: u64,
}

fn footer_of(f: &mut (impl Read + Seek)) -> std::io::Result<Option<(u64, u64)>> {
    let len = f.seek(SeekFrom::End(0))?;
    if len < FOOTER as u64 {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(len - FOOTER as u64))?;
    let mut b = [0u8; FOOTER];
    f.read_exact(&mut b)?;
    if &b[0..8] != MAGIC {
        return Ok(None);
    }
    let off = u64::from_le_bytes(b[16..24].try_into().unwrap());
    let plen = u64::from_le_bytes(b[24..32].try_into().unwrap());
    if u32::from_le_bytes(b[8..12].try_into().unwrap()) != FORMAT || off.checked_add(plen).and_then(|n| n.checked_add(FOOTER as u64)) != Some(len) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid setup payload footer"));
    }
    Ok(Some((off, plen)))
}

/// A payload's header, checked, and where its first chunk is.
fn header_of(f: &mut (impl Read + Seek)) -> std::io::Result<Option<(Header, u64)>> {
    let Some((off, plen)) = footer_of(f)? else { return Ok(None) };
    let damaged = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid setup payload header");
    if plen < 4 {
        return Err(damaged());
    }
    f.seek(SeekFrom::Start(off))?;
    let mut n = [0u8; 4];
    f.read_exact(&mut n)?;
    let n = u32::from_le_bytes(n) as usize;
    if n as u64 > plen - 4 || n > CHUNK {
        return Err(damaged());
    }
    let mut h = vec![0u8; n];
    f.read_exact(&mut h)?;
    let header: Header = serde_json::from_slice(&h).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut paths = std::collections::HashSet::new();
    if !header.files.iter().all(|f| valid_relative_path(&f.path) && usize::try_from(f.size).is_ok() && paths.insert(f.path.replace('/', "\\").to_lowercase())) {
        return Err(damaged());
    }
    let mut compressed = 0u64;
    let mut raw = 0u64;
    for chunk in &header.chunks {
        if chunk.ulen == 0 || chunk.ulen > CHUNK as u64 || chunk.clen == 0 || chunk.clen > 2 * CHUNK as u64 {
            return Err(damaged());
        }
        compressed = compressed.checked_add(chunk.clen).ok_or_else(damaged)?;
        raw = raw.checked_add(chunk.ulen).ok_or_else(damaged)?;
    }
    let total = header.files.iter().try_fold(0u64, |sum, f| sum.checked_add(f.size));
    if compressed != plen - 4 - n as u64 || total != Some(raw) {
        return Err(damaged());
    }
    Ok(Some((header, off + 4 + n as u64)))
}

impl Payload {
    pub fn open(exe: &Path) -> std::io::Result<Option<Payload>> {
        let mut f = std::fs::File::open(exe)?;
        Ok(header_of(&mut f)?.map(|(header, data_at)| Payload { exe: exe.to_path_buf(), header, data_at }))
    }

    /// Write every file under `dir`. `progress(bytes written so far)` is called after each file.
    /// `write_file` creates one file from its bytes (the caller deals with files in use).
    pub fn extract(&self, dir: &Path, mut write_file: impl FnMut(&Path, &[u8]) -> std::io::Result<()>, mut progress: impl FnMut(u64)) -> std::io::Result<()> {
        let damaged = |what: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("the setup file is damaged ({what}); download it again"));
        let mut f = std::fs::File::open(&self.exe)?;
        f.seek(SeekFrom::Start(self.data_at))?;
        let dec = Decompressor::new()?;
        let files = &self.header.files;
        let mut ix = 0usize; // the file being filled
        let mut buf: Vec<u8> = Vec::new();
        let mut done = 0u64;
        let mut put = |e: &FileEntry, data: &[u8], done: &mut u64| -> std::io::Result<()> {
            let p = dir.join(&e.path);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            write_file(&p, data)?;
            *done += e.size;
            progress(*done);
            Ok(())
        };
        // Empty files have no bytes in any chunk.
        while ix < files.len() && files[ix].size == 0 {
            put(&files[ix], &[], &mut done)?;
            ix += 1;
        }
        for c in &self.header.chunks {
            let mut comp = vec![0u8; c.clen as usize];
            f.read_exact(&mut comp)?;
            let raw = dec.decompress(&comp, c.ulen as usize)?;
            drop(comp);
            if crc32(&raw) != c.crc {
                return Err(damaged("checksum mismatch"));
            }
            let mut at = 0usize;
            while at < raw.len() {
                let Some(e) = files.get(ix) else { return Err(damaged("extra data")) };
                let take = (e.size as usize - buf.len()).min(raw.len() - at);
                if buf.is_empty() && take == e.size as usize {
                    // The whole file is inside this chunk: no copy.
                    put(e, &raw[at..at + take], &mut done)?;
                } else {
                    buf.extend_from_slice(&raw[at..at + take]);
                    if buf.len() == e.size as usize {
                        put(e, &buf, &mut done)?;
                        buf = Vec::new();
                    } else {
                        at += take;
                        continue;
                    }
                }
                at += take;
                ix += 1;
                while ix < files.len() && files[ix].size == 0 {
                    put(&files[ix], &[], &mut done)?;
                    ix += 1;
                }
            }
        }
        if ix != files.len() {
            return Err(damaged("data missing"));
        }
        Ok(())
    }
}

/// The running exe without any payload (the uninstaller copy).
pub fn program_bytes(exe: &Path) -> std::io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(exe)?;
    let len = match footer_of(&mut f)? {
        Some((off, _)) => off,
        None => f.metadata()?.len(),
    };
    f.seek(SeekFrom::Start(0))?;
    let mut v = vec![0u8; len as usize];
    f.read_exact(&mut v)?;
    Ok(v)
}

/// `deskboxes-setup --pack <dir> <out.exe>`: this program + every file under `dir`.
///
/// The files are read a chunk at a time and compressed on a few threads (LZMS is slow to
/// compress, fast to decompress), at most two chunks per thread in hand at once; the compressed
/// chunks go to a spool file in order, and are copied after the header once their sizes are
/// known. Memory and threads stay the same whatever the size of the release.
pub fn pack(dir: &Path, out: &Path, app_version: &str) -> std::io::Result<(usize, u64, u64)> {
    let mut paths = Vec::new();
    walk(dir, dir, &mut paths)?;
    paths.sort_by_key(|p| p.to_ascii_lowercase());
    let spool_path = out.with_extension("pack.tmp");
    let r = pack_with(dir, &paths, out, &spool_path, app_version);
    let _ = std::fs::remove_file(&spool_path);
    r
}

fn pack_with(dir: &Path, paths: &[String], out: &Path, spool_path: &Path, app_version: &str) -> std::io::Result<(usize, u64, u64)> {
    use std::sync::mpsc;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 8);
    let in_hand = 2 * threads;
    let mut reader = ChunkReader { dir, paths, ix: 0, cur: None, cur_size: 0, sizes: Vec::with_capacity(paths.len()) };
    let mut spool = std::io::BufWriter::new(std::fs::File::create(spool_path)?);
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut data_len = 0u64;
    let (job_tx, job_rx) = mpsc::sync_channel::<(usize, Vec<u8>)>(in_hand);
    let job_rx = std::sync::Mutex::new(job_rx);
    let (res_tx, res_rx) = mpsc::channel::<(usize, u64, u32, std::io::Result<Vec<u8>>)>();
    std::thread::scope(|s| -> std::io::Result<()> {
        for _ in 0..threads {
            let (job_rx, res_tx) = (&job_rx, res_tx.clone());
            s.spawn(move || {
                let c = Compressor::new();
                loop {
                    let job = job_rx.lock().unwrap_or_else(|p| p.into_inner()).recv();
                    let Ok((i, raw)) = job else { break };
                    let r = match &c {
                        Ok(c) => c.compress(&raw),
                        Err(e) => Err(std::io::Error::new(e.kind(), e.to_string())),
                    };
                    if res_tx.send((i, raw.len() as u64, crc32(&raw), r)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(res_tx);
        let job_tx = job_tx;
        let mut run = || -> std::io::Result<()> {
            let (mut sent, mut written, mut read_all) = (0usize, 0usize, false);
            let mut done: std::collections::BTreeMap<usize, (u64, u32, Vec<u8>)> = std::collections::BTreeMap::new();
            loop {
                while !read_all && sent - written < in_hand {
                    match reader.next_chunk()? {
                        Some(raw) => {
                            job_tx.send((sent, raw)).map_err(|_| std::io::Error::other("compressor threads gone"))?;
                            sent += 1;
                        }
                        None => read_all = true,
                    }
                }
                if read_all && written == sent {
                    return Ok(());
                }
                let (i, ulen, crc, c) = res_rx.recv().map_err(|_| std::io::Error::other("compressor thread panicked"))?;
                done.insert(i, (ulen, crc, c?));
                // In order, as far as they are done.
                while let Some((ulen, crc, c)) = done.remove(&written) {
                    spool.write_all(&c)?;
                    data_len += c.len() as u64;
                    chunks.push(Chunk { clen: c.len() as u64, ulen, crc });
                    written += 1;
                }
            }
        };
        let r = run();
        // (The compressor threads end once nothing more comes.)
        drop(job_tx);
        r
    })?;
    spool.flush()?;
    drop(spool);
    let files: Vec<FileEntry> = paths.iter().zip(&reader.sizes).map(|(p, n)| FileEntry { path: p.clone(), size: *n }).collect();
    let header = Header { app_version: app_version.to_string(), files, chunks };
    let h = serde_json::to_vec(&header).map_err(std::io::Error::other)?;
    let me = std::env::current_exe()?;
    let program = program_bytes(&me)?;
    let mut o = std::io::BufWriter::new(std::fs::File::create(out)?);
    o.write_all(&program)?;
    let off = program.len() as u64;
    o.write_all(&(h.len() as u32).to_le_bytes())?;
    o.write_all(&h)?;
    let copied = std::io::copy(&mut std::fs::File::open(spool_path)?, &mut o)?;
    if copied != data_len {
        return Err(std::io::Error::other("the spooled chunks changed"));
    }
    let plen = 4 + h.len() as u64 + data_len;
    o.write_all(MAGIC)?;
    o.write_all(&FORMAT.to_le_bytes())?;
    o.write_all(&0u32.to_le_bytes())?;
    o.write_all(&off.to_le_bytes())?;
    o.write_all(&plen.to_le_bytes())?;
    o.flush()?;
    Ok((header.files.len(), header.total(), plen))
}

/// The files under a folder read as one stream, cut into `CHUNK`-byte chunks (the last one
/// shorter); each file's size is what was read of it.
struct ChunkReader<'a> {
    dir: &'a Path,
    paths: &'a [String],
    ix: usize,
    cur: Option<std::fs::File>,
    cur_size: u64,
    sizes: Vec<u64>,
}

impl ChunkReader<'_> {
    fn next_chunk(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        let mut buf: Vec<u8> = Vec::with_capacity(CHUNK);
        while buf.len() < CHUNK {
            if self.cur.is_none() {
                let Some(rel) = self.paths.get(self.ix) else { break };
                self.cur = Some(std::fs::File::open(self.dir.join(rel))?);
                self.cur_size = 0;
            }
            let want = CHUNK - buf.len();
            let f = self.cur.as_mut().expect("a file open");
            let n = f.take(want as u64).read_to_end(&mut buf)?;
            self.cur_size += n as u64;
            if n < want {
                // The end of this file.
                self.sizes.push(self.cur_size);
                self.cur = None;
                self.ix += 1;
            }
        }
        Ok((!buf.is_empty()).then_some(buf))
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        if e.file_type()?.is_dir() {
            walk(root, &p, out)?;
        } else {
            out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('/', "\\"));
        }
    }
    Ok(())
}

struct Compressor(COMPRESSOR_HANDLE);
struct Decompressor(DECOMPRESSOR_HANDLE);

impl Compressor {
    fn new() -> std::io::Result<Self> {
        let mut h = COMPRESSOR_HANDLE::default();
        unsafe { CreateCompressor(COMPRESS_ALGORITHM_LZMS, None, &mut h) }.map_err(std::io::Error::other)?;
        Ok(Compressor(h))
    }
    fn compress(&self, data: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut need = 0usize;
        // First call: the size needed (fails with ERROR_INSUFFICIENT_BUFFER).
        let _ = unsafe { Compress(self.0, Some(data.as_ptr() as _), data.len(), None, 0, &mut need) };
        let mut out = vec![0u8; need.max(64)];
        let mut n = 0usize;
        unsafe { Compress(self.0, Some(data.as_ptr() as _), data.len(), Some(out.as_mut_ptr() as _), out.len(), &mut n) }.map_err(std::io::Error::other)?;
        out.truncate(n);
        Ok(out)
    }
}

impl Drop for Compressor {
    fn drop(&mut self) {
        let _ = unsafe { CloseCompressor(self.0) };
    }
}

impl Decompressor {
    fn new() -> std::io::Result<Self> {
        let mut h = DECOMPRESSOR_HANDLE::default();
        unsafe { CreateDecompressor(COMPRESS_ALGORITHM_LZMS, None, &mut h) }.map_err(std::io::Error::other)?;
        Ok(Decompressor(h))
    }
    fn decompress(&self, data: &[u8], ulen: usize) -> std::io::Result<Vec<u8>> {
        let mut out = vec![0u8; ulen];
        let mut n = 0usize;
        unsafe { Decompress(self.0, Some(data.as_ptr() as _), data.len(), Some(out.as_mut_ptr() as _), out.len(), Some(&mut n)) }.map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if n != ulen {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "the setup file is damaged (wrong size)"));
        }
        Ok(out)
    }
}

impl Drop for Decompressor {
    fn drop(&mut self) {
        let _ = unsafe { CloseDecompressor(self.0) };
    }
}

pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, v) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *v = c;
        }
        t
    });
    let mut c = !0u32;
    for &b in data {
        c = t[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_paths_stay_relative() {
        assert!(valid_relative_path(r"pl-PL\próba.txt"));
        assert!(valid_relative_path("resources/example.txt"));
        for path in ["", r"..\file.exe", r"dir\.. \file.exe", r"C:\file.exe", r"C:file.exe", r"\file.exe", r"\\host\share\file.exe", "file.exe:stream"] {
            assert!(!valid_relative_path(path), "{path}");
        }
    }

    /// Files across chunk boundaries (empty ones, one larger than a chunk, one ending exactly on
    /// one) packed and extracted again: every byte the same.
    #[test]
    fn pack_and_extract_round_trip() {
        let base = std::env::temp_dir().join(format!("dbx-pack-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        let mut x: u32 = 12345;
        let mut bytes = |n: usize| -> Vec<u8> {
            (0..n)
                .map(|i| {
                    x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    if i % 7 == 0 { (x >> 16) as u8 } else { (i % 251) as u8 }
                })
                .collect()
        };
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("a.bin", bytes(1000)),
            ("b-empty.txt", vec![]),
            ("c-big.bin", bytes(CHUNK + 12_345)),
            ("d.bin", bytes(CHUNK - 12_345 - 1000 + CHUNK)),
            (r"sub\e-empty.txt", vec![]),
            (r"sub\f.bin", bytes(77)),
        ];
        for (p, b) in &files {
            std::fs::write(src.join(p), b).unwrap();
        }
        let out = base.join("out.exe");
        let (n, total, _) = pack(&src, &out, "9.9.9").unwrap();
        assert_eq!(n, files.len());
        assert_eq!(total, files.iter().map(|(_, b)| b.len() as u64).sum::<u64>());
        assert!(!out.with_extension("pack.tmp").exists());
        let pl = Payload::open(&out).unwrap().expect("a payload");
        let dst = base.join("dst");
        pl.extract(&dst, |p, b| std::fs::write(p, b), |_| {}).unwrap();
        for (p, b) in &files {
            assert_eq!(&std::fs::read(dst.join(p)).unwrap(), b, "{p}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// An installer of two files, its header given: "program" and the payload after it.
    fn setup_exe(header: &[u8], chunk: &[u8]) -> Vec<u8> {
        let mut b = b"program".to_vec();
        b.extend((header.len() as u32).to_le_bytes());
        b.extend(header);
        b.extend(chunk);
        let len = b.len() as u64 - 7;
        b.extend(MAGIC);
        b.extend([FORMAT, 0].into_iter().flat_map(u32::to_le_bytes));
        b.extend([7, len].into_iter().flat_map(u64::to_le_bytes));
        b
    }

    fn two_files() -> (Vec<u8>, Vec<u8>) {
        let chunk = Compressor::new().unwrap().compress(b"hello").unwrap();
        let header = Header { app_version: "1".into(), files: vec![FileEntry { path: r"en-us\a.mui".into(), size: 3 }, FileEntry { path: "b.txt".into(), size: 2 }], chunks: vec![Chunk { clen: chunk.len() as u64, ulen: 5, crc: crc32(b"hello") }] };
        (serde_json::to_vec(&header).unwrap(), chunk)
    }

    /// It is refused, or every file it has goes under the folder.
    fn look(exe: &[u8]) -> bool {
        let Ok(Some((h, at))) = header_of(&mut std::io::Cursor::new(exe)) else { return false };
        assert!(at <= exe.len() as u64);
        let dir = Path::new(r"C:\Program Files\Deskboxes");
        for f in &h.files {
            let p = std::path::absolute(dir.join(&f.path)).unwrap();
            // (NUL and the like: no file at all.)
            let device = p.to_string_lossy().starts_with(r"\\.\");
            assert!(device || p.starts_with(dir) && p != dir, "{} goes to {}", f.path, p.display());
        }
        true
    }

    #[test]
    fn fuzz_setup_header() {
        let (header, chunk) = two_files();
        assert!(look(&setup_exe(&header, &chunk)));
        deskboxes_fuzz::Fuzz::json("setup_header").seed(header).words(&["..", "..\\x", "C:\\x", "\\\\s\\x", "a/../b", "NUL", "con.txt", "x ", "x.", "a::$DATA"]).run(|b| {
            look(&setup_exe(b, &chunk));
        });
    }

    #[test]
    fn fuzz_setup_exe() {
        let (header, chunk) = two_files();
        deskboxes_fuzz::Fuzz::bytes("setup_exe").seed(setup_exe(&header, &chunk)).words(&["DBXSETUP"]).run(|b| {
            look(b);
        });
    }
}
