# Module `std.net`

Open TCP and UDP sockets and look up host names.

## Choosing a protocol

| Task | Use |
|---|---|
| Open a TCP stream for a database protocol or line service | [`connect!`] |
| Accept connections for a server such as a chat service | [`listen!`] |
| Send and receive datagrams for a DNS probe | [`bind_udp!`] |
| Make web requests with redirects, TLS and body handling | `std.http` |

## Managing a socket

Bind each socket with `using!` so it closes when the block ends.
Most TCP clients only need [`connect!`], [`TcpStream.read`] and
[`TcpStream.write`].

## Network access in tests

A function that opens a socket declares `$ Net`. A program run by `hd`
can reach only the hosts it was granted. In a test, install
[`ScriptedNet`] with scripted streams to avoid real network access.

## Examples

```hd
use std.net.{Net, NetError, ScriptedNet, ScriptedStream, TcpStream, connect}

fn ping!(host: string) -> Result[string, NetError] $ Net:
    using! stream = connect!(host, 7000)?
    stream.write!("ping\n".to_utf8())?
    reply := stream.read!(64)?
    .Ok(string::from_utf8(reply).unwrap().trim())

stream := ScriptedStream::new(["pong\n".to_utf8()])
net := ScriptedNet::new()
net.add_connection("echo.test:7000", stream)
$.with(Net=net):
    assert_equal(ping!("echo.test"), .Ok("pong"))
assert_equal(stream.written(), "ping\n".to_utf8())
```

<a id="Datagram"></a>
## `Datagram`

```hd
pub struct Datagram:
    pub bytes: List[u8]
    pub host: string
    pub port: u16
```

One UDP message, with the address it came from or goes to.

### Examples

```hd
use std.net.Datagram

packet := Datagram { bytes: [72, 105], host: "10.0.0.1", port: 53 }
assert_equal(packet.bytes.len(), 2)
```

<a id="ScriptedStream"></a>
## `ScriptedStream`

```hd
pub struct ScriptedStream:
    # private fields omitted
```

A TCP stream for tests: it returns your chunks in order and records what is
written.

Each [`TcpStream.read`] returns the next chunk, split if `max` is smaller. An empty
chunk marks the end of the stream. Use [`ScriptedStream.written`] to check what your code
sent. Past the end of the script, a call fails at once.

### Examples

```hd
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new(["ab".to_utf8(), "cd".to_utf8()])
assert_equal(stream.read!(10), .Ok("ab".to_utf8()))
stream.write!("hi".to_utf8()).unwrap()
assert_equal(stream.written(), "hi".to_utf8())
```

`impl ScriptedStream`

<h3 id="ScriptedStream.new"><code>pub fn new(reads: List[List[u8]]) -&gt; *mut ScriptedStream</code></h3>

Returns a stream whose [`TcpStream.read`] calls return the chunks of `reads`, one
each.

#### Examples

```hd
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([[1, 2, 3]])
assert_equal(stream.read!(2), .Ok([1, 2]))
assert_equal(stream.read!(2), .Ok([3]))
```

<h3 id="ScriptedStream.failing"><code>pub fn failing(reads: List[List[u8]], error: NetError) -&gt; *mut ScriptedStream</code></h3>

Returns a stream that returns `reads`, then fails every call with
`error`.

Use it to test how your code handles a connection that drops or times
out.

#### Examples

```hd
use std.net.{NetError, ScriptedStream, TcpStream}

stream := ScriptedStream::failing([[1]], NetError.Timeout)
assert_equal(stream.read!(8), .Ok([1]))
assert_equal(stream.read!(8), .Err(NetError.Timeout))
```

<h3 id="ScriptedStream.written"><code>pub fn written(&amp;self) -&gt; List[u8]</code></h3>

Returns every byte written to the stream, in order.

#### Examples

```hd
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
stream.write!([1]).unwrap()
stream.write!([2]).unwrap()
assert_equal(stream.written(), [1, 2])
```

<h3 id="ScriptedStream.timeout"><code>pub fn timeout(&amp;self) -&gt; Duration?</code></h3>

Returns the timeout last set with `set_timeout`, or `.None` before any
call.

#### Examples

```hd
use std.time.s
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
stream.set_timeout(.Some(2s)).unwrap()
assert_equal(stream.timeout(), .Some(2s))
```

<h3 id="ScriptedStream.nodelay"><code>pub fn nodelay(&amp;self) -&gt; bool</code></h3>

Returns whether [`TcpStream.set_nodelay`] last turned the option on.

#### Examples

```hd
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
stream.set_nodelay(true).unwrap()
assert(stream.nodelay())
```

<h3 id="ScriptedStream.keepalive"><code>pub fn keepalive(&amp;self) -&gt; Duration?</code></h3>

Returns the idle time last set with [`TcpStream.set_keepalive`], or `.None`.

#### Examples

```hd
use std.time.s
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
stream.set_keepalive(.Some(30s)).unwrap()
assert_equal(stream.keepalive(), .Some(30s))
```

<h3 id="ScriptedStream.is_closed"><code>pub fn is_closed(&amp;self) -&gt; bool</code></h3>

Returns whether the socket has been closed.

#### Examples

```hd
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
assert(!stream.is_closed())
stream.close().unwrap()
assert(stream.is_closed())
```

<a id="ScriptedListener"></a>
## `ScriptedListener`

```hd
pub struct ScriptedListener:
    # private fields omitted
```

A TCP listener for tests: it accepts the streams you give it, in order.

Each [`TcpListener.accept`] returns the next scripted stream. Past the end of the script
it fails, or returns the error you chose with [`ScriptedStream.failing`].

### Examples

```hd
use std.net.{ScriptedListener, ScriptedStream, TcpListener, TcpStream}

listener := ScriptedListener::new([ScriptedStream::new([[1]])])
client := listener.accept!().unwrap()
assert_equal(client.read!(8), .Ok([1]))
assert(listener.accept!().is_err())
```

`impl ScriptedListener`

<h3 id="ScriptedListener.new"><code>pub fn new(connections: List[*mut ScriptedStream]) -&gt; *mut ScriptedListener</code></h3>

Returns a listener that accepts the streams of `connections` in order.

#### Examples

```hd
use std.net.{ScriptedListener, ScriptedStream, TcpListener}

listener := ScriptedListener::new([ScriptedStream::new([])])
assert(listener.accept!().is_ok())
```

<h3 id="ScriptedListener.failing"><code>pub fn failing(
    connections: List[*mut ScriptedStream],
    error: NetError,
) -&gt; *mut ScriptedListener</code></h3>

Returns a listener or socket that serves its script, then fails every
call with `error`.

A test uses it to script an [`TcpListener.accept`] or [`UdpSocket.receive`] that times out with
`NetError.Timeout`.

#### Examples

```hd
use std.net.{NetError, ScriptedListener, TcpListener}

listener := ScriptedListener::failing([], NetError.Timeout)
assert_equal(listener.accept!().is_err(), true)
```

<h3 id="ScriptedListener.timeout"><code>pub fn timeout(&amp;self) -&gt; Duration?</code></h3>

Returns the timeout last set with `set_timeout`, or `.None` before any
call.

#### Examples

```hd
use std.time.s
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
stream.set_timeout(.Some(2s)).unwrap()
assert_equal(stream.timeout(), .Some(2s))
```

<h3 id="ScriptedListener.set_local_address"><code>pub fn set_local_address(&amp;mut self, host: string, port: u16) -&gt; void</code></h3>

Makes `local_address()` return `.Ok((host, port))`.

#### Examples

```hd
use std.net.{ScriptedListener, TcpListener}

listener := ScriptedListener::new([])
listener.set_local_address("127.0.0.1", 80)
assert_equal(listener.local_address(), .Ok(("127.0.0.1", 80)))
```

<h3 id="ScriptedListener.is_closed"><code>pub fn is_closed(&amp;self) -&gt; bool</code></h3>

Returns whether the socket has been closed.

#### Examples

```hd
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
assert(!stream.is_closed())
stream.close().unwrap()
assert(stream.is_closed())
```

<a id="ScriptedUdp"></a>
## `ScriptedUdp`

```hd
pub struct ScriptedUdp:
    # private fields omitted
```

A UDP socket for tests: it receives the datagrams you give it and records
what is sent.

Read what your code sent with [`ScriptedUdp.sent`]. Past the end of the script, [`UdpSocket.receive`]
fails, or returns the error you chose with [`ScriptedListener.failing`]; [`UdpSocket.send_to`] still
works.

### Examples

```hd
use std.net.{Datagram, ScriptedUdp, UdpSocket}

udp := ScriptedUdp::new([Datagram { bytes: [1], host: "10.0.0.2", port: 9 }])
assert_equal(udp.receive!(8).unwrap().bytes, [1])
udp.send_to!("10.0.0.3", 10, [2]).unwrap()
assert_equal(udp.sent()[0].port, 10)
```

`impl ScriptedUdp`

<h3 id="ScriptedUdp.new"><code>pub fn new(incoming: List[Datagram]) -&gt; *mut ScriptedUdp</code></h3>

Returns a socket that receives the datagrams of `incoming` in order.

#### Examples

```hd
use std.net.{Datagram, ScriptedUdp, UdpSocket}

udp := ScriptedUdp::new([Datagram { bytes: [5], host: "h", port: 1 }])
assert_equal(udp.receive!(8).unwrap().port, 1)
```

<h3 id="ScriptedUdp.failing"><code>pub fn failing(incoming: List[Datagram], error: NetError) -&gt; *mut ScriptedUdp</code></h3>

Returns a socket that receives `incoming`, then fails every [`UdpSocket.receive`]
with `error`.

[`UdpSocket.send_to`] still works. A test uses it to script a `receive!` that times
out.

#### Examples

```hd
use std.net.{NetError, ScriptedUdp, UdpSocket}

udp := ScriptedUdp::failing([], NetError.Timeout)
assert_equal(udp.receive!(8).is_err(), true)
```

<h3 id="ScriptedUdp.timeout"><code>pub fn timeout(&amp;self) -&gt; Duration?</code></h3>

Returns the timeout last set with `set_timeout`, or `.None` before any
call.

#### Examples

```hd
use std.time.s
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
stream.set_timeout(.Some(2s)).unwrap()
assert_equal(stream.timeout(), .Some(2s))
```

<h3 id="ScriptedUdp.set_local_address"><code>pub fn set_local_address(&amp;mut self, host: string, port: u16) -&gt; void</code></h3>

Makes `local_address()` return `.Ok((host, port))`.

#### Examples

```hd
use std.net.{ScriptedListener, TcpListener}

listener := ScriptedListener::new([])
listener.set_local_address("127.0.0.1", 80)
assert_equal(listener.local_address(), .Ok(("127.0.0.1", 80)))
```

<h3 id="ScriptedUdp.sent"><code>pub fn sent(&amp;self) -&gt; List[Datagram]</code></h3>

Returns every datagram sent, with its destination, in order.

#### Examples

```hd
use std.net.{ScriptedUdp, UdpSocket}

udp := ScriptedUdp::new([])
udp.send_to!("10.0.0.3", 10, [2]).unwrap()
assert_equal(udp.sent()[0].host, "10.0.0.3")
```

<h3 id="ScriptedUdp.is_closed"><code>pub fn is_closed(&amp;self) -&gt; bool</code></h3>

Returns whether the socket has been closed.

#### Examples

```hd
use std.net.{ScriptedStream, TcpStream}

stream := ScriptedStream::new([])
assert(!stream.is_closed())
stream.close().unwrap()
assert(stream.is_closed())
```

<a id="ScriptedNet"></a>
## `ScriptedNet`

```hd
pub struct ScriptedNet:
    # private fields omitted
```

The test [`Net`] provider: it answers from what you add, records each call,
and opens no socket.

Install it with `$.with(Net=net)`. Add answers per address (`host:port`):
[`ScriptedNet.add_host`] for lookups, [`ScriptedNet.add_connection`] or [`ScriptedNet.fail_connection`] for
[`connect!`], [`ScriptedNet.add_listener`] for [`listen!`] and [`ScriptedNet.add_udp`] for [`bind_udp!`]. Each
addition serves one call. Use [`ScriptedNet.received`] to check which addresses your code
used.

### Examples

```hd
use std.net.{Net, ScriptedNet, ScriptedStream, connect}

net := ScriptedNet::new()
net.add_connection("a.test:1", ScriptedStream::new([]))
$.with(Net=net):
    assert(connect!("a.test", 1).is_ok())
assert_equal(net.received(), ["a.test:1"])
```

`impl ScriptedNet`

<h3 id="ScriptedNet.new"><code>pub fn new() -&gt; *mut ScriptedNet</code></h3>

Returns a provider with nothing scripted.

#### Examples

```hd
use std.net.ScriptedNet

assert(ScriptedNet::new().received().is_empty())
```

<h3 id="ScriptedNet.add_host"><code>pub fn add_host(&amp;mut self, host: string, addresses: List[string]) -&gt; void</code></h3>

Answers every `lookup!(host)` with `addresses`.

#### Examples

```hd
use std.net.{Net, ScriptedNet, lookup}

net := ScriptedNet::new()
net.add_host("h.test", ["10.0.0.1"])
$.with(Net=net):
    assert_equal(lookup!("h.test"), .Ok(["10.0.0.1"]))
```

<h3 id="ScriptedNet.add_connection"><code>pub fn add_connection(&amp;mut self, address: string, stream: *mut ScriptedStream) -&gt; void</code></h3>

Queues `stream` for one [`connect!`] of `address`, written as `host:port`.

#### Examples

```hd
use std.net.{Net, ScriptedNet, ScriptedStream, connect}

net := ScriptedNet::new()
net.add_connection("a.test:80", ScriptedStream::new([]))
$.with(Net=net):
    assert(connect!("a.test", 80).is_ok())
```

<h3 id="ScriptedNet.fail_connection"><code>pub fn fail_connection(&amp;mut self, address: string, error: NetError) -&gt; void</code></h3>

Queues `error` for one [`connect!`] of `address`, written as `host:port`.

#### Examples

```hd
use std.net.{Net, NetError, ScriptedNet, connect}

net := ScriptedNet::new()
net.fail_connection("a.test:80", NetError.Timeout)
$.with(Net=net):
    assert(connect!("a.test", 80).is_err())
```

<h3 id="ScriptedNet.add_listener"><code>pub fn add_listener(&amp;mut self, address: string, listener: *mut ScriptedListener) -&gt; void</code></h3>

Queues `listener` for one [`listen!`] of `address`, written as
`host:port`.

#### Examples

```hd
use std.net.{Net, ScriptedListener, ScriptedNet, listen}

net := ScriptedNet::new()
net.add_listener("0.0.0.0:80", ScriptedListener::new([]))
$.with(Net=net):
    assert(listen!("0.0.0.0", 80).is_ok())
```

<h3 id="ScriptedNet.add_udp"><code>pub fn add_udp(&amp;mut self, address: string, socket: *mut ScriptedUdp) -&gt; void</code></h3>

Queues `socket` for one [`bind_udp!`] of `address`, written as
`host:port`.

#### Examples

```hd
use std.net.{Net, ScriptedNet, ScriptedUdp, bind_udp}

net := ScriptedNet::new()
net.add_udp("0.0.0.0:53", ScriptedUdp::new([]))
$.with(Net=net):
    assert(bind_udp!("0.0.0.0", 53).is_ok())
```

<h3 id="ScriptedNet.received"><code>pub fn received(&amp;self) -&gt; List[string]</code></h3>

Returns the address of every call, in order, failed ones included.

A lookup records the host alone.

#### Examples

```hd
use std.net.{Net, ScriptedNet, lookup}

net := ScriptedNet::new()
$.with(Net=net):
    _ := lookup!("h.test")
assert_equal(net.received(), ["h.test"])
```

<a id="NetError"></a>
## `NetError`

```hd
@error
pub enum NetError:
    @error("net access to ${address} is not granted")
    NotGranted(address: string)
    @error("invalid net address: ${address}")
    InvalidAddress(address: string)
    @error("net lookup of ${host} failed")
    Dns(host: string)
    @error("net connection to ${address} refused")
    Refused(address: string)
    @error("the net operation timed out")
    Timeout
    @error("the socket is closed")
    Closed
    @error("$message")
    Other(message: string)
```

Why a lookup or a socket call failed.

`NotGranted` means the program was not given access to that address. `Dns`
and `Refused` name the host or address, `Timeout` means a deadline passed,
and `Closed` means the socket was already closed. `Other` carries any other
reason as a message. A timeout from `std.task` converts into
`NetError.Timeout`, so a composed deadline needs no mapping.

### Examples

```hd
use std.net.{Net, NetError, ScriptedNet, connect}

fn reachable!(host: string) -> bool $ Net:
    match connect!(host, 80):
        .Err(.Refused(_)) => false
        .Err(_) => false
        .Ok(_) => true

net := ScriptedNet::new()
net.fail_connection("down.test:80", NetError.Refused("down.test:80"))
$.with(Net=net):
    assert(!reachable!("down.test"))
```

<a id="Net"></a>
## `Net`

```hd
pub trait Net:
    fn lookup!(&mut self, host: string) -> Result[List[string], NetError]
    fn connect!(&mut self, host: string, port: u16) -> Result[*mut dyn TcpStream, NetError]
    fn listen!(&mut self, host: string, port: u16) -> Result[*mut dyn TcpListener, NetError]
    fn bind_udp!(&mut self, host: string, port: u16) -> Result[*mut dyn UdpSocket, NetError]
```

The capability to look up names and open sockets.

A function that uses the network declares `$ Net`. Most code calls the free
functions [`lookup!`], [`connect!`], [`listen!`] and [`bind_udp!`].
Implement the trait only to provide a different network.

### Examples

```hd
use std.net.{Net, NetError, ScriptedNet, lookup}

fn first_address!(host: string) -> Result[string, NetError] $ Net:
    .Ok(lookup!(host)?[0].clone())

net := ScriptedNet::new()
net.add_host("example.test", ["192.0.2.1"])
$.with(Net=net):
    assert_equal(first_address!("example.test"), .Ok("192.0.2.1"))
```

<h3 id="Net.lookup"><code>fn lookup!(&amp;mut self, host: string) -&gt; Result[List[string], NetError]</code></h3>

<h3 id="Net.connect"><code>fn connect!(&amp;mut self, host: string, port: u16) -&gt; Result[*mut dyn TcpStream, NetError]</code></h3>

<h3 id="Net.listen"><code>fn listen!(&amp;mut self, host: string, port: u16) -&gt; Result[*mut dyn TcpListener, NetError]</code></h3>

<h3 id="Net.bind_udp"><code>fn bind_udp!(&amp;mut self, host: string, port: u16) -&gt; Result[*mut dyn UdpSocket, NetError]</code></h3>

<a id="TcpStream"></a>
## `TcpStream`

```hd
pub trait TcpStream < AsyncDisposable:
    fn read!(&mut self, max: usize) -> Result[List[u8], NetError]
    fn write!(&mut self, bytes: List[u8]) -> Result[void, NetError]
    fn set_timeout(&mut self, timeout: Duration?) -> Result[void, NetError]
    fn set_nodelay(&mut self, enabled: bool) -> Result[void, NetError]
    fn set_keepalive(&mut self, idle: Duration?) -> Result[void, NetError]
    fn close(&mut self) -> Result[void, NetError]
```

A TCP connection: read and write bytes in order.

`read!(max)` returns up to `max` bytes and an empty list at the end of the
stream. [`TcpStream.write`] sends bytes. `set_timeout` bounds each later call, with
`.None` for no limit. [`TcpStream.set_nodelay`] turns off the delay that merges small
writes, and [`TcpStream.set_keepalive`] sets how long a quiet connection idles before
probes. `close` ends the connection; a `using!` binding does it for you.

### Examples

```hd
use std.time.s
use std.net.{Net, NetError, ScriptedNet, ScriptedStream, TcpStream, connect}

fn first_chunk!() -> Result[usize, NetError] $ Net:
    using! stream = connect!("data.test", 1)?
    stream.set_timeout(.Some(5s))?
    .Ok(stream.read!(4)?.len())

net := ScriptedNet::new()
net.add_connection("data.test:1", ScriptedStream::new([[1, 2, 3, 4, 5, 6]]))
$.with(Net=net):
    assert_equal(first_chunk!(), .Ok(4))
```

<h3 id="TcpStream.read"><code>fn read!(&amp;mut self, max: usize) -&gt; Result[List[u8], NetError]</code></h3>

<h3 id="TcpStream.write"><code>fn write!(&amp;mut self, bytes: List[u8]) -&gt; Result[void, NetError]</code></h3>

<h3 id="TcpStream.set_timeout"><code>fn set_timeout(&amp;mut self, timeout: Duration?) -&gt; Result[void, NetError]</code></h3>

<h3 id="TcpStream.set_nodelay"><code>fn set_nodelay(&amp;mut self, enabled: bool) -&gt; Result[void, NetError]</code></h3>

<h3 id="TcpStream.set_keepalive"><code>fn set_keepalive(&amp;mut self, idle: Duration?) -&gt; Result[void, NetError]</code></h3>

<h3 id="TcpStream.close"><code>fn close(&amp;mut self) -&gt; Result[void, NetError]</code></h3>

<a id="TcpListener"></a>
## `TcpListener`

```hd
pub trait TcpListener < AsyncDisposable:
    fn accept!(&mut self) -> Result[*mut dyn TcpStream, NetError]
    fn set_timeout(&mut self, timeout: Duration?) -> Result[void, NetError]
    fn local_address(&self) -> Result[(string, u16), NetError]
    fn close(&mut self) -> Result[void, NetError]
```

A listening TCP socket.

[`TcpListener.accept`] waits for the next client and returns its stream. [`TcpStream.set_timeout`]
bounds each `accept!`, with `.None` for no limit. `local_address` returns
the host and port it listens on, and [`TcpStream.close`] stops listening.

### Examples

```hd
use std.net.{ScriptedListener, ScriptedStream, TcpListener}

listener := ScriptedListener::new([ScriptedStream::new([])])
listener.set_local_address("127.0.0.1", 8080)
assert_equal(listener.local_address(), .Ok(("127.0.0.1", 8080)))
```

<h3 id="TcpListener.accept"><code>fn accept!(&amp;mut self) -&gt; Result[*mut dyn TcpStream, NetError]</code></h3>

<h3 id="TcpListener.set_timeout"><code>fn set_timeout(&amp;mut self, timeout: Duration?) -&gt; Result[void, NetError]</code></h3>

<h3 id="TcpListener.local_address"><code>fn local_address(&amp;self) -&gt; Result[(string, u16), NetError]</code></h3>

<h3 id="TcpListener.close"><code>fn close(&amp;mut self) -&gt; Result[void, NetError]</code></h3>

<a id="UdpSocket"></a>
## `UdpSocket`

```hd
pub trait UdpSocket < AsyncDisposable:
    fn send_to!(&mut self, host: string, port: u16, bytes: List[u8]) -> Result[void, NetError]
    fn receive!(&mut self, max: usize) -> Result[Datagram, NetError]
    fn set_timeout(&mut self, timeout: Duration?) -> Result[void, NetError]
    fn local_address(&self) -> Result[(string, u16), NetError]
    fn close(&mut self) -> Result[void, NetError]
```

A UDP socket: send and receive datagrams.

[`UdpSocket.send_to`] sends bytes to a host and port. `receive!(max)` waits for the
next datagram, up to `max` bytes, and returns it with its sender.
`set_timeout` bounds each call, `local_address` gives the bound host and
port, and `close` releases the socket.

### Examples

```hd
use std.net.{Datagram, ScriptedUdp, UdpSocket}

udp := ScriptedUdp::new([Datagram { bytes: [7], host: "10.0.0.2", port: 9 }])
packet := udp.receive!(16).unwrap()
assert_equal(packet.host, "10.0.0.2")
```

<h3 id="UdpSocket.send_to"><code>fn send_to!(&amp;mut self, host: string, port: u16, bytes: List[u8]) -&gt; Result[void, NetError]</code></h3>

<h3 id="UdpSocket.receive"><code>fn receive!(&amp;mut self, max: usize) -&gt; Result[Datagram, NetError]</code></h3>

<h3 id="UdpSocket.set_timeout"><code>fn set_timeout(&amp;mut self, timeout: Duration?) -&gt; Result[void, NetError]</code></h3>

<h3 id="UdpSocket.local_address"><code>fn local_address(&amp;self) -&gt; Result[(string, u16), NetError]</code></h3>

<h3 id="UdpSocket.close"><code>fn close(&amp;mut self) -&gt; Result[void, NetError]</code></h3>

<a id="lookup"></a>
## `lookup`

```hd
pub fn lookup!(host: string) -> Result[List[string], NetError] $ Net
```

Resolves a host name to its addresses, as text.

Use it to check a name or to pick an address yourself. [`connect!`] resolves
names for you.

### Errors

Returns `.Dns(host)` when the name does not resolve, and `.NotGranted` when
the program may not look it up.

### Examples

```hd
use std.net.{Net, ScriptedNet, lookup}

net := ScriptedNet::new()
net.add_host("example.test", ["192.0.2.1", "192.0.2.2"])
$.with(Net=net):
    assert_equal(lookup!("example.test"), .Ok(["192.0.2.1", "192.0.2.2"]))
```

<a id="connect"></a>
## `connect`

```hd
pub fn connect!(host: string, port: u16) -> Result[*mut dyn TcpStream, NetError] $ Net
```

Opens a TCP connection to `host` and `port`.

Bind the stream with `using!` so it is closed when the block ends. Read with
[`TcpStream.read`], which returns up to the number of bytes you ask for and an empty
list at the end of the stream, and write with [`TcpStream.write`]. A read may return
fewer bytes than the other side sent, so loop until you have a whole
message.

### Errors

Returns `.Refused(address)` when nothing listens there, `.Dns(host)` for an
unknown name, `.Timeout` when the connection takes too long, and
`.NotGranted` when the program may not connect to that address.

### Examples

```hd
use std.net.{Net, NetError, ScriptedNet, ScriptedStream, connect}

fn greeting!() -> Result[string, NetError] $ Net:
    using! stream = connect!("chat.test", 4000)?
    bytes := stream.read!(1024)?
    .Ok(string::from_utf8(bytes).unwrap())

net := ScriptedNet::new()
net.add_connection("chat.test:4000", ScriptedStream::new(["welcome".to_utf8()]))
$.with(Net=net):
    assert_equal(greeting!(), .Ok("welcome"))
```

<a id="listen"></a>
## `listen`

```hd
pub fn listen!(host: string, port: u16) -> Result[*mut dyn TcpListener, NetError] $ Net
```

Starts listening for TCP connections on `host` and `port`.

Use it to write a server. Call [`TcpListener.accept`] on the listener for each client; it
returns a stream you read and write like one from [`connect!`]. Port 0 asks
the system for a free port, which `local_address` then reports.

### Errors

Returns an error when the address is in use or not granted.

### Examples

```hd
use std.net.{Net, NetError, ScriptedListener, ScriptedNet, ScriptedStream, TcpStream, listen}

fn serve_one!() -> Result[usize, NetError] $ Net:
    using! listener = listen!("0.0.0.0", 9000)?
    using! client = listener.accept!()?
    request := client.read!(1024)?
    client.write!("ok".to_utf8())?
    .Ok(request.len())

client := ScriptedStream::new(["hello".to_utf8()])
net := ScriptedNet::new()
net.add_listener("0.0.0.0:9000", ScriptedListener::new([client]))
$.with(Net=net):
    assert_equal(serve_one!(), .Ok(5))
assert_equal(client.written(), "ok".to_utf8())
```

<a id="bind_udp"></a>
## `bind_udp`

```hd
pub fn bind_udp!(host: string, port: u16) -> Result[*mut dyn UdpSocket, NetError] $ Net
```

Opens a UDP socket bound to `host` and `port`.

Use it for datagrams, which are small separate messages with no connection
and no delivery guarantee. Send with [`UdpSocket.send_to`] and receive with [`UdpSocket.receive`],
which tells you who sent each one.

### Errors

Returns an error when the address is in use or not granted.

### Examples

```hd
use std.net.{Datagram, Net, NetError, ScriptedNet, ScriptedUdp, bind_udp}

fn echo_once!() -> Result[void, NetError] $ Net:
    using! socket = bind_udp!("0.0.0.0", 5000)?
    packet := socket.receive!(512)?
    socket.send_to!(packet.host, packet.port, packet.bytes)?
    .Ok(())

udp := ScriptedUdp::new([Datagram { bytes: [1, 2], host: "10.0.0.2", port: 6000 }])
net := ScriptedNet::new()
net.add_udp("0.0.0.0:5000", udp)
$.with(Net=net):
    echo_once!().unwrap()
sent := udp.sent()
assert_equal(&sent[0].bytes, &[1, 2])
assert_equal(sent[0].port, 6000)
```

Reference: [std.net](https://herringtondarkholme.github.io/hd-lang/std/net.html)
