//! The ELF header, as Linux reads it.

/// The ELF class and machine of this architecture and of its 32 bit one. Empty takes any.
const MACHINES: &[(u8, u64)] = if cfg!(target_arch = "x86_64") {
    &[(2, 62), (1, 3)]
} else if cfg!(target_arch = "aarch64") {
    &[(2, 183), (1, 40)]
} else {
    &[]
};

/// The unsigned number of `size` bytes at `at`, in the byte order of this machine.
fn number(start: &[u8], at: usize, size: usize) -> Option<u64> {
    let bytes = start.get(at..at + size)?;
    let mut all = [0; 8];
    let into = if cfg!(target_endian = "little") { 0 } else { all.len() - size };
    all[into..into + size].copy_from_slice(bytes);
    Some(u64::from_ne_bytes(all))
}

/// Whether the header is of a program of this machine whose program headers are in the file, which
/// is what the kernel asks before it answers `ENOEXEC`.
pub(super) fn program(start: &[u8], length: u64) -> bool {
    header(start, length) == Some(true)
}

fn header(start: &[u8], length: u64) -> Option<bool> {
    if !start.starts_with(b"\x7fELF") {
        return Some(false);
    }
    let class = *start.get(4)?;
    // Where the table of program headers is named, its entry size and count, and that size.
    let (table, entry_at, count_at, entry) = match class {
        2 => (number(start, 32, 8)?, 54, 56, 56),
        1 => (number(start, 28, 4)?, 42, 44, 32),
        _ => return Some(false),
    };
    let executable = matches!(number(start, 16, 2)?, 2 | 3);
    let machine = number(start, 18, 2)?;
    let count = number(start, count_at, 2)?;
    let size = count.checked_mul(entry)?;
    Some(
        executable
            && (MACHINES.is_empty() || MACHINES.contains(&(class, machine)))
            && number(start, entry_at, 2)? == entry
            && (1..=65_536).contains(&size)
            && table.checked_add(size)? <= length,
    )
}
