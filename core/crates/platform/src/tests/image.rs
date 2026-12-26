//! The rules of both systems, on files made for them. Nothing here is executed: the launcher and
//! the process host are tested on the system they run on.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::macho::RUNS;
use super::*;

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fgp-image-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, content: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A Mach-O header of `length` bytes with `magic` and `kind` as its file type.
fn macho(magic: u32, big: bool, length: usize, kind: u32) -> Vec<u8> {
    let word = |value: u32| if big { value.to_be_bytes() } else { value.to_le_bytes() };
    let mut header = vec![0; length];
    header[..4].copy_from_slice(&word(magic));
    header[12..16].copy_from_slice(&word(kind));
    header
}

fn thin(kind: u32) -> Vec<u8> {
    macho(0xfeed_facf, false, 32, kind)
}

/// A universal binary with one part, of processor `processor`, which holds `part`.
fn universal(processor: u32, part: &[u8]) -> Vec<u8> {
    const AT: u32 = 64;
    let size = u32::try_from(part.len()).unwrap();
    let mut file: Vec<u8> = [0xcafe_babe, 1, processor, 0, AT, size, 0].iter().flat_map(|word: &u32| word.to_be_bytes()).collect();
    file.resize(AT as usize, 0);
    file.extend_from_slice(part);
    file
}

fn elf() -> Vec<u8> {
    let machine: u16 = if cfg!(target_arch = "aarch64") { 183 } else { 62 };
    let mut file = vec![0; 120];
    file[..6].copy_from_slice(b"\x7fELF\x02\x01");
    file[16..18].copy_from_slice(&2u16.to_ne_bytes());
    file[18..20].copy_from_slice(&machine.to_ne_bytes());
    file[32..40].copy_from_slice(&64u64.to_ne_bytes());
    file[54..56].copy_from_slice(&56u16.to_ne_bytes());
    file[56..58].copy_from_slice(&1u16.to_ne_bytes());
    file
}

/// A `#!` line of exactly `length` bytes, newline included, padded with blanks.
fn line(interpreter: &Path, length: usize) -> Vec<u8> {
    let path = interpreter.to_str().unwrap();
    format!("#!{}{path}\n", " ".repeat(length - path.len() - 3)).into_bytes()
}

fn refused(kernel: Kernel, path: &Path) {
    let error = check_as(kernel, path, None).err().and_then(|error| error.raw_os_error());
    assert_eq!(error, Some(Errno::NOEXEC.raw_os_error()), "{kernel:?}, {}", path.display());
}

fn taken(kernel: Kernel, path: &Path) {
    check_as(kernel, path, None).unwrap_or_else(|error| panic!("{kernel:?} refuses {}: {error}", path.display()));
}

#[test]
fn macos_takes_a_mach_o_of_either_order_and_size_and_a_universal_one() {
    let dir = Dir::new("xnu-taken");
    let binary = dir.file("thin", &thin(2));
    for path in [
        binary.clone(),
        dir.file("32", &macho(0xfeed_face, false, 28, 2)),
        dir.file("big-64", &macho(0xfeed_facf, true, 32, 2)),
        dir.file("big-32", &macho(0xfeed_face, true, 28, 2)),
        dir.file("universal", &universal(RUNS[0], &thin(2))),
        dir.file("universal-of-x86-64-alone", &universal(0x0100_0007, &thin(2))),
    ] {
        taken(Kernel::Xnu, &path);
    }
    let named = binary.to_str().unwrap();
    for (name, script) in
        [("script", format!("#!{named}\n")), ("argument", format!("#! \t{named} -e\n")), ("comment", format!("#!{named}#no newline"))]
    {
        taken(Kernel::Xnu, &dir.file(name, script.as_bytes()));
    }
    taken(Kernel::Xnu, &dir.file("line-512", &line(&binary, 512)));
}

#[test]
fn macos_refuses_what_it_would_give_to_the_shell() {
    let dir = Dir::new("xnu-refused");
    let binary = dir.file("thin", &thin(2));
    let named = binary.to_str().unwrap();
    let inner = dir.file("inner", format!("#!{named}\n").as_bytes());
    let mut wide = universal(RUNS[0], &thin(2));
    wide[3] = 0xbf;
    let mut swapped = universal(RUNS[0], &thin(2));
    swapped[..4].copy_from_slice(&[0xbe, 0xba, 0xfe, 0xca]);
    let mut many = universal(RUNS[0], &thin(2));
    many[7] = 52;
    let mut past = universal(RUNS[0], &thin(2));
    past.truncate(70);
    let mut files = vec![
        dir.file("empty", b""),
        dir.file("text", b"exit 0\n"),
        dir.file("no-interpreter-named", b"#!\nexit 0\n"),
        dir.file("blanks", b"#!   \nexit 0\n"),
        dir.file("no-newline", format!("#!{named}").as_bytes()),
        dir.file("interpreter-is-a-script", format!("#!{}\n", inner.display()).as_bytes()),
        dir.file("line-513", &line(&binary, 513)),
        dir.file("elf", &elf()),
        dir.file("library", &thin(6)),
        dir.file("object", &thin(1)),
        dir.file("64-bit-table", &wide),
        dir.file("table-swapped", &swapped),
        dir.file("class-file", &many),
        dir.file("part-past-the-end", &past),
        dir.file("no-part", &universal(RUNS[0], &thin(2))[..8]),
        dir.file("other-processor", &universal(7, &thin(2))),
        dir.file("part-is-text", &universal(RUNS[0], b"exit 0, padded to the length of a header\n")),
        dir.file("part-is-a-library", &universal(RUNS[0], &thin(6))),
    ];
    for length in [4, 12, 16, 31] {
        files.push(dir.file(&format!("cut-{length}"), &thin(2)[..length]));
    }
    for path in &files {
        refused(Kernel::Xnu, path);
    }
    let through = format!("#!{}\n", dir.0.join("text").display());
    refused(Kernel::Xnu, &dir.file("interpreter-is-text", through.as_bytes()));
}

#[test]
fn linux_follows_the_interpreters_and_takes_an_elf_only() {
    let dir = Dir::new("linux");
    let binary = dir.file("elf", &elf());
    let named = binary.to_str().unwrap();
    let inner = dir.file("inner", format!("#!{named}").as_bytes());
    for path in [binary.clone(), inner.clone(), dir.file("nested", format!("#!{}\n", inner.display()).as_bytes())] {
        taken(Kernel::Linux, &path);
    }
    for path in [dir.file("mach-o", &thin(2)), dir.file("text", b"exit 0\n"), dir.file("blanks", b"#!   \nexit 0\n")] {
        refused(Kernel::Linux, &path);
    }
}

#[test]
fn a_name_without_a_slash_and_a_file_that_is_not_executable_are_refused() {
    let dir = Dir::new("both");
    let plain = dir.0.join("plain");
    fs::write(&plain, thin(2)).unwrap();
    for kernel in [Kernel::Linux, Kernel::Xnu] {
        assert_eq!(check_as(kernel, Path::new("sh"), None).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(check_as(kernel, &plain, None).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(check_as(kernel, &dir.0, None).unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    }
}
