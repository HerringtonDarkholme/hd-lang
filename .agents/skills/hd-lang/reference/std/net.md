# Module `std.net`

Open TCP and UDP sockets and look up host names.

std.net.NetError  pub enum NetError  Why a lookup or a socket call failed.
std.net.Net  pub trait Net  The capability to look up names and open sockets.
std.net.lookup  pub fn lookup!(host: string) -> Result[List[string], NetError] $ Net  Resolves a host name to its addresses, as text.
std.net.connect  pub fn connect!(host: string, port: u16) -> Result[*mut dyn TcpStream, NetError] $ Net  Opens a TCP connection to `host` and `port`.
std.net.listen  pub fn listen!(host: string, port: u16) -> Result[*mut dyn TcpListener, NetError] $ Net  Starts listening for TCP connections on `host` and `port`.
std.net.bind_udp  pub fn bind_udp!(host: string, port: u16) -> Result[*mut dyn UdpSocket, NetError] $ Net  Opens a UDP socket bound to `host` and `port`.
std.net.TcpStream  pub trait TcpStream < AsyncDisposable  A TCP connection: read and write bytes in order.
std.net.TcpListener  pub trait TcpListener < AsyncDisposable  A listening TCP socket.
std.net.Datagram  pub struct Datagram  One UDP message, with the address it came from or goes to.
std.net.UdpSocket  pub trait UdpSocket < AsyncDisposable  A UDP socket: send and receive datagrams.
std.net.ScriptedStream  pub struct ScriptedStream  A TCP stream for tests: it returns your chunks in order and records what is written.
std.net.ScriptedListener  pub struct ScriptedListener  A TCP listener for tests: it accepts the streams you give it, in order.
std.net.ScriptedUdp  pub struct ScriptedUdp  A UDP socket for tests: it receives the datagrams you give it and records what is sent.
std.net.ScriptedNet  pub struct ScriptedNet  The test `std.net.Net` provider: it answers from what you add, records each call, and opens no socket.
