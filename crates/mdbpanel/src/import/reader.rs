//! Open an uploaded dump as a stream of SQL text, whatever it is compressed with.

use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Plain,
    Gzip,
    Zstd,
}

/// Counts the (compressed) bytes that were read from disk, for progress.
struct Counting<R> {
    inner: R,
    count: Arc<AtomicU64>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.count.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

pub fn sniff(head: &[u8]) -> Format {
    if head.starts_with(&[0x1f, 0x8b]) {
        Format::Gzip
    } else if head.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        Format::Zstd
    } else {
        Format::Plain
    }
}

/// A reader over the SQL text, the format that was detected and a counter of compressed bytes consumed.
pub fn open(path: &Path) -> Result<(Box<dyn Read + Send>, Format, Arc<AtomicU64>)> {
    let mut f = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut head = [0u8; 4];
    let n = f.read(&mut head)?;
    let format = sniff(&head[..n]);
    let f = std::fs::File::open(path)?;
    let count = Arc::new(AtomicU64::new(0));
    let counted = Counting { inner: std::io::BufReader::with_capacity(1 << 20, f), count: count.clone() };
    let reader: Box<dyn Read + Send> = match format {
        Format::Plain => Box::new(counted),
        Format::Gzip => Box::new(flate2::read::MultiGzDecoder::new(counted)),
        Format::Zstd => Box::new(zstd::stream::read::Decoder::new(counted)?),
    };
    Ok((reader, format, count))
}

/// Reject files that are plainly not a SQL dump (archives, databases, images…).
pub fn check_looks_like_sql(first_block: &[u8]) -> Result<()> {
    if first_block.is_empty() {
        bail!("The file is empty");
    }
    if first_block.contains(&0) {
        bail!("This does not look like a SQL dump (it contains binary data). Upload a .sql file, or a .sql.gz / .sql.zst compressed dump.");
    }
    if first_block.starts_with(b"PK\x03\x04") || first_block.starts_with(b"SQLite format 3") {
        bail!("This is an archive or database file, not a SQL dump. Unpack it first and upload the .sql file.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_plain_gzip_and_zstd_alike() {
        let dir = std::env::temp_dir().join(format!("mdbc-reader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = "SELECT 1;\n".repeat(1000);
        let plain = dir.join("a.sql");
        std::fs::write(&plain, &text).unwrap();
        let gz = dir.join("a.sql.gz");
        let mut e = flate2::write::GzEncoder::new(std::fs::File::create(&gz).unwrap(), flate2::Compression::fast());
        e.write_all(text.as_bytes()).unwrap();
        e.finish().unwrap();
        let zs = dir.join("a.sql.zst");
        std::fs::write(&zs, zstd::encode_all(text.as_bytes(), 3).unwrap()).unwrap();
        for (p, f) in [(&plain, Format::Plain), (&gz, Format::Gzip), (&zs, Format::Zstd)] {
            let (mut r, fmt, count) = open(p).unwrap();
            let mut s = String::new();
            r.read_to_string(&mut s).unwrap();
            assert_eq!(fmt, f);
            assert_eq!(s, text);
            assert_eq!(count.load(Ordering::Relaxed), std::fs::metadata(p).unwrap().len());
        }
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejects_non_sql() {
        assert!(check_looks_like_sql(b"").is_err());
        assert!(check_looks_like_sql(b"PK\x03\x04abc").is_err());
        assert!(check_looks_like_sql(b"abc\0def").is_err());
        assert!(check_looks_like_sql(b"-- dump\nSELECT 1;").is_ok());
    }
}
