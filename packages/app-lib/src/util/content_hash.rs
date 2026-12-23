use sha1_smol::Sha1;
use sha2::{Digest, Sha512};
use std::path::Path;
use tokio::fs::File;
use tokio::io::{AsyncRead, AsyncWrite, BufReader, copy_buf};
use tokio_util::io::InspectReader;

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct FileHashes {
    pub sha1: String,
    pub sha512: String,
    pub size: u64,
}

#[derive(Default)]
pub(crate) struct ContentHasher {
    sha1: Sha1,
    sha512: Sha512,
}

impl ContentHasher {
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.sha1.update(bytes);
        self.sha512.update(bytes);
    }

    pub(crate) fn finish(self, size: u64) -> FileHashes {
        FileHashes {
            sha1: self.sha1.digest().to_string(),
            sha512: encode_hex(self.sha512.finalize().as_slice()),
            size,
        }
    }
}

pub(crate) async fn temporary_file(
    directory: Option<&Path>,
) -> crate::Result<(File, tempfile::TempPath)> {
    let directory = directory.map(Path::to_path_buf);
    let (file, path) = tokio::task::spawn_blocking(move || {
        match directory {
            Some(directory) => tempfile::NamedTempFile::new_in(directory),
            None => tempfile::NamedTempFile::new(),
        }
        .map(tempfile::NamedTempFile::into_parts)
    })
    .await??;
    Ok((File::from_std(file), path))
}

pub(crate) async fn hash_file(path: &Path) -> crate::Result<FileHashes> {
    hash_file_with_progress(path, &|_| {}).await
}

pub(crate) async fn hash_file_with_progress(
    path: &Path,
    on_read: &(dyn Fn(u64) + Send + Sync),
) -> crate::Result<FileHashes> {
    let file = File::open(path).await?;
    copy_and_hash(file, &mut tokio::io::sink(), on_read).await
}

pub(crate) async fn copy_and_hash(
    input: impl AsyncRead + Unpin,
    output: &mut (impl AsyncWrite + Unpin),
    on_read: &(dyn Fn(u64) + Send + Sync),
) -> crate::Result<FileHashes> {
    let mut hashes = ContentHasher::default();
    let size = {
        let reader = InspectReader::new(input, |bytes| {
            hashes.update(bytes);
            on_read(bytes.len() as u64);
        });
        let mut reader = BufReader::with_capacity(256 * 1024, reader);
        copy_buf(&mut reader, output).await?
    };
    Ok(hashes.finish(size))
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_hasher_computes_sha1_and_sha512_in_single_pass() {
        let mut empty = ContentHasher::default();
        empty.update(b"");
        let empty_hashes = empty.finish(0);
        assert_eq!(empty_hashes.sha1, "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            empty_hashes.sha512,
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        );

        let mut hello = ContentHasher::default();
        hello.update(b"hello ");
        hello.update(b"world");
        let hello_hashes = hello.finish(11);
        assert_eq!(hello_hashes.size, 11);
        assert_eq!(hello_hashes.sha1, "2aae6c35c94fcfb415dbe95f408b9ce91ee846ed");
        assert_eq!(
            hello_hashes.sha512,
            "309ecc489c12d6eb4cc40f50c902f2b4d0ed77ee511a7c7a9bcd3ca86d4cd86f989dd35bc5ff499670da34255b45b0cfd830e81f605dcf7dc5542e93ae9cd76f"
        );
    }
}
