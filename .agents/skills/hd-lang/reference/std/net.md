# Module `std.net`

Networking: the host capability `Net`, socket traits, and scripted test providers.

<a id="NetError"></a>
## `NetError`

```hd
pub enum NetError:
    NotGranted(address: string)
    InvalidAddress(address: string)
    Dns(host: string)
    Refused(address: string)
    Timeout
    Closed
    Other(message: string)
```

Every failure of a lookup or a socket, as one error enum.
See [std-net.error.decl](spec/std/net.md#net-errors).

<a id="Net"></a>
## `Net`

```hd
pub trait Net:
    fn lookup!(&mut self, host: string) -> Result[List[string], NetError]
    fn connect!(&mut self, host: string, port: u16) -> Result[*mut dyn TcpStream, NetError]
    fn listen!(&mut self, host: string, port: u16) -> Result[*mut dyn TcpListener, NetError]
    fn bind_udp!(&mut self, host: string, port: u16) -> Result[*mut dyn UdpSocket, NetError]
```

The host capability trait: DNS lookup, TCP, and UDP.
See [std-net.trait.decl-composed](spec/std/net.md#r-std-net.trait.decl-composed).

<a id="lookup"></a>
## `lookup`

```hd
pub fn lookup!(host: string) -> Result[List[string], NetError] $ Net
```

Resolves `host` through the covering `Net` provider.
See [std-net.helper.lookup.decl](spec/std/net.md#r-std-net.helper.lookup.decl).

<a id="connect"></a>
## `connect`

```hd
pub fn connect!(host: string, port: u16) -> Result[*mut dyn TcpStream, NetError] $ Net
```

Connects through the covering `Net` provider.
See [std-net.helper.connect.decl](spec/std/net.md#r-std-net.helper.connect.decl).

<a id="listen"></a>
## `listen`

```hd
pub fn listen!(host: string, port: u16) -> Result[*mut dyn TcpListener, NetError] $ Net
```

Listens through the covering `Net` provider.
See [std-net.helper.listen.decl](spec/std/net.md#r-std-net.helper.listen.decl).

<a id="bind_udp"></a>
## `bind_udp`

```hd
pub fn bind_udp!(host: string, port: u16) -> Result[*mut dyn UdpSocket, NetError] $ Net
```

Binds a UDP socket through the covering `Net` provider.
See [std-net.helper.bind-udp.decl](spec/std/net.md#r-std-net.helper.bind-udp.decl).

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

A TCP stream: a closable handle that a `using!` binding disposes.
See [std-net.handles.decl-borrowed-address](spec/std/net.md#r-std-net.handles.decl-borrowed-address).

<a id="TcpListener"></a>
## `TcpListener`

```hd
pub trait TcpListener < AsyncDisposable:
    fn accept!(&mut self) -> Result[*mut dyn TcpStream, NetError]
    fn set_timeout(&mut self, timeout: Duration?) -> Result[void, NetError]
    fn local_address(&self) -> Result[(string, u16), NetError]
    fn close(&mut self) -> Result[void, NetError]
```

A TCP listener: a closable handle that a `using!` binding disposes.
See [std-net.handles.decl-borrowed-address](spec/std/net.md#r-std-net.handles.decl-borrowed-address).

<a id="Datagram"></a>
## `Datagram`

```hd
pub struct Datagram:
    pub bytes: List[u8]
    pub host: string
    pub port: u16
```

One UDP datagram with its sender.
See [std-net.handles.decl-borrowed-address](spec/std/net.md#r-std-net.handles.decl-borrowed-address).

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

A UDP socket: a closable handle that a `using!` binding disposes.
See [std-net.handles.decl-borrowed-address](spec/std/net.md#r-std-net.handles.decl-borrowed-address).

<a id="ScriptedStream"></a>
## `ScriptedStream`

```hd
pub struct ScriptedStream:
    # private fields omitted
```

A scripted TCP stream: it returns its chunks in order and records what is written.
See [std-net.scripted.decl](spec/std/net.md#r-std-net.scripted.decl).

`impl ScriptedStream`

<h3 id="ScriptedStream.new"><code>pub fn new(reads: List[List[u8]]) -&gt; *mut ScriptedStream</code></h3>

Returns a stream that returns the chunks of `reads` in order, one per `read!`.
See [std-net.scripted.new-ref](spec/std/net.md#r-std-net.scripted.new-ref).

<h3 id="ScriptedStream.failing"><code>pub fn failing(reads: List[List[u8]], error: NetError) -&gt; *mut ScriptedStream</code></h3>

Returns a stream that returns the chunks of `reads`, then fails every `read!` and `write!` with `error`.
See [std-net.scripted.failing](spec/std/net.md#r-std-net.scripted.failing).

<h3 id="ScriptedStream.written"><code>pub fn written(&amp;self) -&gt; List[u8]</code></h3>

Every byte written to the stream, in order.
See [std-net.scripted.write](spec/std/net.md#r-std-net.scripted.write).

<h3 id="ScriptedStream.timeout"><code>pub fn timeout(&amp;self) -&gt; Duration?</code></h3>

The timeout that `set_timeout` stored last, or `.None` before any call.
See [std-net.scripted.timeout](spec/std/net.md#r-std-net.scripted.timeout).

<h3 id="ScriptedStream.nodelay"><code>pub fn nodelay(&amp;self) -&gt; bool</code></h3>

Whether `set_nodelay` last turned nodelay on; `false` before any call.
See [std-net.scripted.options](spec/std/net.md#r-std-net.scripted.options).

<h3 id="ScriptedStream.keepalive"><code>pub fn keepalive(&amp;self) -&gt; Duration?</code></h3>

The idle time `set_keepalive` stored last, or `.None` before any call or after `.None`.
See [std-net.scripted.options](spec/std/net.md#r-std-net.scripted.options).

<h3 id="ScriptedStream.is_closed"><code>pub fn is_closed(&amp;self) -&gt; bool</code></h3>

Whether the stream is closed.
See [std-net.scripted.closed-error](spec/std/net.md#r-std-net.scripted.closed-error).

<a id="ScriptedListener"></a>
## `ScriptedListener`

```hd
pub struct ScriptedListener:
    # private fields omitted
```

A scripted TCP listener: it accepts its streams in order.
See [std-net.scripted.decl](spec/std/net.md#r-std-net.scripted.decl).

`impl ScriptedListener`

<h3 id="ScriptedListener.new"><code>pub fn new(connections: List[*mut ScriptedStream]) -&gt; *mut ScriptedListener</code></h3>

Returns a listener that accepts the streams of `connections` in order.
See [std-net.scripted.new-ref](spec/std/net.md#r-std-net.scripted.new-ref).

<h3 id="ScriptedListener.failing"><code>pub fn failing(
    connections: List[*mut ScriptedStream],
    error: NetError,
) -&gt; *mut ScriptedListener</code></h3>

Returns a listener that accepts the streams of `connections`, then fails every `accept!` with `error`.
A test scripts an `accept!` that times out with `NetError.Timeout`.

<h3 id="ScriptedListener.timeout"><code>pub fn timeout(&amp;self) -&gt; Duration?</code></h3>

The timeout that `set_timeout` stored last, or `.None` before any call.
See [std-net.scripted.timeout](spec/std/net.md#r-std-net.scripted.timeout).

<h3 id="ScriptedListener.set_local_address"><code>pub fn set_local_address(&amp;mut self, host: string, port: u16) -&gt; void</code></h3>

Makes `local_address()` return `.Ok((host, port))`.
See [std-net.scripted.local-address](spec/std/net.md#r-std-net.scripted.local-address).

<h3 id="ScriptedListener.is_closed"><code>pub fn is_closed(&amp;self) -&gt; bool</code></h3>

Whether the listener is closed.
See [std-net.scripted.closed-error](spec/std/net.md#r-std-net.scripted.closed-error).

<a id="ScriptedUdp"></a>
## `ScriptedUdp`

```hd
pub struct ScriptedUdp:
    # private fields omitted
```

A scripted UDP socket: it receives its datagrams in order and records what is sent.
See [std-net.scripted.decl](spec/std/net.md#r-std-net.scripted.decl).

`impl ScriptedUdp`

<h3 id="ScriptedUdp.new"><code>pub fn new(incoming: List[Datagram]) -&gt; *mut ScriptedUdp</code></h3>

Returns a socket that receives the datagrams of `incoming` in order.
See [std-net.scripted.new-ref](spec/std/net.md#r-std-net.scripted.new-ref).

<h3 id="ScriptedUdp.failing"><code>pub fn failing(incoming: List[Datagram], error: NetError) -&gt; *mut ScriptedUdp</code></h3>

Returns a socket that receives the datagrams of `incoming`, then fails every `receive!` with `error`; `send_to!` still works.
A test scripts a `receive!` that times out with `NetError.Timeout`.

<h3 id="ScriptedUdp.timeout"><code>pub fn timeout(&amp;self) -&gt; Duration?</code></h3>

The timeout that `set_timeout` stored last, or `.None` before any call.
See [std-net.scripted.timeout](spec/std/net.md#r-std-net.scripted.timeout).

<h3 id="ScriptedUdp.set_local_address"><code>pub fn set_local_address(&amp;mut self, host: string, port: u16) -&gt; void</code></h3>

Makes `local_address()` return `.Ok((host, port))`.
See [std-net.scripted.local-address](spec/std/net.md#r-std-net.scripted.local-address).

<h3 id="ScriptedUdp.sent"><code>pub fn sent(&amp;self) -&gt; List[Datagram]</code></h3>

Every datagram sent, with its destination, in order.
See [std-net.scripted.udp](spec/std/net.md#r-std-net.scripted.udp).

<h3 id="ScriptedUdp.is_closed"><code>pub fn is_closed(&amp;self) -&gt; bool</code></h3>

Whether the socket is closed.
See [std-net.scripted.closed-error](spec/std/net.md#r-std-net.scripted.closed-error).

<a id="ScriptedNet"></a>
## `ScriptedNet`

```hd
pub struct ScriptedNet:
    # private fields omitted
```

The deterministic `Net` provider: it answers from what the test added, records every call, and opens no socket.
See [std-net.scripted.decl](spec/std/net.md#r-std-net.scripted.decl).

`impl ScriptedNet`

<h3 id="ScriptedNet.new"><code>pub fn new() -&gt; *mut ScriptedNet</code></h3>

Returns a provider with nothing scripted.
See [std-net.scripted.new-ref](spec/std/net.md#r-std-net.scripted.new-ref).

<h3 id="ScriptedNet.add_host"><code>pub fn add_host(&amp;mut self, host: string, addresses: List[string]) -&gt; void</code></h3>

Answers each `lookup!(host)` with `addresses`.
See [std-net.scripted.setup-ref](spec/std/net.md#r-std-net.scripted.setup-ref).

<h3 id="ScriptedNet.add_connection"><code>pub fn add_connection(&amp;mut self, address: string, stream: *mut ScriptedStream) -&gt; void</code></h3>

Queues `stream` for one `connect!` of `address` (`host:port`).
See [std-net.scripted.setup-ref](spec/std/net.md#r-std-net.scripted.setup-ref).

<h3 id="ScriptedNet.fail_connection"><code>pub fn fail_connection(&amp;mut self, address: string, error: NetError) -&gt; void</code></h3>

Queues `error` for one `connect!` of `address` (`host:port`).
See [std-net.scripted.setup-ref](spec/std/net.md#r-std-net.scripted.setup-ref).

<h3 id="ScriptedNet.add_listener"><code>pub fn add_listener(&amp;mut self, address: string, listener: *mut ScriptedListener) -&gt; void</code></h3>

Queues `listener` for one `listen!` of `address` (`host:port`).
See [std-net.scripted.setup-ref](spec/std/net.md#r-std-net.scripted.setup-ref).

<h3 id="ScriptedNet.add_udp"><code>pub fn add_udp(&amp;mut self, address: string, socket: *mut ScriptedUdp) -&gt; void</code></h3>

Queues `socket` for one `bind_udp!` of `address` (`host:port`).
See [std-net.scripted.setup-ref](spec/std/net.md#r-std-net.scripted.setup-ref).

<h3 id="ScriptedNet.received"><code>pub fn received(&amp;self) -&gt; List[string]</code></h3>

The address of every call, in order, the failed ones included; a lookup records the host alone.
See [std-net.scripted.received-connect](spec/std/net.md#r-std-net.scripted.received-connect).

Reference: [std.net](spec/std/net.md)
