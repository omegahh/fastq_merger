use super::*;
use std::fs;
use tempfile::tempdir;

const A: &[u8] = b"@a\nAC\n+\n!!\n";
const B: &[u8] = b"@b\r\nGT\r\n+\r\n##\r\n";

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut writer = GzEncoder::new(Vec::new(), Compression::fast());
    writer.write_all(data).unwrap();
    writer.finish().unwrap()
}

fn input(dir: &Path, name: &str, data: &[u8]) -> Input {
    let path = dir.join(name);
    fs::write(&path, data).unwrap();
    Input::open(path).unwrap()
}

#[test]
fn mixed_inputs_preserve_order_and_decode_every_gzip_member() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let files = [
        input(dir, "z.FQ.GZ", &[gzip(B), gzip(A)].concat()),
        input(dir, "a.fastq", A),
        input(dir, "b.fq", B),
        input(dir, "c.fastq.gz", &gzip(A)),
    ];
    let out = dir.join("joined.fq");
    let progress = Progress::default();
    merge(&files, &out, &progress).unwrap();
    assert_eq!(fs::read(out).unwrap(), [B, A, A, B, A].concat());
    assert_eq!(progress.bytes_read.load(Relaxed), files.iter().map(|f| f.size).sum::<u64>());
}

#[test]
fn gzip_output_is_one_stream_and_only_missing_separators_are_added() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let long = A.repeat(BUFFER_SIZE / A.len() + 10);
    let files = [
        input(dir, "first.fq", long.strip_suffix(b"\n").unwrap()),
        input(dir, "empty.fq.gz", &gzip(b"")),
        input(dir, "last.fq", B),
    ];
    let out = dir.join("joined.FASTQ.GZ");
    merge(&files, &out, &Progress::default()).unwrap();
    let data = fs::read(out).unwrap();
    let mut decoder = flate2::bufread::GzDecoder::new(data.as_slice());
    let mut decoded = vec![];
    decoder.read_to_end(&mut decoded).unwrap();
    assert!(decoder.into_inner().is_empty());
    assert_eq!(decoded, [long.as_slice(), B].concat());
}

#[test]
fn invalid_names_and_existing_files_are_rejected_without_overwriting() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let files = [input(dir, "a.fq", A), input(dir, "b.fastq", B)];
    let existing = dir.join("existing.fastq.gz");
    fs::write(&existing, b"keep").unwrap();
    assert!(Input::open(dir.join("bad.txt.gz")).is_err());
    for out in [dir.join("bad.gz"), existing.clone(), files[0].path.clone()] {
        assert!(merge(&files, &out, &Progress::default()).is_err());
    }
    assert_eq!(fs::read(existing).unwrap(), b"keep");
    assert_eq!(fs::read(&files[0].path).unwrap(), A);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
}

#[test]
fn failed_and_cancelled_merges_leave_no_partial_files() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let mut corrupt = gzip(B);
    corrupt.pop();
    let files = [input(dir, "a.fq", A), input(dir, "bad.fq.gz", &corrupt)];
    let out = dir.join("joined.fq.gz");
    let progress = Progress::default();
    let error = merge(&files, &out, &progress).unwrap_err();
    assert!(error.to_string().contains("bad.fq.gz"));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    progress.cancelled.store(true, Relaxed);
    assert_eq!(merge(&files, &out, &progress).unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    fs::remove_file(&files[1].path).unwrap();
    assert!(merge(&files, &out, &Progress::default()).is_err());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn mislabeled_gzip_input_cannot_put_compressed_bytes_in_plain_output() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let files = [input(dir, "a.fq", A), input(dir, "b.fastq", &gzip(B))];
    let out = dir.join("joined.fastq");
    let err = merge(&files, &out, &Progress::default()).unwrap_err();
    assert!(err.to_string().contains("b.fastq"));
    assert!(!out.exists());
}

#[test]
fn cancellation_is_checked_between_chunks_of_a_single_file() {
    struct CancelAfterWrite<'a>(&'a Progress);
    impl Write for CancelAfterWrite<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            assert!(!self.0.cancelled.swap(true, Relaxed));
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let dir = tempdir().unwrap();
    let files = [input(dir.path(), "a.fq", &A.repeat(BUFFER_SIZE / A.len() * 3))];
    let progress = Progress::default();
    let error = concatenate(&files, &mut CancelAfterWrite(&progress), &progress).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(progress.bytes_read.load(Relaxed) < files[0].size);
}
