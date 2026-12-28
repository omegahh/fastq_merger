use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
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

    pub fn validate_output(self, path: &Path) -> Result<(), &'static str> {
        if Self::from_path(path) == Some(self) {
            return Ok(());
        }
        Err(match self {
            Self::Plain => "Use .fq or .fastq for plain output.",
            Self::Gzip => "Use .fq.gz or .fastq.gz for gzip output.",
        })
    }

    fn check_header(self, bytes: &[u8]) -> io::Result<()> {
        match (self, bytes) {
            (Self::Plain, [0x1f, 0x8b, ..]) => Err(io::Error::other("Gzip data needs a .gz extension")),
            (Self::Plain, _) => Ok(()),
            // Minimum member size: 10 header bytes, 2 deflate bytes and 8 trailer bytes.
            (Self::Gzip, [0x1f, 0x8b, 8, flags, ..]) if flags & 0xe0 == 0 && bytes.len() >= 20 => Ok(()),
            (Self::Gzip, _) => Err(io::Error::other("Invalid gzip header or incomplete gzip file")),
        }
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

pub fn validate_inputs(inputs: &[Input]) -> Result<(), &'static str> {
    if inputs.windows(2).any(|pair| pair[0].format != pair[1].format) {
        return Err("Choose either all plain files or all gzip files.");
    }
    Ok(())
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

fn concatenate(inputs: &[Input], writer: &mut dyn Write, progress: &Progress) -> io::Result<()> {
    let mut buf = Vec::with_capacity(BUFFER_SIZE);
    let mut needs_newline = false;
    for (index, input) in inputs.iter().enumerate() {
        progress.check_cancelled()?;
        progress.file_index.store(index, Relaxed);
        let read_error = |err| io::Error::other(format!("Cannot read {}: {err}", input.path.display()));
        let mut file = File::open(&input.path).map_err(read_error)?;

        // Gzip members concatenate verbatim. Only plain files can need a separator.
        let mut first_chunk = true;
        loop {
            progress.check_cancelled()?;
            buf.clear();
            (&mut file).take(BUFFER_SIZE as u64).read_to_end(&mut buf).map_err(read_error)?;
            if first_chunk {
                input.format.check_header(&buf).map_err(read_error)?;
            }
            if buf.is_empty() {
                break;
            }
            if first_chunk && needs_newline {
                writer.write_all(b"\n")?;
            }
            first_chunk = false;
            writer.write_all(&buf)?;
            progress.bytes_read.fetch_add(buf.len() as u64, Relaxed);
            needs_newline = input.format == Format::Plain && !buf.ends_with(b"\n");
        }
    }
    Ok(())
}

pub fn merge(inputs: &[Input], output: &Path, progress: &Progress) -> io::Result<()> {
    if inputs.len() < 2 {
        return Err(io::Error::other("Add at least two FASTQ files"));
    }
    validate_inputs(inputs).map_err(io::Error::other)?;
    inputs[0].format.validate_output(output).map_err(io::Error::other)?;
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
        concatenate(inputs, &mut writer, progress)?;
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
