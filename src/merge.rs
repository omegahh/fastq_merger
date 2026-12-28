use flate2::{Compression, bufread::MultiGzDecoder, write::GzEncoder};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed},
};
use tempfile::NamedTempFile;

const BUFFER_SIZE: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Plain,
    Gzip,
}

impl Format {
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Plain => ".fastq",
            Self::Gzip => ".fastq.gz",
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
        let (base, format) = match name.strip_suffix(".gz") {
            Some(base) => (base, Self::Gzip),
            None => (name.as_str(), Self::Plain),
        };
        (base.ends_with(".fq") || base.ends_with(".fastq")).then_some(format)
    }
}

#[derive(Clone)]
pub struct Input {
    pub path: PathBuf,
    pub size: u64,
    pub format: Format,
}

impl Input {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let format =
            Format::from_path(&path).ok_or_else(|| io::Error::other("Expected .fq, .fastq, .fq.gz or .fastq.gz"))?;
        let metadata = path.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::other("Select a file, not a folder"));
        }
        Ok(Self { path, size: metadata.len(), format })
    }
}

#[derive(Default)]
pub struct Progress {
    pub file_index: AtomicUsize,
    pub bytes_read: AtomicU64,
    pub cancelled: AtomicBool,
}

impl Progress {
    fn check_cancelled(&self) -> io::Result<()> {
        if self.cancelled.load(Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }
}

// Count bytes on disk before decompression so the total matches the file list.
struct CountedFile<'a> {
    file: File,
    progress: &'a Progress,
}

impl Read for CountedFile<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        self.progress.bytes_read.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}

fn concatenate(inputs: &[Input], writer: &mut dyn Write, progress: &Progress) -> io::Result<()> {
    let mut buf = vec![0; BUFFER_SIZE];
    let mut needs_newline = false;
    for (index, input) in inputs.iter().enumerate() {
        progress.check_cancelled()?;
        progress.file_index.store(index, Relaxed);
        let read_error = |err| io::Error::other(format!("Cannot read {}: {err}", input.path.display()));
        let file = File::open(&input.path).map_err(read_error)?;
        let mut raw = BufReader::with_capacity(BUFFER_SIZE, CountedFile { file, progress });
        let mut source: Box<dyn Read + '_> = match input.format {
            Format::Gzip => Box::new(MultiGzDecoder::new(raw)),
            Format::Plain => {
                if raw.fill_buf().map_err(read_error)?.starts_with(&[0x1f, 0x8b]) {
                    return Err(read_error(io::Error::other("Gzip data needs a .gz extension")));
                }
                Box::new(raw)
            }
        };

        // Insert a separator only between nonempty files, never between chunks.
        let mut first_chunk = true;
        loop {
            progress.check_cancelled()?;
            let n = source.read(&mut buf).map_err(read_error)?;
            if n == 0 {
                break;
            }
            if first_chunk && needs_newline {
                writer.write_all(b"\n")?;
            }
            first_chunk = false;
            writer.write_all(&buf[..n])?;
            needs_newline = buf[n - 1] != b'\n';
        }
    }
    Ok(())
}

pub fn merge(inputs: &[Input], output: &Path, progress: &Progress) -> io::Result<()> {
    if inputs.len() < 2 {
        return Err(io::Error::other("Add at least two FASTQ files"));
    }
    let format = Format::from_path(output)
        .ok_or_else(|| io::Error::other("Use .fq, .fastq, .fq.gz or .fastq.gz for the output"))?;
    let exists = || io::Error::other("Output already exists. Choose a new file name.");
    if output.try_exists()? {
        return Err(exists());
    }

    // Keep the temporary file on the destination volume. An error or cancellation
    // drops it, and persist_noclobber also covers files created during the merge.
    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let mut temp = NamedTempFile::new_in(parent)
        .map_err(|err| io::Error::other(format!("Cannot create {}: {err}", output.display())))?;
    {
        let mut writer = BufWriter::with_capacity(BUFFER_SIZE, temp.as_file_mut());
        match format {
            Format::Plain => concatenate(inputs, &mut writer, progress)?,
            Format::Gzip => {
                let mut gzip = GzEncoder::new(&mut writer, Compression::fast());
                concatenate(inputs, &mut gzip, progress)?;
                gzip.finish()?;
            }
        }
        writer.flush()?;
    }
    progress.check_cancelled()?;
    temp.as_file().sync_all()?;
    progress.check_cancelled()?;
    temp.persist_noclobber(output)
        .map_err(|err| if err.error.kind() == io::ErrorKind::AlreadyExists { exists() } else { err.error })?;
    Ok(())
}

#[cfg(test)]
mod tests;
