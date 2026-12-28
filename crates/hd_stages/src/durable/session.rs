//! The REPL session journal bridge over the `durable` stage
//! (`selfhost/src/durable/session.hd`, jobs 19–30).

use std::sync::{Arc, Mutex};

use hd_base::wire::{Reader, Writer};
use hd_run::journal::{End, SharedStage, Stage, Value};

use crate::Front;
use crate::host_abi::answer;

const SESSION_DECODE: u8 = 30;

struct SessionStage(Box<dyn Front>);

fn no_machine(_: &[u8]) -> Vec<u8> {
    [&[1u8][..], b"a session journal job uses no host machine"].concat()
}

impl Stage for SessionStage {
    fn ask(&mut self, job: Vec<u8>) -> Result<Vec<u8>, String> {
        answer(&mut *self.0, job, &mut no_machine)
    }
}

/// Wraps `stage` (an instance of `Program::Durable`) as a REPL session journal
/// [`SharedStage`].
#[must_use]
pub fn backend(stage: Box<dyn Front>) -> SharedStage {
    Arc::new(Mutex::new(SessionStage(stage)))
}

/// A decoded request, for host tests (`decode`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Args(Vec<u8>),
    Digest { len: u64, digest: u64 },
}

impl Request {
    #[must_use]
    pub fn of(args: &[u8]) -> Request {
        if args.len() <= 8 {
            Request::Args(args.to_vec())
        } else {
            Request::Digest {
                len: args.len() as u64,
                digest: hd_run::journal::request_digest(args),
            }
        }
    }
}

/// One decoded REPL journal event, for host tests (`decode`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Header {
        format: u64,
        execution: u128,
    },
    Input {
        number: u32,
        source: u128,
        module: u128,
    },
    Call {
        module: String,
        name: String,
        request: Request,
        value: Value,
        result: Option<Vec<u8>>,
    },
    Finish {
        handle: u32,
        value: Value,
        result: Option<Vec<u8>>,
    },
    Wake {
        poll: u64,
        handles: Vec<u32>,
    },
    Block {
        handles: Vec<u32>,
    },
    Abort {
        handle: u32,
    },
    Cancel {
        poll: u64,
    },
    End(End),
}

/// Decodes a REPL journal's bytes through the `durable` stage, returning the
/// valid prefix byte count and each row's `(framed_len, Event)`, for tests.
pub fn decode(stage: &mut dyn Front, bytes: &[u8]) -> Result<(usize, Vec<(u32, Event)>), String> {
    let mut w = Writer {
        bytes: vec![SESSION_DECODE],
    };
    w.bytes.extend_from_slice(bytes);
    let reply = answer(stage, w.bytes, &mut no_machine)?;
    let mut r = Reader::new(&reply);
    let out = if r.u8() == 1 {
        let valid = usize::try_from(r.u64()).unwrap_or(usize::MAX);
        let count = r.count();
        let mut events = Vec::with_capacity(count);
        let read_reply = |r: &mut Reader<'_>| {
            let value = match r.u8() {
                0 => Value::Void,
                1 => Value::Int(r.u64().cast_signed()),
                2 => Value::F64(r.u64()),
                _ => Value::Pair(r.u32().cast_signed(), r.u32().cast_signed()),
            };
            let result = (r.u8() == 1).then(|| r.blob().to_vec());
            (value, result)
        };
        let read_handles = |r: &mut Reader<'_>| (0..r.count()).map(|_| r.u32()).collect();
        for _ in 0..count {
            let framed_len = r.u32();
            let event = match r.u8() {
                0 => Event::Header {
                    format: r.u64(),
                    execution: r.hash().0,
                },
                1 => Event::Input {
                    number: r.u32(),
                    source: r.hash().0,
                    module: r.hash().0,
                },
                2 => {
                    let module = r.str().to_owned();
                    let name = r.str().to_owned();
                    let request = if r.u8() == 0 {
                        Request::Args(r.blob().to_vec())
                    } else {
                        Request::Digest {
                            len: r.u64(),
                            digest: r.u64(),
                        }
                    };
                    let (value, result) = read_reply(&mut r);
                    Event::Call {
                        module,
                        name,
                        request,
                        value,
                        result,
                    }
                }
                3 => {
                    let handle = r.u32();
                    let (value, result) = read_reply(&mut r);
                    Event::Finish {
                        handle,
                        value,
                        result,
                    }
                }
                4 => Event::Wake {
                    poll: r.u64(),
                    handles: read_handles(&mut r),
                },
                5 => Event::Block {
                    handles: read_handles(&mut r),
                },
                6 => Event::Abort { handle: r.u32() },
                7 => Event::Cancel { poll: r.u64() },
                _ => Event::End(match r.u8() {
                    0 => End::Exit(r.u8()),
                    1 => End::Trapped,
                    2 => End::Stopped,
                    3 => End::Cancelled,
                    _ => End::Failed,
                }),
            };
            events.push((framed_len, event));
        }
        Ok((valid, events))
    } else {
        Err(r.str().to_owned())
    };
    if r.ok() && r.at_end() {
        out
    } else {
        Err("the `durable` stage: its session answer does not read".to_owned())
    }
}
