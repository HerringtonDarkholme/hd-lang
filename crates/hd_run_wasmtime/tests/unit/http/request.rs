mod tests {
    use crate::http::test_support::bounded_accept;
    use hd_run::Grants;
    use hd_run_wasmtime::internals::abi::WireIdentity;
    use hd_run_wasmtime::internals::http::request::{
        HttpError, MAX_DECODED_BYTES, Request, Settings, decode_bytes, send as send_request,
    };
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::Duration;

    const TEST_CA: &str = include_str!("../../../../../host/fixtures/tls/ca.pem");
    const TEST_SERVER_CERT: &str = include_str!("../../../../../host/fixtures/tls/server.pem");
    const TEST_SERVER_KEY: &str = include_str!("../../../../../host/fixtures/tls/server-key.pem");
    const TEST_CLIENT_CERT: &str = include_str!("../../../../../host/fixtures/tls/client.pem");
    const TEST_CLIENT_KEY: &str = include_str!("../../../../../host/fixtures/tls/client-key.pem");

    fn configured(url: String, settings: Settings) -> Request {
        Request {
            method: "GET".into(),
            url,
            headers: vec![],
            body: vec![],
            redirects: 0,
            settings,
        }
    }

    #[test]
    fn decoded_output_accepts_the_64_mib_boundary_and_rejects_the_next_byte() {
        let identity = vec!["identity".to_owned()];
        assert_eq!(
            decode_bytes(vec![0; MAX_DECODED_BYTES], &identity)
                .unwrap()
                .len(),
            MAX_DECODED_BYTES
        );
        assert_eq!(
            decode_bytes(vec![0; MAX_DECODED_BYTES + 1], &identity),
            Err(HttpError::OutputTooLarge)
        );
    }

    #[test]
    fn extra_root_and_client_identity_complete_a_mutual_tls_request() {
        use rustls::pki_types::pem::PemObject;
        use rustls::pki_types::{CertificateDer, PrivateKeyDer};
        use rustls::server::WebPkiClientVerifier;
        use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};

        let mut client_roots = RootCertStore::empty();
        client_roots
            .add(CertificateDer::from_pem_slice(TEST_CA.as_bytes()).unwrap())
            .unwrap();
        let verifier = WebPkiClientVerifier::builder(Arc::new(client_roots))
            .build()
            .unwrap();
        let server_chain = CertificateDer::pem_slice_iter(TEST_SERVER_CERT.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let server_key = PrivateKeyDer::from_pem_slice(TEST_SERVER_KEY.as_bytes()).unwrap();
        let config = ServerConfig::builder()
            .with_client_cert_verifier(verifier)
            .with_single_cert(server_chain, server_key)
            .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let peer = bounded_accept(&listener);
            peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            peer.set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let connection = ServerConnection::new(Arc::new(config)).unwrap();
            let mut tls = StreamOwned::new(connection, peer);
            let mut request = [0; 4096];
            assert!(tls.read(&mut request).unwrap() > 0);
            tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .unwrap();
        });
        let request = configured(
            format!("https://{address}/"),
            Settings {
                tls_roots: vec![TEST_CA.into()],
                tls_identity: Some(WireIdentity {
                    certificate_chain: TEST_CLIENT_CERT.into(),
                    private_key: TEST_CLIENT_KEY.into(),
                }),
                ..Settings::default()
            },
        );
        let response = send_request(
            request,
            &Grants::default(),
            None,
            &hd_run_wasmtime::internals::http::connector::Cancel::default(),
        )
        .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"ok");
        server.join().unwrap();
    }
}
