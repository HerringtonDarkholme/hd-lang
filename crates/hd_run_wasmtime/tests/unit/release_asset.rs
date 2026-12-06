use crate::http::test_support::server;
use hd_run_wasmtime::release_asset::download;

#[test]
fn release_download_keeps_binary_bytes_beyond_the_text_reader_limit() -> Result<(), String> {
    // ureq's convenience text/vector readers default to ten MiB. Asset
    // streaming must not inherit that cap or reinterpret non-UTF-8 bytes.
    let body: Vec<u8> = (0u8..=255).cycle().take(10 * 1024 * 1024 + 17).collect();
    let mut response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(&body);
    let (url, peer) = server(response);
    let mut actual = Vec::new();
    download(&url, &mut actual)?;
    let request = peer
        .join()
        .map_err(|_| "release fixture server panicked".to_owned())?;
    assert!(request.starts_with(b"GET /path?q=1 HTTP/1.1"));
    assert_eq!(actual.len(), body.len());
    assert!(actual == body, "release bytes must remain unchanged");
    Ok(())
}

#[test]
fn a_missing_release_asset_writes_no_bytes() -> Result<(), String> {
    let (url, peer) = server(
        b"HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope".to_vec(),
    );
    let mut actual = Vec::new();
    let result = download(&url, &mut actual);
    peer.join()
        .map_err(|_| "release fixture server panicked".to_owned())?;
    assert!(result.is_err(), "a non-successful status is an error");
    assert!(actual.is_empty(), "an error response is not an artifact");
    Ok(())
}

#[test]
fn release_download_propagates_a_failed_cache_write() -> Result<(), String> {
    struct Refused;
    impl std::io::Write for Refused {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("fixture cache write failed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (url, peer) =
        server(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata".to_vec());
    let result = download(&url, &mut Refused);
    peer.join()
        .map_err(|_| "release fixture server panicked".to_owned())?;
    assert!(result.is_err_and(|why| why.contains("fixture cache write failed")));
    Ok(())
}
