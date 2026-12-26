use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use sha2::Digest;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::OnceCell;

const MAX_REQUEST_BYTES: usize = 8192;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

struct OfflineSkinServer {
    port: u16,
    textures: Arc<DashMap<String, Arc<Vec<u8>>>>,
}

static SERVER: OnceCell<OfflineSkinServer> = OnceCell::const_new();

async fn get_or_start_server() -> crate::Result<&'static OfflineSkinServer> {
    SERVER
        .get_or_try_init(|| async {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let port = listener.local_addr()?.port();
            let textures: Arc<DashMap<String, Arc<Vec<u8>>>> =
                Arc::new(DashMap::new());
            let server_textures = Arc::clone(&textures);

            tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        continue;
                    };
                    let conn_textures = Arc::clone(&server_textures);
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, conn_textures).await;
                    });
                }
            });

            Ok::<_, crate::Error>(OfflineSkinServer { port, textures })
        })
        .await
}

pub async fn register_skin(png_bytes: Vec<u8>) -> crate::Result<String> {
    let server = get_or_start_server().await?;
    let hash = crate::util::content_hash::encode_hex(
        sha2::Sha256::digest(&png_bytes).as_slice(),
    );
    server.textures.insert(hash.clone(), Arc::new(png_bytes));
    Ok(format!(
        "http://127.0.0.1:{}/textures/{hash}.png",
        server.port
    ))
}

async fn handle_connection(
    mut stream: TcpStream,
    textures: Arc<DashMap<String, Arc<Vec<u8>>>>,
) -> std::io::Result<()> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];

    let read_result = tokio::time::timeout(REQUEST_TIMEOUT, async {
        loop {
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..n]);
            if buffer.windows(4).any(|w| w == b"\r\n\r\n")
                || buffer.len() >= MAX_REQUEST_BYTES
            {
                break;
            }
        }
        Ok::<(), std::io::Error>(())
    })
    .await;

    if read_result.is_err() || buffer.is_empty() {
        return Ok(());
    }

    let request = String::from_utf8_lossy(&buffer);
    let Some(request_line) = request.lines().next() else {
        return write_status(&mut stream, "400 Bad Request").await;
    };
    let mut parts = request_line.split_whitespace();
    let Some(method) = parts.next() else {
        return write_status(&mut stream, "400 Bad Request").await;
    };
    let Some(target) = parts.next() else {
        return write_status(&mut stream, "400 Bad Request").await;
    };

    if method != "GET" && method != "HEAD" {
        return write_status(&mut stream, "405 Method Not Allowed").await;
    }

    let path = target.split('?').next().unwrap_or(target);
    let Some(hash) = path
        .strip_prefix("/textures/")
        .and_then(|rest| rest.strip_suffix(".png"))
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return write_status(&mut stream, "404 Not Found").await;
    };

    let Some(png_bytes) = textures
        .get(&hash.to_ascii_lowercase())
        .map(|entry| Arc::clone(&entry))
    else {
        return write_status(&mut stream, "404 Not Found").await;
    };

    let headers = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nCache-Control: public, max-age=31536000\r\nConnection: close\r\n\r\n",
        png_bytes.len()
    );
    stream.write_all(headers.as_bytes()).await?;
    if method == "GET" {
        stream.write_all(&png_bytes).await?;
    }
    stream.flush().await
}

async fn write_status(
    stream: &mut TcpStream,
    status: &str,
) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn raw_http_request(url: &str, method: &str) -> (String, Vec<u8>) {
        let parsed = url::Url::parse(url).unwrap();
        let host = parsed.host_str().unwrap();
        let port = parsed.port().unwrap();
        let path = parsed.path();

        let mut stream = TcpStream::connect((host, port)).await.unwrap();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.unwrap();

        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();

        let split = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("HTTP response should contain header separator");
        let headers = String::from_utf8_lossy(&response[..split]).to_string();
        let body = response[split + 4..].to_vec();
        (headers, body)
    }

    #[tokio::test]
    async fn serves_registered_skin_and_returns_404_for_unknown() {
        let png =
            include_bytes!("../api/minecraft_skins/assets/test/notch.png")
                .to_vec();
        let url = register_skin(png.clone()).await.unwrap();
        assert!(url.starts_with("http://127.0.0.1:"));
        assert!(url.ends_with(".png"));

        let (get_headers, get_body) = raw_http_request(&url, "GET").await;
        assert!(get_headers.starts_with("HTTP/1.1 200 OK"));
        assert!(get_headers.contains("Content-Type: image/png"));
        assert_eq!(get_body, png);

        let (head_headers, head_body) = raw_http_request(&url, "HEAD").await;
        assert!(head_headers.starts_with("HTTP/1.1 200 OK"));
        assert!(
            head_headers.contains(&format!("Content-Length: {}", png.len()))
        );
        assert!(head_body.is_empty());

        let parsed = url::Url::parse(&url).unwrap();
        let unknown_url = format!(
            "http://127.0.0.1:{}/textures/{}.png",
            parsed.port().unwrap(),
            "0".repeat(64)
        );
        let (not_found_headers, _) =
            raw_http_request(&unknown_url, "GET").await;
        assert!(not_found_headers.starts_with("HTTP/1.1 404 Not Found"));
    }
}
