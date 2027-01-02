//! The names that a native program looks up itself (`lib/std/rt/names.hd`). The
//! system's `getaddrinfo` waits with its thread, for seconds at worst, and the
//! modules that it loads may use more stack than a program's thread keeps free for
//! C. So it runs on a thread of the host's, which writes the addresses to a pipe of
//! the program's: a lookup that the program has given up leaves no trace, as the
//! write then fails.
//!
//! Prior art: libuv's thread pool, and the thread that Go's `net` gives each call of
//! cgo's resolver.
//!
//! cost: a thread for each lookup that runs at the same time as others, 512 at most
//! (Tokio's bound); one that had nothing to do for ten seconds ends.

use std::collections::VecDeque;
use std::io::{self, Write as _};
use std::net::{SocketAddr, ToSocketAddrs as _};
use std::os::fd::{FromRawFd as _, OwnedFd};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// A name, and the end of a pipe that its addresses go to.
type Job = (String, std::fs::File);

#[derive(Default)]
struct Pool {
    jobs: VecDeque<Job>,
    threads: usize,
    /// How many threads wait for a job. Each job that waits has one of them coming.
    idle: usize,
}

static POOL: Mutex<Pool> = Mutex::new(Pool {
    jobs: VecDeque::new(),
    threads: 0,
    idle: 0,
});
static MORE: Condvar = Condvar::new();

const MOST: usize = 512;
const IDLE: Duration = Duration::from_secs(10);

fn pool() -> MutexGuard<'static, Pool> {
    POOL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks `name` up beside the program, and writes each address to the open file
/// `to`, which is the host's from now on, then closes it. A name with no address,
/// and a system with no thread left, give none.
#[allow(unsafe_code)]
pub(super) fn look_up(name: String, to: i32) {
    if to < 0 {
        return;
    }
    // SAFETY: only `std.rt.names` calls this, with an end of a pipe that it has made
    // for this call, and it uses that end no more.
    let to = unsafe { OwnedFd::from_raw_fd(to) };
    let mut pool = pool();
    pool.jobs.push_back((name, to.into()));
    if pool.idle >= pool.jobs.len() {
        MORE.notify_one();
        return;
    }
    if pool.threads == MOST {
        return;
    }
    pool.threads += 1;
    let started = std::thread::Builder::new().name("hd-names".into());
    // cost: at most `MOST` threads, for the names that wait.
    if started.spawn(work).is_err() {
        pool.threads -= 1;
        if pool.threads == 0 {
            pool.jobs.clear();
        }
    }
}

fn work() {
    let mut pool = pool();
    loop {
        if let Some((name, mut to)) = pool.jobs.pop_front() {
            drop(pool);
            let asked = || Ok((name.as_str(), 0).to_socket_addrs()?.collect());
            let found = of_configured_families(asked, configured_families);
            // It fails only where the program reads no more.
            let _ = to.write_all(&records(&found.unwrap_or_default()));
            drop(to);
            pool = self::pool();
            continue;
        }
        pool.idle += 1;
        let (next, late) = MORE
            .wait_timeout(pool, IDLE)
            .unwrap_or_else(PoisonError::into_inner);
        pool = next;
        pool.idle -= 1;
        if late.timed_out() && pool.jobs.is_empty() {
            pool.threads -= 1;
            return;
        }
    }
}

/// What `lookup` gives, without the addresses of a family that this machine has no
/// route for; `configured` says so of IPv4 and IPv6.
pub fn of_configured_families(
    lookup: impl FnOnce() -> io::Result<Vec<SocketAddr>>,
    configured: impl FnOnce() -> (bool, bool),
) -> io::Result<Vec<SocketAddr>> {
    let addresses = lookup()?;
    let (ipv4, ipv6) = configured();
    let keep = |address: &SocketAddr| if address.is_ipv4() { ipv4 } else { ipv6 };
    // A route probe may miss an otherwise usable family. Preserve the
    // original candidates when filtering would leave no way to connect.
    if addresses.iter().any(keep) {
        Ok(addresses.into_iter().filter(keep).collect())
    } else {
        Ok(addresses)
    }
}

/// Approximate `AI_ADDRCONFIG` using safe route selection, once per lookup.
/// Connecting a UDP socket chooses a local address without sending a packet.
fn configured_families() -> (bool, bool) {
    fn configured(bind: &str, destination: &str) -> bool {
        std::net::UdpSocket::bind(bind)
            .and_then(|socket| {
                socket.connect(destination)?;
                socket.local_addr()
            })
            .is_ok_and(|address| !address.ip().is_unspecified() && !address.ip().is_loopback())
    }
    (
        configured("0.0.0.0:0", "192.0.2.1:9"),
        configured("[::]:0", "[2001:db8::1]:9"),
    )
}

/// Each address as the 24 bytes that `std.rt.names` reads: its halves, IPv4's in the
/// last 32 bits, the number of its network, and whether it is IPv6's.
fn records(found: &[SocketAddr]) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 * found.len());
    for address in found {
        let (bits, scope, v6) = match address {
            SocketAddr::V4(v4) => (u128::from(v4.ip().to_bits()), 0, 0),
            SocketAddr::V6(v6) => (v6.ip().to_bits(), v6.scope_id(), 1u32),
        };
        let (high, low) = (bits >> 64, bits & u128::from(u64::MAX));
        for half in [high, low] {
            // ruled out: a half of the address is 64 bits.
            out.extend_from_slice(&u64::try_from(half).unwrap_or(0).to_ne_bytes());
        }
        out.extend_from_slice(&scope.to_ne_bytes());
        out.extend_from_slice(&v6.to_ne_bytes());
    }
    out
}
