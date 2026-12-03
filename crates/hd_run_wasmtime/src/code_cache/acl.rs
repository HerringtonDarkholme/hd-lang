//! The Windows rule for a private entry and its directory (#2569), over
//! SID and ACL bytes so every platform tests it (`windows.rs` does the
//! Win32 calls): the running user owns it, and no ACE lets another
//! trustee do more than read it. A deny ACE only takes rights away; any
//! other ACE type, or a malformed ACL, refuses.

/// `ACCESS_ALLOWED_ACE_TYPE`.
const ALLOWED: u8 = 0;
/// `ACCESS_DENIED_ACE_TYPE`.
const DENIED: u8 = 1;
/// `OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE`: a directory's ACE that the
/// files and directories made in it inherit.
const INHERIT: u8 = 0x3;
/// `FILE_ALL_ACCESS`.
const FULL: u32 = 0x001F_01FF;
/// What another trustee may hold: `FILE_GENERIC_READ`,
/// `FILE_GENERIC_EXECUTE`, `GENERIC_READ` and `GENERIC_EXECUTE`. Every
/// other right writes, appends, deletes, or changes the ACL or owner.
const READ: u32 = 0x0012_00A9 | 0xA000_0000;

/// The DACL of a new private entry, or of its directory when `inherit`:
/// one ACE granting `user` full control. `None` for a SID too long for
/// an ACL.
#[must_use]
pub fn dacl(user: &[u8], inherit: bool) -> Option<Vec<u8>> {
    let ace = u16::try_from(8 + user.len()).ok()?;
    let size = ace.checked_add(8)?;
    let flags = if inherit { INHERIT } else { 0 };
    let mut acl = Vec::with_capacity(usize::from(size));
    // The header: `ACL_REVISION`, its size, one ACE.
    acl.extend_from_slice(&[2, 0]);
    acl.extend_from_slice(&size.to_le_bytes());
    acl.extend_from_slice(&[1, 0, 0, 0]);
    acl.extend_from_slice(&[ALLOWED, flags]);
    acl.extend_from_slice(&ace.to_le_bytes());
    acl.extend_from_slice(&FULL.to_le_bytes());
    acl.extend_from_slice(user);
    Some(acl)
}

/// Whether an object owned by `owner`, with `dacl` (`None`: a null DACL,
/// which grants everyone everything), is `user`'s alone.
#[must_use]
pub fn owned_alone(owner: &[u8], dacl: Option<&[u8]>, user: &[u8]) -> bool {
    let Some(dacl) = dacl else { return false };
    let Some(&[_, _, _, _, c0, c1, _, _]) = dacl.get(..8) else {
        return false;
    };
    if sid(owner) != Some(user) {
        return false;
    }
    let mut rest = &dacl[8..];
    for _ in 0..u16::from_le_bytes([c0, c1]) {
        let Some(&[kind, _, s0, s1, m0, m1, m2, m3]) = rest.get(..8) else {
            return false;
        };
        let size = usize::from(u16::from_le_bytes([s0, s1]));
        let Some(trustee) = rest.get(8..size) else {
            return false;
        };
        rest = &rest[size..];
        let mask = u32::from_le_bytes([m0, m1, m2, m3]);
        let kept = match kind {
            DENIED => true,
            ALLOWED => mask & !READ == 0 || sid(trustee) == Some(user),
            _ => false,
        };
        if !kept {
            return false;
        }
    }
    true
}

/// The SID that `bytes` starts with: a revision, a count of
/// subauthorities, a 6-byte authority and the subauthorities.
fn sid(bytes: &[u8]) -> Option<&[u8]> {
    bytes.get(..8 + 4 * usize::from(*bytes.get(1)?))
}
