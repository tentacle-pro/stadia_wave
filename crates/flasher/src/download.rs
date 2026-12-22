use anyhow::{Result, bail, ensure};
use reqwest::Client;

const GITHUB_MIRRORS: [&str; 1] = ["https://gh-proxy.com/"];

fn is_github_origin(url: &str) -> bool {
    [
        "https://github.com/",
        "https://raw.githubusercontent.com/",
        "https://api.github.com/",
    ]
    .iter()
    .any(|prefix| url.starts_with(prefix))
}

/// Build the ordered candidate URL list for GitHub origins.
/// When `prefer_mirror` is true (e.g. `zh-Hans` locale), `gh-proxy.com` is tried before GitHub.
pub fn ordered_sources(origins: &[&str], prefer_mirror: bool) -> Vec<String> {
    let direct = origins.iter().map(|url| (*url).to_owned());
    let mirrored = GITHUB_MIRRORS.into_iter().flat_map(|mirror| {
        origins
            .iter()
            .filter(|url| is_github_origin(url))
            .map(move |url| format!("{mirror}{url}"))
    });
    if prefer_mirror {
        mirrored.chain(direct).collect()
    } else {
        direct.chain(mirrored).collect()
    }
}

/// Try GitHub and its mirrors in order. Only return a response accepted by `verify`.
pub async fn fetch_github<T>(
    client: &Client,
    origins: &[&str],
    max_bytes: usize,
    verify: impl Fn(Vec<u8>) -> Result<T>,
) -> Result<T> {
    fetch_github_ordered(client, origins, false, max_bytes, verify).await
}

/// Like [`fetch_github`], but tries mirrors before GitHub when `prefer_mirror` is true.
pub async fn fetch_github_ordered<T>(
    client: &Client,
    origins: &[&str],
    prefer_mirror: bool,
    max_bytes: usize,
    verify: impl Fn(Vec<u8>) -> Result<T>,
) -> Result<T> {
    fetch_sources(
        client,
        ordered_sources(origins, prefer_mirror),
        max_bytes,
        verify,
    )
    .await
}

async fn fetch_sources<T>(
    client: &Client,
    urls: impl IntoIterator<Item = String>,
    max_bytes: usize,
    verify: impl Fn(Vec<u8>) -> Result<T>,
) -> Result<T> {
    let mut failures = Vec::new();
    for url in urls {
        match fetch_body(client, &url, max_bytes).await.and_then(&verify) {
            Ok(value) => return Ok(value),
            Err(err) => {
                log::warn!("Download failed from {url}: {err:#}");
                let host = url.split('/').nth(2).unwrap_or(&url);
                failures.push(format!("{host}: {err:#}"));
            }
        }
    }
    ensure!(!failures.is_empty(), "No download sources configured");
    bail!("{}", failures.join("\n"))
}

async fn fetch_body(client: &Client, url: &str, max_bytes: usize) -> Result<Vec<u8>> {
    let mut response = client.get(url).send().await?;
    ensure!(response.status().is_success(), "HTTP {}", response.status());
    if let Some(size) = response.content_length() {
        ensure!(
            size <= max_bytes as u64,
            "Response exceeds {max_bytes} bytes"
        );
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            chunk.len() <= max_bytes - bytes.len(),
            "Response exceeds {max_bytes} bytes"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    #[test]
    fn ordered_sources_respects_prefer_mirror_and_uses_gh_proxy_only() {
        let raw = "https://raw.githubusercontent.com/owner/repo/main/firmware.bin";
        let release = "https://github.com/owner/repo/releases/download/v1/firmware.bin";
        let api = "https://api.github.com/repos/owner/repo/releases?per_page=15";
        let other = "https://github.com.example.org/firmware.bin";

        assert_eq!(
            ordered_sources(&[raw, release, api, other], false),
            vec![
                raw.to_owned(),
                release.to_owned(),
                api.to_owned(),
                other.to_owned(),
                format!("https://gh-proxy.com/{raw}"),
                format!("https://gh-proxy.com/{release}"),
                format!("https://gh-proxy.com/{api}"),
            ]
        );

        assert_eq!(
            ordered_sources(&[raw, release, api, other], true),
            vec![
                format!("https://gh-proxy.com/{raw}"),
                format!("https://gh-proxy.com/{release}"),
                format!("https://gh-proxy.com/{api}"),
                raw.to_owned(),
                release.to_owned(),
                api.to_owned(),
                other.to_owned(),
            ]
        );
    }

    #[tokio::test]
    async fn download_continues_after_http_body_and_verification_failures() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let attempts = [
                ("/origin", "503 Service Unavailable", 0, ""),
                ("/truncated", "200 OK", 5, "no"),
                ("/proxy-one", "200 OK", 4, "fake"),
                ("/proxy-two", "200 OK", 4, "good"),
            ];
            for (path, status, length, body) in attempts {
                let (mut socket, _) = listener.accept().unwrap();
                let mut request = BufReader::new(&socket);
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                assert!(line.starts_with(&format!("GET {path} ")));
                while line != "\r\n" {
                    line.clear();
                    if request.read_line(&mut line).unwrap() == 0 {
                        break;
                    }
                }
                write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}").unwrap();
            }
        });
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let urls = ["origin", "truncated", "proxy-one", "proxy-two", "unused"]
            .map(|path| format!("http://{address}/{path}"));
        let bytes = fetch_sources(&client, urls, 8, |bytes| {
            ensure!(bytes == b"good", "Checksum mismatch");
            Ok(bytes)
        })
        .await
        .unwrap();
        assert_eq!(bytes, b"good");
        server.join().unwrap();
    }
}
