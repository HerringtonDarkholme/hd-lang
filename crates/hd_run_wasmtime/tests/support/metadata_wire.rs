//! Full typed Entry expectations, with explicit handling of observation time.
use hd_run_wasmtime::internals::{
    abi,
    codec::{self, Dec, Wire},
};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

fn timestamp(time: std::io::Result<SystemTime>) -> Option<abi::Timestamp> {
    let time = time.ok()?;
    let nanos = match time.duration_since(UNIX_EPOCH) {
        Ok(delta) => i128::try_from(delta.as_nanos()).ok()?,
        Err(error) => -i128::try_from(error.duration().as_nanos()).ok()?,
    };
    parts(nanos / 1_000_000 * 1_000_000)
}

fn parts(total: i128) -> Option<abi::Timestamp> {
    Some(abi::Timestamp {
        seconds: i64::try_from(total.div_euclid(1_000_000_000)).ok()?,
        nanos: u32::try_from(total.rem_euclid(1_000_000_000)).ok()?,
    })
}
fn key(stamp: &abi::Timestamp) -> (i64, u32) {
    (stamp.seconds, stamp.nanos)
}

pub fn entry(physical: &Path, reported: &str) -> std::io::Result<abi::Entry> {
    let st = fs::symlink_metadata(physical)?;
    let file_type = st.file_type();
    let kind = if st.is_file() {
        abi::EntryKind::File
    } else if st.is_dir() {
        abi::EntryKind::Directory
    } else if file_type.is_symlink() {
        abi::EntryKind::Symlink
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileTypeExt;
            if file_type.is_fifo() {
                abi::EntryKind::Fifo
            } else if file_type.is_socket() {
                abi::EntryKind::Socket
            } else if file_type.is_block_device() {
                abi::EntryKind::BlockDevice
            } else if file_type.is_char_device() {
                abi::EntryKind::CharDevice
            } else {
                abi::EntryKind::Other
            }
        }
        #[cfg(not(unix))]
        {
            abi::EntryKind::Other
        }
    };
    #[cfg(unix)]
    let (mode, changed) = {
        use std::os::unix::fs::MetadataExt;
        let nanos = i128::from(st.ctime()) * 1_000_000_000 + i128::from(st.ctime_nsec());
        (st.mode() & 0o7777, parts(nanos / 1_000_000 * 1_000_000))
    };
    #[cfg(not(unix))]
    let (mode, changed) = (
        (if st.permissions().readonly() {
            0o444
        } else {
            0o666
        }) | if st.is_dir() { 0o111 } else { 0 },
        None,
    );
    Ok(abi::Entry {
        path: abi::Path(reported.to_owned()),
        kind,
        size: if st.is_dir() { 0 } else { st.len() },
        modified: timestamp(st.modified()),
        mode: Some(mode),
        name: Path::new(reported)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        changed,
        file_id: super::identity::file_id(physical)?
            .map(|(volume, index)| abi::FileId { volume, index }),
        accessed: timestamp(st.accessed()),
        created: timestamp(st.created()),
        readonly: st.permissions().readonly(),
    })
}

fn decode(bytes: &[u8]) -> Option<Result<Vec<abi::Entry>, abi::FsError>> {
    let mut decoder = Dec::new(bytes);
    let value = Result::<Vec<abi::Entry>, abi::FsError>::dec(&mut decoder).ok()?;
    (decoder.rest() == 0).then_some(value)
}

fn unhex(line: &[u8]) -> Option<Vec<u8>> {
    if !line.len().is_multiple_of(2) {
        return None;
    }
    line.as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

fn normalize(actual: &[u8], expected: &[u8], latest: (i64, u32)) -> Option<Vec<u8>> {
    // Option<Entry> and List<Entry> share the 0/1 prefix for stat's None/Some;
    // list_dir uses the same list encoding with an arbitrary element count.
    let expected = decode(expected)?;
    let mut actual = decode(actual)?;
    if let (Ok(entries), Ok(baselines)) = (&mut actual, &expected) {
        if entries.len() != baselines.len() {
            return None;
        }
        for (entry, baseline) in entries.iter_mut().zip(baselines) {
            match (&entry.accessed, &baseline.accessed) {
                (Some(value), Some(before))
                    if key(before) <= key(value) && key(value) <= latest =>
                {
                    entry.accessed = Some(before.clone());
                }
                (None, None) => {}
                _ => return None,
            }
            // Birth-time availability is provider-specific. Compare every
            // reported value with the OS reference when that reference exists.
            if let Some(value) = &entry.created {
                if key(value) > latest {
                    return None;
                }
                if let Some(before) = &baseline.created
                    && value != before
                {
                    return None;
                }
            }
            entry.created = None;
        }
    }
    Some(codec::encode(&actual).into_bytes())
}

// cost: O(total reply bytes), one pass over the ordered metadata slots and
// their fields. No filesystem re-walk and no scan per reply. Only accessed
// observation time and birth-time availability vary; all other bytes stay exact.
pub fn valid_replies(slots: &[usize], expected: &[Vec<u8>]) -> bool {
    slots.iter().all(|&index| {
        expected
            .get(index)
            .is_some_and(|bytes| decode(bytes).is_some())
    })
}

pub fn mask(stderr: &[u8], slots: &[usize], expected: &[Vec<u8>]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let latest =
        timestamp(Ok(SystemTime::now())).map_or((i64::MAX, 999_999_999), |time| key(&time));
    let mut out = Vec::with_capacity(stderr.len());
    let mut selected = slots.iter().copied().peekable();
    for (index, line) in stderr.split_inclusive(|byte| *byte == b'\n').enumerate() {
        if selected.peek() != Some(&index) {
            out.extend_from_slice(line);
            continue;
        }
        selected.next();
        let plain = line.strip_suffix(b"\n").unwrap_or(line);
        let encoded = unhex(plain).and_then(|bytes| normalize(&bytes, &expected[index], latest));
        let Some(encoded) = encoded else {
            // A malformed or out-of-range observation must not match valid
            // expected wire bytes, even when both engines make the same error.
            out.extend_from_slice(b"<invalid metadata reply>\n");
            continue;
        };
        for byte in encoded {
            out.push(HEX[usize::from(byte >> 4)]);
            out.push(HEX[usize::from(byte & 15)]);
        }
        out.push(b'\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> abi::Entry {
        abi::Entry {
            path: abi::Path("file".into()),
            kind: abi::EntryKind::File,
            size: 3,
            modified: None,
            mode: Some(0o644),
            name: "file".into(),
            changed: None,
            file_id: None,
            accessed: Some(abi::Timestamp {
                seconds: 0,
                nanos: 100_000_000,
            }),
            created: Some(abi::Timestamp {
                seconds: 0,
                nanos: 50_000_000,
            }),
            readonly: false,
        }
    }
    fn reply(entry: abi::Entry) -> Vec<u8> {
        codec::encode(&Ok::<_, abi::FsError>(vec![entry])).into_bytes()
    }

    #[test]
    fn metadata_observation_accepts_read_time_and_optional_birth_time() {
        let baseline = sample();
        let expected = reply(baseline.clone());
        let mut observed = baseline;
        observed.accessed = Some(abi::Timestamp {
            seconds: 0,
            nanos: 150_000_000,
        });
        observed.created = None;
        assert_eq!(
            normalize(&reply(observed), &expected, (0, 200_000_000)),
            normalize(&expected, &expected, (0, 200_000_000))
        );
    }

    #[test]
    fn metadata_observation_rejects_invalid_wire_and_timestamps() {
        let baseline = sample();
        let expected = reply(baseline.clone());
        assert!(normalize(&[0, 1], &expected, (0, 200_000_000)).is_none());
        assert!(!valid_replies(&[0], &[vec![0, 1]]));
        for accessed in [99, 201] {
            let mut observed = baseline.clone();
            observed.accessed = Some(abi::Timestamp {
                seconds: 0,
                nanos: accessed * 1_000_000,
            });
            assert!(normalize(&reply(observed), &expected, (0, 200_000_000)).is_none());
        }
        let mut observed = baseline;
        observed.created = Some(abi::Timestamp {
            seconds: 0,
            nanos: 51_000_000,
        });
        assert!(normalize(&reply(observed), &expected, (0, 200_000_000)).is_none());
    }

    #[test]
    fn metadata_observation_preserves_other_fields_exactly() {
        let baseline = sample();
        let expected = reply(baseline.clone());
        let mut observed = baseline;
        observed.readonly = true;
        assert_ne!(
            normalize(&reply(observed), &expected, (0, 200_000_000)),
            normalize(&expected, &expected, (0, 200_000_000))
        );
    }
}
