use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

/// A runtime of a test's own, for the async parts alone.
pub(crate) fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

pub(crate) fn reserved_refused_port() -> (SocketAddr, [TcpStream; 2]) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client =
        TcpStream::connect_timeout(&listener.local_addr().unwrap(), Duration::from_secs(1))
            .unwrap();
    let (peer, _) = listener.accept().unwrap();
    // An established client's source port stays reserved but has no
    // listener, so an unrelated connection tuple is refused. Merely
    // binding an unlistening socket would instead time out on Darwin.
    (client.local_addr().unwrap(), [client, peer])
}
