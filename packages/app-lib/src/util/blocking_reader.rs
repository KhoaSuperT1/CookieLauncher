use std::{
    io::Read,
    marker::PhantomData,
    pin::Pin,
    task::{Context, Poll, ready},
};

use tokio::{
    io::{AsyncRead, ReadBuf},
    sync::mpsc,
};

const READ_BUF_SIZE: usize = 16 * 1024;
const CHANNEL_CAPACITY: usize = 32;

#[derive(Debug)]
pub(crate) struct Blocking<T> {
    rx: mpsc::Receiver<std::io::Result<Vec<u8>>>,
    leftover: (Vec<u8>, usize),
    _marker: PhantomData<fn() -> T>,
}

impl<T> Blocking<T>
where
    T: Read + Send + 'static,
{
    pub(crate) fn new(mut inner: T) -> Blocking<T> {
        let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
        tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; READ_BUF_SIZE];
            loop {
                match inner.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.blocking_send(Ok(buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                        continue;
                    }
                    Err(e) => {
                        let _ = tx.blocking_send(Err(e));
                        break;
                    }
                }
            }
        });

        Blocking {
            rx,
            leftover: (Vec::new(), 0),
            _marker: PhantomData,
        }
    }
}

impl<T> AsyncRead for Blocking<T>
where
    T: Read + Unpin + Send + 'static,
{
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        dst: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if dst.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }

        let (buf, pos) = &mut self.leftover;
        if *pos < buf.len() {
            let n = std::cmp::min(buf.len() - *pos, dst.remaining());
            dst.put_slice(&buf[*pos..*pos + n]);
            *pos += n;
            if *pos == buf.len() {
                buf.clear();
                *pos = 0;
            }
            return Poll::Ready(Ok(()));
        }

        match ready!(self.rx.poll_recv(cx)) {
            Some(Ok(chunk)) => {
                let n = std::cmp::min(chunk.len(), dst.remaining());
                dst.put_slice(&chunk[..n]);
                if n < chunk.len() {
                    self.leftover = (chunk, n);
                }
                Poll::Ready(Ok(()))
            }
            Some(Err(e)) => Poll::Ready(Err(e)),
            None => Poll::Ready(Ok(())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Blocking, READ_BUF_SIZE};
    use std::collections::VecDeque;
    use std::io::{self, Read};
    use tokio::io::AsyncReadExt;

    struct ChunkedReader {
        steps: VecDeque<io::Result<Vec<u8>>>,
        offset: usize,
    }

    impl Read for ChunkedReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if let Some(front) = self.steps.front() {
                match front {
                    Ok(chunk) => {
                        let remaining = &chunk[self.offset..];
                        let n = std::cmp::min(remaining.len(), buf.len());
                        buf[..n].copy_from_slice(&remaining[..n]);
                        self.offset += n;
                        if self.offset == chunk.len() {
                            self.steps.pop_front();
                            self.offset = 0;
                        }
                        return Ok(n);
                    }
                    Err(_) => {
                        let err = self.steps.pop_front().unwrap().unwrap_err();
                        return Err(err);
                    }
                }
            }
            Ok(0)
        }
    }

    #[tokio::test]
    async fn streams_multiple_chunks_with_leftover_and_eof() {
        let chunk_a: Vec<u8> = (0u8..50).collect();
        let chunk_b: Vec<u8> = (0..(READ_BUF_SIZE + 137))
            .map(|i| (i % 251) as u8)
            .collect();
        let chunk_c: Vec<u8> = b"final".to_vec();

        let mut expected = Vec::new();
        expected.extend_from_slice(&chunk_a);
        expected.extend_from_slice(&chunk_b);
        expected.extend_from_slice(&chunk_c);

        let reader = ChunkedReader {
            steps: VecDeque::from([
                Ok(chunk_a),
                Err(io::Error::new(io::ErrorKind::Interrupted, "retry")),
                Ok(chunk_b),
                Ok(chunk_c),
            ]),
            offset: 0,
        };

        let mut blocking = Blocking::new(reader);
        let mut out = Vec::new();
        let mut dst = [0u8; 13];
        let mut read_count = 0usize;

        loop {
            let n = blocking.read(&mut dst).await.unwrap();
            if n == 0 {
                break;
            }
            out.extend_from_slice(&dst[..n]);
            read_count += 1;
        }

        assert!(read_count > 1);
        assert_eq!(out, expected);
        assert_eq!(blocking.read(&mut dst).await.unwrap(), 0);
    }
}
