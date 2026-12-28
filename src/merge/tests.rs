use super::*;
use flate2::{Compression, read::MultiGzDecoder, write::GzEncoder};
use std::fs;
use tempfile::tempdir;

const A: &[u8] = b"@a\nAC\n+\n!!\n";
const B: &[u8] = b"@b\r\nGT\r\n+\r\n##\r\n";

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut writer = GzEncoder::new(Vec::new(), Compression::default());
    writer.write_all(data).unwrap();
    writer.finish().unwrap()
}

fn input(dir: &Path, name: &str, data: &[u8]) -> Input {
    let path = dir.join(name);
    fs::write(&path, data).unwrap();
    Input::open(path).unwrap()
}

#[test]
fn gzip_members_are_copied_byte_for_byte_in_order() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let first = [gzip(B), gzip(A), gzip(b"")].concat();
    let long = A.repeat(BUFFER_SIZE / A.len() + 10);
    let mut encoder = GzEncoder::new(Vec::new(), Compression::none());
    encoder.write_all(&long).unwrap();
    let second = encoder.finish().unwrap();
    let files = [input(dir, "z.FQ.GZ", &first), input(dir, "a.fastq.gz", &second)];
    let out = dir.join("joined.FASTQ.GZ");
    let progress = Progress::default();
    merge(&files, &out, &progress).unwrap();
    let data = fs::read(out).unwrap();
    assert_eq!(data, [first, second].concat());
    assert_eq!(progress.bytes_read.load(Relaxed), files.iter().map(|f| f.size).sum::<u64>());
    let mut decoded = Vec::new();
    MultiGzDecoder::new(data.as_slice()).read_to_end(&mut decoded).unwrap();
    assert_eq!(decoded, [B, A, &long].concat());
}

#[test]
fn mixed_inputs_and_mismatched_outputs_are_rejected() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let plain = input(dir, "a.fq", A);
    let compressed = input(dir, "b.fq.gz", &gzip(B));
    let plain_out = dir.join("joined.fastq");
    let gzip_out = dir.join("joined.fastq.gz");
    for (files, out) in [
        ([plain.clone(), compressed.clone()], &plain_out),
        ([compressed.clone(), plain.clone()], &gzip_out),
        ([plain, input(dir, "c.fastq", B)], &gzip_out),
        ([compressed, input(dir, "d.fastq.gz", &gzip(A))], &plain_out),
    ] {
        let progress = Progress::default();
        assert!(merge(&files, out, &progress).is_err());
        assert_eq!(progress.bytes_read.load(Relaxed), 0);
        assert!(!out.exists());
    }
}

#[test]
fn plain_output_adds_only_missing_separators_between_nonempty_files() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let long = A.repeat(BUFFER_SIZE / A.len() + 10);
    let files = [
        input(dir, "first.fq", long.strip_suffix(b"\n").unwrap()),
        input(dir, "empty.fq", b""),
        input(dir, "next.fastq", B),
        input(dir, "last.FQ", A),
    ];
    let out = dir.join("joined.FASTQ");
    merge(&files, &out, &Progress::default()).unwrap();
    assert_eq!(fs::read(out).unwrap(), [long.as_slice(), B, A].concat());
}

#[test]
fn invalid_names_and_existing_files_are_rejected_without_overwriting() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let files = [input(dir, "a.fq", A), input(dir, "b.fastq", B)];
    let existing = dir.join("existing.fastq");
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
    let files = [input(dir, "a.fq.gz", &gzip(A)), input(dir, "bad.fq.gz", B)];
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
fn gzip_inputs_need_a_valid_header_and_minimum_member_size() {
    let dir = tempdir().unwrap();
    let dir = dir.path();
    let out = dir.join("joined.fq.gz");
    let mut wrong_method = gzip(B);
    wrong_method[2] = 0;
    let mut reserved_flags = gzip(B);
    reserved_flags[3] |= 0x80;
    for bad in [vec![], gzip(A)[..19].to_vec(), B.repeat(3), wrong_method, reserved_flags] {
        let files = [input(dir, "a.fq.gz", &gzip(A)), input(dir, "b.fastq.gz", &bad)];
        assert!(merge(&files, &out, &Progress::default()).is_err());
        assert!(!out.exists());
    }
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
