//! Read the undefined symbols out of an ELF64 shared object.
//!
//! Adapted from Cordial's `crates/cordial-runtime/src/elf.rs`
//! (GPL-3.0-or-later). In addition to the path-based readers it exposes
//! [`read_imports`] over any `Read + Seek` source so the parser can be fuzzed
//! from raw bytes without touching the filesystem.
//!
//! Only `.dynsym` is read, and only the `SHN_UNDEF` entries with a name.
//! Section headers are preferred over `PT_DYNAMIC` because the entry count
//! then comes from `sh_size / sh_entsize` and is exact.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

const SHT_DYNSYM: u32 = 11;
const SHT_DYNAMIC: u32 = 6;
const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_STRSZ: u64 = 10;
const DT_RELR: u64 = 36;
const DT_ANDROID_RELR: u64 = 0x6fffe000;
const STT_OBJECT: u8 = 1;
const STT_COMMON: u8 = 5;
const STT_TLS: u8 = 6;
const SHN_UNDEF: u16 = 0;
const STB_GLOBAL: u8 = 1;
const STB_WEAK: u8 = 2;
const EHDR_LEN: usize = 64;
const PHDR_LEN: usize = 56;
const SHDR_LEN: usize = 64;
const SYM_LEN: usize = 24;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_TLS: u32 = 7;
const MAX_PHDRS: usize = 4096;
const MAX_DYNAMIC_BYTES: usize = 16 * 1024 * 1024;
const MAX_STRTAB_BYTES: usize = 16 * 1024 * 1024;
const MAX_NEEDED: usize = 4096;
const MAX_NEEDED_NAME: usize = 4096;

/// Whether the linker must resolve an import or may leave it null.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binding {
    /// Must resolve, or the load fails.
    Strong,
    /// May resolve to nothing.
    Weak,
}

/// Every symbol an object imports, and whether it has to be answered.
pub type Imports = BTreeMap<String, Binding>;

/// A `PT_TLS` segment's size and alignment, as declared by the object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsSegment {
    pub memsz: u64,
    pub align: u64,
}

/// The ELF64 metadata an APK preflight and future-version check cares about.
///
/// This is parsed independently of `.dynsym` so a build can still be inspected
/// when it has no usable section table, and every read is bounds-checked before
/// allocation or slicing so hostile bytes cannot panic the parser.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElfMetadata {
    pub machine: u16,
    pub elf_type: u16,
    pub load_segments: usize,
    pub load_align_min: u64,
    pub load_align_max: u64,
    /// Every `PT_LOAD` has a power-of-two `p_align` (or 0/1) and a congruent
    /// `p_vaddr`/`p_offset` pair.
    pub load_align_valid: bool,
    pub tls: Option<TlsSegment>,
    pub has_dynamic: bool,
    pub has_dt_relr: bool,
    pub needed: Vec<String>,
}

#[derive(Clone, Copy)]
struct LoadSegment {
    offset: u64,
    vaddr: u64,
    filesz: u64,
}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn u64le(b: &[u8], o: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[o..o + 8]);
    u64::from_le_bytes(a)
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// The total length of a seekable stream, restoring its original position.
fn stream_len<R: Read + Seek>(reader: &mut R) -> io::Result<u64> {
    let pos = reader.stream_position()?;
    let len = reader.seek(SeekFrom::End(0))?;
    reader.seek(SeekFrom::Start(pos))?;
    Ok(len)
}

/// Read exactly `len` bytes at `off`, and say which region ran off the end.
fn read_at<R: Read + Seek>(
    reader: &mut R,
    off: u64,
    len: usize,
    what: &str,
) -> io::Result<Vec<u8>> {
    if len > isize::MAX as usize {
        return Err(bad(format!("{what} length {len} is too large")));
    }
    reader.seek(SeekFrom::Start(off))?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            bad(format!(
                "truncated: {what} wants {len} bytes at offset {off}, past the end of the file"
            ))
        } else {
            e
        }
    })?;
    Ok(buf)
}

/// Every symbol the object imports: `.dynsym` entries with `st_shndx == SHN_UNDEF`
/// and a non-empty name, each with its binding.
pub fn undefined_symbols(path: &Path) -> io::Result<Imports> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    read_dynsym(&mut file, path, len).map(|(imports, _, _)| imports)
}

/// The names an object exports: `.dynsym` entries with a section, bound
/// globally or weakly.
pub fn defined_symbols(path: &Path) -> io::Result<BTreeSet<String>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    read_dynsym(&mut file, path, len).map(|(_, exports, _)| exports)
}

/// The imports that are data rather than code.
pub fn undefined_data_symbols(path: &Path) -> io::Result<BTreeSet<String>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    read_dynsym(&mut file, path, len).map(|(_, _, data)| data)
}

/// Parse the imports from an arbitrary seekable source (raw bytes, a
/// `Cursor`, or a file). This is the entry point used by the ELF fuzzer.
pub fn read_imports<R: Read + Seek>(reader: &mut R) -> io::Result<Imports> {
    let len = stream_len(reader)?;
    reader.seek(SeekFrom::Start(0))?;
    let label = Path::new("<reader>");
    read_dynsym(reader, label, len).map(|(imports, _, _)| imports)
}

/// Parse the names an object exports from an arbitrary seekable source.
pub fn read_exports<R: Read + Seek>(reader: &mut R) -> io::Result<BTreeSet<String>> {
    let len = stream_len(reader)?;
    reader.seek(SeekFrom::Start(0))?;
    read_dynsym(reader, Path::new("<reader>"), len).map(|(_, exports, _)| exports)
}

/// Program-header metadata for one ELF64 object on disk.
pub fn metadata(path: &Path) -> io::Result<ElfMetadata> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    read_metadata_len(&mut file, path, len)
}

/// Program-header metadata for any seekable ELF64 source. This is the entry
/// point used by the ELF fuzzer.
pub fn read_metadata<R: Read + Seek>(reader: &mut R) -> io::Result<ElfMetadata> {
    let len = stream_len(reader)?;
    reader.seek(SeekFrom::Start(0))?;
    read_metadata_len(reader, Path::new("<reader>"), len)
}

fn read_metadata_len<R: Read + Seek>(
    reader: &mut R,
    path: &Path,
    len: u64,
) -> io::Result<ElfMetadata> {
    if len < EHDR_LEN as u64 {
        return Err(bad(format!(
            "{} is {} bytes, too short to be an ELF object",
            path.display(),
            len
        )));
    }
    let ehdr = read_at(reader, 0, EHDR_LEN, "the ELF header")?;
    if &ehdr[0..4] != b"\x7fELF" {
        return Err(bad(format!("{} is not an ELF file", path.display())));
    }
    if ehdr[4] != 2 || ehdr[5] != 1 {
        return Err(bad(format!(
            "{} is not 64-bit little-endian ELF",
            path.display()
        )));
    }

    let e_phoff = u64le(&ehdr, 0x20);
    let e_phentsize = u16le(&ehdr, 0x36) as usize;
    let e_phnum = u16le(&ehdr, 0x38) as usize;
    if e_phnum == 0 {
        return Err(bad(format!("{} has no program headers", path.display())));
    }
    if e_phnum > MAX_PHDRS {
        return Err(bad(format!(
            "{} claims {e_phnum} program headers, refusing hostile count",
            path.display()
        )));
    }
    if e_phentsize != PHDR_LEN {
        return Err(bad(format!(
            "{} has {e_phentsize}-byte program headers, expected {PHDR_LEN}",
            path.display()
        )));
    }
    let ph_table_bytes = e_phnum
        .checked_mul(PHDR_LEN)
        .ok_or_else(|| bad("program header table size overflows"))?;
    if e_phoff == 0 || e_phoff > len || ph_table_bytes as u64 > len - e_phoff {
        return Err(bad(format!(
            "truncated: the program header table wants {ph_table_bytes} bytes at offset {e_phoff}, past the end of the file"
        )));
    }
    let phdrs = read_at(reader, e_phoff, ph_table_bytes, "the program header table")?;

    let mut meta = ElfMetadata {
        machine: u16le(&ehdr, 0x12),
        elf_type: u16le(&ehdr, 0x10),
        ..ElfMetadata::default()
    };
    meta.load_align_valid = true;
    let mut load_aligns = Vec::new();
    let mut loads = Vec::new();
    let mut tls: Option<TlsSegment> = None;
    let mut dynamic_segments: Vec<(u64, u64)> = Vec::new();

    for ph in phdrs.chunks_exact(PHDR_LEN) {
        let p_type = u32le(ph, 0x00);
        let p_offset = u64le(ph, 0x08);
        let p_vaddr = u64le(ph, 0x10);
        let p_filesz = u64le(ph, 0x20);
        let p_memsz = u64le(ph, 0x28);
        let p_align = u64le(ph, 0x30);
        match p_type {
            PT_LOAD => {
                if p_filesz > p_memsz {
                    return Err(bad(format!(
                        "{} has a PT_LOAD with p_filesz > p_memsz",
                        path.display()
                    )));
                }
                if p_offset > len || p_filesz > len - p_offset {
                    return Err(bad(format!(
                        "truncated: a PT_LOAD wants {p_filesz} bytes at offset {p_offset}, past the end of the file"
                    )));
                }
                meta.load_segments += 1;
                load_aligns.push(p_align);
                loads.push(LoadSegment {
                    offset: p_offset,
                    vaddr: p_vaddr,
                    filesz: p_filesz,
                });
                let align_ok = p_align == 0
                    || p_align == 1
                    || (p_align.is_power_of_two() && p_vaddr % p_align == p_offset % p_align);
                meta.load_align_valid &= align_ok;
            }
            PT_TLS => {
                if p_filesz > p_memsz {
                    return Err(bad(format!(
                        "{} has a PT_TLS with p_filesz > p_memsz",
                        path.display()
                    )));
                }
                if p_offset > len || p_filesz > len - p_offset {
                    return Err(bad(format!(
                        "truncated: a PT_TLS wants {p_filesz} bytes at offset {p_offset}, past the end of the file"
                    )));
                }
                let candidate = TlsSegment {
                    memsz: p_memsz,
                    align: p_align,
                };
                tls = Some(match tls {
                    Some(prev) => TlsSegment {
                        memsz: prev.memsz.max(candidate.memsz),
                        align: prev.align.max(candidate.align),
                    },
                    None => candidate,
                });
            }
            PT_DYNAMIC => {
                meta.has_dynamic = true;
                if p_offset > len || p_filesz > len - p_offset {
                    return Err(bad(format!(
                        "truncated: a PT_DYNAMIC wants {p_filesz} bytes at offset {p_offset}, past the end of the file"
                    )));
                }
                if p_filesz > MAX_DYNAMIC_BYTES as u64 {
                    return Err(bad(format!(
                        "{} has an oversized PT_DYNAMIC ({p_filesz} bytes)",
                        path.display()
                    )));
                }
                dynamic_segments.push((p_offset, p_filesz));
            }
            _ => {}
        }
    }
    meta.load_align_min = load_aligns.iter().copied().min().unwrap_or(0);
    meta.load_align_max = load_aligns.iter().copied().max().unwrap_or(0);
    meta.tls = tls;

    let mut needed_offsets: Vec<u64> = Vec::new();
    let mut strtab_addr: Option<u64> = None;
    let mut strtab_size: Option<u64> = None;
    for &(offset, filesz) in &dynamic_segments {
        let size = usize::try_from(filesz).map_err(|_| bad("PT_DYNAMIC size overflows"))?;
        let dynamic = read_at(reader, offset, size, "the dynamic segment")?;
        if size % 16 != 0 {
            return Err(bad("PT_DYNAMIC size is not a multiple of 16"));
        }
        for dynent in dynamic.chunks_exact(16) {
            let tag = u64le(dynent, 0);
            let val = u64le(dynent, 8);
            if tag == DT_NULL {
                break;
            }
            match tag {
                DT_NEEDED => {
                    if needed_offsets.len() < MAX_NEEDED {
                        needed_offsets.push(val);
                    }
                }
                DT_STRTAB => strtab_addr = Some(val),
                DT_STRSZ => strtab_size = Some(val),
                DT_RELR | DT_ANDROID_RELR => meta.has_dt_relr = true,
                _ => {}
            }
        }
    }

    if !needed_offsets.is_empty() {
        let addr = strtab_addr.ok_or_else(|| {
            bad(format!(
                "{} has DT_NEEDED without DT_STRTAB",
                path.display()
            ))
        })?;
        let size = strtab_size
            .ok_or_else(|| bad(format!("{} has DT_NEEDED without DT_STRSZ", path.display())))?;
        if size > MAX_STRTAB_BYTES as u64 {
            return Err(bad(format!(
                "{} has an oversized dynamic string table ({size} bytes)",
                path.display()
            )));
        }
        let offset = loads
            .iter()
            .find_map(|seg| {
                if addr >= seg.vaddr && addr - seg.vaddr < seg.filesz {
                    seg.offset.checked_add(addr - seg.vaddr)
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                bad(format!(
                    "{}'s DT_STRTAB is not mapped by PT_LOAD",
                    path.display()
                ))
            })?;
        let size = usize::try_from(size).map_err(|_| bad("DT_STRSZ overflows"))?;
        if offset > len || size as u64 > len - offset {
            return Err(bad(format!(
                "truncated: DT_STRTAB wants {size} bytes at offset {offset}, past the end of the file"
            )));
        }
        let strtab = read_at(reader, offset, size, "DT_STRTAB")?;
        for name_off in needed_offsets {
            let start =
                usize::try_from(name_off).map_err(|_| bad("DT_NEEDED offset overflows a usize"))?;
            if start >= strtab.len() {
                return Err(bad(format!(
                    "{} has a DT_NEEDED offset {start} past its dynamic string table",
                    path.display()
                )));
            }
            let end = strtab[start..]
                .iter()
                .position(|&c| c == 0)
                .map(|n| start + n)
                .ok_or_else(|| bad("unterminated DT_NEEDED name"))?;
            if end - start > MAX_NEEDED_NAME {
                return Err(bad("DT_NEEDED name is too long"));
            }
            let name = std::str::from_utf8(&strtab[start..end])
                .map_err(|_| bad("DT_NEEDED name is not UTF-8"))?;
            meta.needed.push(name.to_string());
        }
    }

    Ok(meta)
}

/// The object's `DT_NEEDED` entries, in order. Read from the `SHT_DYNAMIC`
/// section and its linked string table, like `.dynsym` above.
pub fn needed_libraries(path: &Path) -> io::Result<Vec<String>> {
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let (shdrs, e_shnum) = read_section_headers(&mut f, path, len)?;
    let Some(i) = (0..e_shnum).find(|&i| u32le(&shdrs[i * SHDR_LEN..], 0x04) == SHT_DYNAMIC) else {
        return Ok(Vec::new());
    };
    let s = &shdrs[i * SHDR_LEN..(i + 1) * SHDR_LEN];
    let link = u32le(s, 0x28) as usize;
    if link >= e_shnum {
        return Err(bad(format!(
            "{}'s .dynamic links past the section table",
            path.display()
        )));
    }
    let st = &shdrs[link * SHDR_LEN..(link + 1) * SHDR_LEN];
    let strtab = read_at(&mut f, u64le(st, 0x18), u64le(st, 0x20) as usize, ".dynstr")?;
    let dynamic = read_at(&mut f, u64le(s, 0x18), u64le(s, 0x20) as usize, ".dynamic")?;
    let mut out = Vec::new();
    for d in dynamic.chunks_exact(16) {
        if u64le(d, 0) == DT_NEEDED {
            let off = u64le(d, 8) as usize;
            let end = strtab
                .get(off..)
                .and_then(|t| t.iter().position(|&c| c == 0))
                .map(|n| off + n);
            if let Some(end) = end {
                out.push(String::from_utf8_lossy(&strtab[off..end]).into_owned());
            }
        }
    }
    Ok(out)
}

/// The ELF header's checks and the section header table, shared by the
/// readers above. Returns the table's bytes and its entry count.
fn read_section_headers<R: Read + Seek>(
    f: &mut R,
    path: &Path,
    len: u64,
) -> io::Result<(Vec<u8>, usize)> {
    if len < EHDR_LEN as u64 {
        return Err(bad(format!(
            "{} is {} bytes, too short to be an ELF object",
            path.display(),
            len
        )));
    }

    let ehdr = read_at(f, 0, EHDR_LEN, "the ELF header")?;
    if &ehdr[0..4] != b"\x7fELF" {
        return Err(bad(format!("{} is not an ELF file", path.display())));
    }
    if ehdr[4] != 2 || ehdr[5] != 1 {
        return Err(bad(format!(
            "{} is not 64-bit little-endian ELF",
            path.display()
        )));
    }

    let e_shoff = u64le(&ehdr, 0x28);
    let e_shentsize = u16le(&ehdr, 0x3a) as usize;
    let mut e_shnum = u16le(&ehdr, 0x3c) as u64;

    if e_shoff == 0 || e_shnum == 0 && e_shentsize == 0 {
        return Err(bad(format!(
            "{} has no section headers, so .dynsym cannot be located; \
             it was probably stripped with --strip-sections",
            path.display()
        )));
    }
    if e_shentsize != SHDR_LEN {
        return Err(bad(format!(
            "{} has {e_shentsize}-byte section headers, expected {SHDR_LEN}",
            path.display()
        )));
    }

    if e_shnum == 0 {
        let zero = read_at(f, e_shoff, SHDR_LEN, "section header 0")?;
        e_shnum = u64le(&zero, 0x20);
    }

    let count =
        usize::try_from(e_shnum).map_err(|_| bad("section header count overflows a usize"))?;
    if count > 1_000_000 {
        return Err(bad(format!(
            "{} claims {count} section headers, refusing hostile count",
            path.display()
        )));
    }
    let table_bytes = count
        .checked_mul(SHDR_LEN)
        .ok_or_else(|| bad("section header table size overflows"))?;
    if e_shoff > len || table_bytes as u64 > len - e_shoff {
        return Err(bad(format!(
            "truncated: the section header table wants {table_bytes} bytes at offset {e_shoff}, past the end of the file"
        )));
    }
    let shdrs = read_at(f, e_shoff, table_bytes, "the section header table")?;
    Ok((shdrs, count))
}

fn read_dynsym<R: Read + Seek>(
    f: &mut R,
    path: &Path,
    len: u64,
) -> io::Result<(Imports, BTreeSet<String>, BTreeSet<String>)> {
    let (shdrs, e_shnum) = read_section_headers(f, path, len)?;
    let e_shnum = e_shnum as u64;

    let mut found = None;
    for i in 0..e_shnum as usize {
        let s = &shdrs[i * SHDR_LEN..(i + 1) * SHDR_LEN];
        if u32le(s, 0x04) == SHT_DYNSYM {
            found = Some((
                u64le(s, 0x18),
                u64le(s, 0x20),
                u32le(s, 0x28),
                u64le(s, 0x38),
            ));
            break;
        }
    }
    let (sym_off, sym_size, strtab_idx, entsize) = found.ok_or_else(|| {
        bad(format!(
            "{} has section headers but no SHT_DYNSYM among them",
            path.display()
        ))
    })?;

    let entsize = if entsize == 0 {
        SYM_LEN as u64
    } else {
        entsize
    };
    if entsize != SYM_LEN as u64 {
        return Err(bad(format!(
            "{} has {entsize}-byte .dynsym entries, expected {SYM_LEN}",
            path.display()
        )));
    }
    if strtab_idx as u64 >= e_shnum {
        return Err(bad(format!(
            "{}'s .dynsym links to section {strtab_idx}, past the end of the table",
            path.display()
        )));
    }

    let st = &shdrs[strtab_idx as usize * SHDR_LEN..(strtab_idx as usize + 1) * SHDR_LEN];
    let str_size =
        usize::try_from(u64le(st, 0x20)).map_err(|_| bad("string table size overflows a usize"))?;
    let sym_size = usize::try_from(sym_size).map_err(|_| bad(".dynsym size overflows a usize"))?;
    let str_off = u64le(st, 0x18);
    if str_off > len || str_size as u64 > len - str_off {
        return Err(bad(format!(
            "truncated: .dynstr wants {str_size} bytes at offset {str_off}, past the end of the file"
        )));
    }
    if sym_off > len || sym_size as u64 > len - sym_off {
        return Err(bad(format!(
            "truncated: .dynsym wants {sym_size} bytes at offset {sym_off}, past the end of the file"
        )));
    }
    let strtab = read_at(f, str_off, str_size, ".dynstr")?;
    let syms = read_at(f, sym_off, sym_size, ".dynsym")?;

    let mut out = Imports::new();
    let mut exports = BTreeSet::new();
    let mut data = BTreeSet::new();
    for chunk in syms.chunks_exact(SYM_LEN) {
        let undefined = u16le(chunk, 0x06) == SHN_UNDEF;
        let bind = chunk[0x04] >> 4;
        if !undefined && bind != STB_GLOBAL && bind != STB_WEAK {
            continue;
        }
        let name_off = u32le(chunk, 0x00) as usize;
        if name_off == 0 || name_off >= strtab.len() {
            continue;
        }
        let end = strtab[name_off..]
            .iter()
            .position(|&c| c == 0)
            .map(|n| name_off + n)
            .unwrap_or(strtab.len());
        if end == name_off {
            continue;
        }
        let Ok(name) = std::str::from_utf8(&strtab[name_off..end]) else {
            continue;
        };
        if !undefined {
            exports.insert(name.to_string());
            continue;
        }
        if matches!(chunk[0x04] & 0xf, STT_OBJECT | STT_COMMON | STT_TLS) {
            data.insert(name.to_string());
        }
        let binding = if bind == STB_WEAK {
            Binding::Weak
        } else {
            Binding::Strong
        };
        match out.entry(name.to_string()) {
            std::collections::btree_map::Entry::Occupied(mut e) => {
                if binding == Binding::Strong {
                    e.insert(Binding::Strong);
                }
            }
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(binding);
            }
        }
    }
    Ok((out, exports, data))
}

/// Every `*.so` directly inside `dir`, unioned.
pub fn undefined_symbols_in_dir(dir: &Path) -> (Imports, Vec<(String, String)>) {
    let mut all = Imports::new();
    let mut skipped = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (all, vec![(dir.display().to_string(), "unreadable".into())]);
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".so") || n.contains(".so."))
        })
        .collect();
    paths.sort();
    for p in paths {
        match undefined_symbols(&p) {
            Ok(found) => {
                for (name, binding) in found {
                    let slot = all.entry(name).or_insert(binding);
                    if binding == Binding::Strong {
                        *slot = Binding::Strong;
                    }
                }
            }
            Err(e) => skipped.push((p.display().to_string(), e.to_string())),
        }
    }
    (all, skipped)
}

/// Every name some `*.so` directly inside `dir` exports.
pub fn defined_symbols_in_dir(dir: &Path) -> BTreeSet<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return BTreeSet::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".so") || n.contains(".so."))
        })
        .filter_map(|p| defined_symbols(&p).ok())
        .flatten()
        .collect()
}

#[cfg(test)]
pub(crate) mod test_support {
    //! Synthetic ELF64 fixtures shared by the ELF, ABI, audit and install tests.
    //! Nothing here contains a byte from Roblox.

    use super::*;
    use crate::roblox_abi::{self, Requirement};

    #[derive(Debug, Clone)]
    pub(crate) struct SyntheticElf {
        pub machine: u16,
        pub exports: Vec<String>,
        pub strong_imports: Vec<String>,
        pub weak_imports: Vec<String>,
        pub needed: Vec<String>,
        pub version: Option<String>,
        pub load_align: u64,
        pub tls: Option<TlsSegment>,
        pub has_relr: bool,
    }

    impl SyntheticElf {
        pub(crate) fn valid(machine: u16) -> Self {
            let mut exports: Vec<String> = roblox_abi::HOOKS
                .iter()
                .filter(|spec| spec.requirement == Requirement::Required)
                .map(|spec| spec.primary.to_string())
                .collect();
            exports.sort();
            SyntheticElf {
                machine,
                exports,
                strong_imports: vec!["memcpy".to_string(), "strlen".to_string()],
                weak_imports: vec!["optional_weak_symbol".to_string()],
                needed: vec!["libc.so".to_string(), "libm.so".to_string()],
                version: Some("2.749.0.1427".to_string()),
                load_align: 0x1000,
                tls: Some(TlsSegment {
                    memsz: 128,
                    align: 64,
                }),
                has_relr: true,
            }
        }

        pub(crate) fn host_machine() -> u16 {
            if cfg!(target_arch = "aarch64") {
                183
            } else {
                62
            }
        }

        pub(crate) fn host_valid() -> Self {
            Self::valid(Self::host_machine())
        }

        pub(crate) fn bytes(&self) -> Vec<u8> {
            const BASE_VADDR: u64 = 0x10_0000;
            let mut dynstr: Vec<u8> = vec![0];
            let mut dynsym = vec![0u8; SYM_LEN];
            for name in &self.exports {
                let off = intern_str(&mut dynstr, name);
                let mut e = vec![0u8; SYM_LEN];
                e[0..4].copy_from_slice(&off.to_le_bytes());
                e[4] = (STB_GLOBAL << 4) | 2;
                e[6..8].copy_from_slice(&1u16.to_le_bytes());
                dynsym.extend(e);
            }
            for (names, bind) in [
                (&self.strong_imports, STB_GLOBAL),
                (&self.weak_imports, STB_WEAK),
            ] {
                for name in names {
                    let off = intern_str(&mut dynstr, name);
                    let mut e = vec![0u8; SYM_LEN];
                    e[0..4].copy_from_slice(&off.to_le_bytes());
                    e[4] = (bind << 4) | 2;
                    e[6..8].copy_from_slice(&0u16.to_le_bytes());
                    dynsym.extend(e);
                }
            }
            let mut needed_offsets = Vec::with_capacity(self.needed.len());
            for name in &self.needed {
                needed_offsets.push(intern_str(&mut dynstr, name) as u64);
            }

            let phnum = if self.tls.is_some() { 3usize } else { 2usize };
            let mut cursor = align_up(EHDR_LEN + phnum * PHDR_LEN, 8);
            let dynstr_off = cursor;
            cursor = align_up(cursor + dynstr.len(), 8);
            let dynsym_off = cursor;
            cursor = align_up(cursor + dynsym.len(), 8);
            let dynamic_off = cursor;
            let dynamic_entries = needed_offsets.len() + 3 + if self.has_relr { 1 } else { 0 };
            let dynamic_size = dynamic_entries * 16;
            cursor = align_up(cursor + dynamic_size, 8);
            let version_bytes = self
                .version
                .as_ref()
                .map(|v| {
                    let mut b = vec![0u8];
                    b.extend_from_slice(b"engine_version=");
                    b.extend_from_slice(v.as_bytes());
                    b.push(0);
                    b
                })
                .unwrap_or_default();
            let version_off = cursor;
            cursor += version_bytes.len();
            let shoff = align_up(cursor, 8);
            let shnum = 4usize;
            let total_len = shoff + shnum * SHDR_LEN;

            let mut dynamic = Vec::with_capacity(dynamic_size);
            for off in &needed_offsets {
                dynamic.extend_from_slice(&DT_NEEDED.to_le_bytes());
                dynamic.extend_from_slice(&off.to_le_bytes());
            }
            dynamic.extend_from_slice(&DT_STRTAB.to_le_bytes());
            dynamic.extend_from_slice(&(BASE_VADDR + dynstr_off as u64).to_le_bytes());
            dynamic.extend_from_slice(&DT_STRSZ.to_le_bytes());
            dynamic.extend_from_slice(&(dynstr.len() as u64).to_le_bytes());
            if self.has_relr {
                dynamic.extend_from_slice(&DT_RELR.to_le_bytes());
                dynamic.extend_from_slice(&0u64.to_le_bytes());
            }
            dynamic.extend_from_slice(&DT_NULL.to_le_bytes());
            dynamic.extend_from_slice(&0u64.to_le_bytes());
            debug_assert_eq!(dynamic.len(), dynamic_size);

            let phdr =
                |p_type: u32, offset: u64, vaddr: u64, filesz: u64, memsz: u64, align: u64| {
                    let mut p = vec![0u8; PHDR_LEN];
                    p[0..4].copy_from_slice(&p_type.to_le_bytes());
                    p[8..16].copy_from_slice(&offset.to_le_bytes());
                    p[16..24].copy_from_slice(&vaddr.to_le_bytes());
                    p[32..40].copy_from_slice(&filesz.to_le_bytes());
                    p[40..48].copy_from_slice(&memsz.to_le_bytes());
                    p[48..56].copy_from_slice(&align.to_le_bytes());
                    p
                };
            let mut phdrs = Vec::new();
            phdrs.extend(phdr(
                PT_LOAD,
                0,
                BASE_VADDR,
                total_len as u64,
                total_len as u64,
                self.load_align,
            ));
            phdrs.extend(phdr(
                PT_DYNAMIC,
                dynamic_off as u64,
                BASE_VADDR + dynamic_off as u64,
                dynamic.len() as u64,
                dynamic.len() as u64,
                8,
            ));
            if let Some(tls) = self.tls {
                phdrs.extend(phdr(PT_TLS, 0, BASE_VADDR, 0, tls.memsz, tls.align));
            }

            let mut ehdr = vec![0u8; EHDR_LEN];
            ehdr[0..4].copy_from_slice(b"\x7fELF");
            ehdr[4] = 2;
            ehdr[5] = 1;
            ehdr[6] = 1;
            ehdr[0x10..0x12].copy_from_slice(&3u16.to_le_bytes());
            ehdr[0x12..0x14].copy_from_slice(&self.machine.to_le_bytes());
            ehdr[0x14..0x18].copy_from_slice(&1u32.to_le_bytes());
            ehdr[0x20..0x28].copy_from_slice(&(EHDR_LEN as u64).to_le_bytes());
            ehdr[0x28..0x30].copy_from_slice(&(shoff as u64).to_le_bytes());
            ehdr[0x34..0x36].copy_from_slice(&(EHDR_LEN as u16).to_le_bytes());
            ehdr[0x36..0x38].copy_from_slice(&(PHDR_LEN as u16).to_le_bytes());
            ehdr[0x38..0x3a].copy_from_slice(&(phnum as u16).to_le_bytes());
            ehdr[0x3a..0x3c].copy_from_slice(&(SHDR_LEN as u16).to_le_bytes());
            ehdr[0x3c..0x3e].copy_from_slice(&(shnum as u16).to_le_bytes());

            let shdr = |ty: u32, off: usize, size: usize, link: u32, align: u64, entsize: u64| {
                let mut s = vec![0u8; SHDR_LEN];
                s[0x04..0x08].copy_from_slice(&ty.to_le_bytes());
                s[0x10..0x18].copy_from_slice(&(BASE_VADDR + off as u64).to_le_bytes());
                s[0x18..0x20].copy_from_slice(&(off as u64).to_le_bytes());
                s[0x20..0x28].copy_from_slice(&(size as u64).to_le_bytes());
                s[0x28..0x2c].copy_from_slice(&link.to_le_bytes());
                s[0x30..0x38].copy_from_slice(&align.to_le_bytes());
                s[0x38..0x40].copy_from_slice(&entsize.to_le_bytes());
                s
            };
            let mut shdrs = vec![0u8; SHDR_LEN];
            shdrs.extend(shdr(3, dynstr_off, dynstr.len(), 0, 1, 0));
            shdrs.extend(shdr(11, dynsym_off, dynsym.len(), 1, 8, SYM_LEN as u64));
            shdrs.extend(shdr(6, dynamic_off, dynamic.len(), 1, 8, 16));
            assert_eq!(shdrs.len(), shnum * SHDR_LEN);

            let mut out = vec![0u8; total_len];
            out[..EHDR_LEN].copy_from_slice(&ehdr);
            out[EHDR_LEN..EHDR_LEN + phdrs.len()].copy_from_slice(&phdrs);
            out[dynstr_off..dynstr_off + dynstr.len()].copy_from_slice(&dynstr);
            out[dynsym_off..dynsym_off + dynsym.len()].copy_from_slice(&dynsym);
            out[dynamic_off..dynamic_off + dynamic.len()].copy_from_slice(&dynamic);
            out[version_off..version_off + version_bytes.len()].copy_from_slice(&version_bytes);
            out[shoff..shoff + shdrs.len()].copy_from_slice(&shdrs);
            out
        }
    }

    fn intern_str(table: &mut Vec<u8>, name: &str) -> u32 {
        let off = table.len() as u32;
        table.extend_from_slice(name.as_bytes());
        table.push(0);
        off
    }

    fn align_up(value: usize, align: usize) -> usize {
        (value + align - 1) & !(align - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    /// A file that deletes itself, so these tests need no dependency.
    struct Scratch(PathBuf);

    impl Scratch {
        fn dir(tag: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("tonic-elf-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).expect("scratch directory");
            Scratch(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn synthetic_bytes(strip_sections: bool) -> Vec<u8> {
        let strtab: Vec<u8> = {
            let mut v = vec![0u8];
            v.extend_from_slice(b"defined\0");
            v.extend_from_slice(b"wanted_from_host\0");
            v.extend_from_slice(b"optional_hook\0");
            v
        };
        let str_defined = 1u32;
        let str_wanted = 1 + b"defined\0".len() as u32;
        let str_weak = str_wanted + b"wanted_from_host\0".len() as u32;

        let mut dynsym = vec![0u8; SYM_LEN];
        let sym = |name: u32, shndx: u16, bind: u8| {
            let mut e = vec![0u8; SYM_LEN];
            e[0..4].copy_from_slice(&name.to_le_bytes());
            e[4] = (bind << 4) | 0x2; // STT_FUNC
            e[6..8].copy_from_slice(&shndx.to_le_bytes());
            e
        };
        dynsym.extend(sym(str_defined, 1, 1));
        dynsym.extend(sym(str_wanted, SHN_UNDEF, 1));
        dynsym.extend(sym(str_weak, SHN_UNDEF, STB_WEAK));

        let strtab_off = EHDR_LEN;
        let dynsym_off = strtab_off + strtab.len();
        let shdrs_off = dynsym_off + dynsym.len();

        let shdr = |ty: u32, off: usize, size: usize, link: u32, entsize: u64| {
            let mut s = vec![0u8; SHDR_LEN];
            s[0x04..0x08].copy_from_slice(&ty.to_le_bytes());
            s[0x18..0x20].copy_from_slice(&(off as u64).to_le_bytes());
            s[0x20..0x28].copy_from_slice(&(size as u64).to_le_bytes());
            s[0x28..0x2c].copy_from_slice(&link.to_le_bytes());
            s[0x38..0x40].copy_from_slice(&entsize.to_le_bytes());
            s
        };
        let mut shdrs = shdr(0, 0, 0, 0, 0);
        shdrs.extend(shdr(3, strtab_off, strtab.len(), 0, 0));
        shdrs.extend(shdr(
            SHT_DYNSYM,
            dynsym_off,
            dynsym.len(),
            1,
            SYM_LEN as u64,
        ));

        let mut ehdr = vec![0u8; EHDR_LEN];
        ehdr[0..4].copy_from_slice(b"\x7fELF");
        ehdr[4] = 2;
        ehdr[5] = 1;
        ehdr[6] = 1;
        if !strip_sections {
            ehdr[0x28..0x30].copy_from_slice(&(shdrs_off as u64).to_le_bytes());
            ehdr[0x3a..0x3c].copy_from_slice(&(SHDR_LEN as u16).to_le_bytes());
            ehdr[0x3c..0x3e].copy_from_slice(&3u16.to_le_bytes());
        }

        let mut out = ehdr;
        out.extend_from_slice(&strtab);
        out.extend_from_slice(&dynsym);
        out.extend_from_slice(&shdrs);
        out
    }

    fn synthetic(tag: &str, strip_sections: bool) -> (Scratch, PathBuf, &'static str) {
        let dir = Scratch::dir(tag);
        let path = dir.path().join("libsynthetic.so");
        let mut f = std::fs::File::create(&path).expect("scratch file");
        f.write_all(&synthetic_bytes(strip_sections)).unwrap();
        f.flush().unwrap();
        (dir, path, "wanted_from_host")
    }

    #[test]
    fn an_undefined_symbol_is_reported_and_a_defined_one_is_not() {
        let (_d, path, wanted) = synthetic("und", false);
        let got = undefined_symbols(&path).expect("parses");
        assert_eq!(got.get(wanted), Some(&Binding::Strong), "{got:?}");
        assert!(
            !got.contains_key("defined"),
            "a defined symbol is not an import: {got:?}"
        );
        assert_eq!(got.len(), 2, "the null entry must not be counted: {got:?}");
    }

    #[test]
    fn read_imports_reads_the_same_symbols_from_a_reader() {
        let bytes = synthetic_bytes(false);
        let mut cursor = std::io::Cursor::new(bytes);
        let got = read_imports(&mut cursor).expect("parses");
        assert_eq!(got.get("wanted_from_host"), Some(&Binding::Strong));
        assert_eq!(got.get("optional_hook"), Some(&Binding::Weak));
        assert!(!got.contains_key("defined"));
    }

    #[test]
    fn read_imports_rejects_malformed_bytes_without_panicking() {
        for bad in [
            vec![],
            b"not-elf".to_vec(),
            vec![0x7f, b'E', b'L', b'F', 2, 1, 0, 0],
            vec![0xff; 4096],
        ] {
            let mut cursor = std::io::Cursor::new(bad);
            assert!(read_imports(&mut cursor).is_err());
        }
    }

    #[test]
    fn a_defined_symbol_is_an_export_and_an_import_is_not() {
        let (d, path, wanted) = synthetic("def", false);
        let got = defined_symbols(&path).expect("parses");
        assert_eq!(got.into_iter().collect::<Vec<_>>(), ["defined"]);
        let dir = defined_symbols_in_dir(d.path());
        assert!(dir.contains("defined") && !dir.contains(wanted), "{dir:?}");
    }

    #[test]
    fn a_weak_import_is_marked_weak() {
        let (_d, path, _) = synthetic("weak", false);
        let got = undefined_symbols(&path).expect("parses");
        assert_eq!(got.get("optional_hook"), Some(&Binding::Weak), "{got:?}");
    }

    #[test]
    fn a_stripped_object_is_an_error_rather_than_an_empty_set() {
        let (_d, path, _) = synthetic("stripped", true);
        let err = undefined_symbols(&path).expect_err("must not succeed");
        assert!(
            err.to_string().contains("no section headers"),
            "unhelpful error: {err}"
        );
    }

    #[test]
    fn a_file_that_is_not_elf_is_refused_by_name() {
        let d = Scratch::dir("notelf");
        let path = d.path().join("notelf.so");
        std::fs::write(&path, b"this is not an ELF file at all, not even close").unwrap();
        let err = undefined_symbols(&path).expect_err("must not succeed");
        assert!(err.to_string().contains("too short to be an ELF"), "{err}");

        let long = d.path().join("notelf-long.so");
        std::fs::write(&long, vec![b'x'; 4096]).unwrap();
        let err = undefined_symbols(&long).expect_err("must not succeed");
        assert!(err.to_string().contains("not an ELF"), "{err}");
    }

    #[test]
    fn a_directory_walk_unions_and_reports_what_it_skipped() {
        let dir = Scratch::dir("walk");
        let (_d, good, wanted) = synthetic("walk-src", false);
        std::fs::copy(&good, dir.path().join("libgood.so")).unwrap();
        std::fs::write(dir.path().join("libbad.so"), b"not elf").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"ignored").unwrap();

        let (syms, skipped) = undefined_symbols_in_dir(dir.path());
        assert_eq!(syms.get(wanted), Some(&Binding::Strong), "{syms:?}");
        assert_eq!(skipped.len(), 1, "expected one skip, got {skipped:?}");
        assert!(skipped[0].0.ends_with("libbad.so"), "{skipped:?}");
    }

    #[test]
    fn metadata_reads_program_header_invariants_and_dynamic_needed() {
        let mut synthetic =
            test_support::SyntheticElf::valid(test_support::SyntheticElf::host_machine());
        synthetic.load_align = 0x1000;
        synthetic.tls = Some(TlsSegment {
            memsz: 4096,
            align: 64,
        });
        let bytes = synthetic.bytes();
        let meta = read_metadata(&mut std::io::Cursor::new(bytes.as_slice())).expect("metadata");
        assert_eq!(meta.machine, synthetic.machine);
        assert_eq!(meta.elf_type, 3);
        assert_eq!(meta.load_segments, 1);
        assert_eq!(meta.load_align_min, 0x1000);
        assert_eq!(meta.load_align_max, 0x1000);
        assert!(meta.load_align_valid);
        assert_eq!(
            meta.tls,
            Some(TlsSegment {
                memsz: 4096,
                align: 64
            })
        );
        assert!(meta.has_dynamic);
        assert!(meta.has_dt_relr);
        assert_eq!(
            meta.needed,
            vec!["libc.so".to_string(), "libm.so".to_string()]
        );

        let dir = Scratch::dir("metadata");
        let path = dir.path().join("libmeta.so");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(metadata(&path).unwrap(), meta);
    }

    #[test]
    fn metadata_rejects_hostile_or_truncated_bytes_without_panicking() {
        let mut bad_align = test_support::SyntheticElf::valid(62);
        bad_align.load_align = 3;
        let meta = read_metadata(&mut std::io::Cursor::new(bad_align.bytes())).expect("parses");
        assert!(!meta.load_align_valid);

        let valid = test_support::SyntheticElf::valid(183).bytes();
        for cut in [0, 4, 16, 63, 64, 65, 100, 200, valid.len() - 1] {
            let mut cursor = std::io::Cursor::new(&valid[..cut.min(valid.len())]);
            let _ = read_metadata(&mut cursor);
        }
        for hostile in [vec![0xff; 4096], b"\x7fELF\x02\x01\x01".to_vec(), {
            let mut b = vec![0u8; 64];
            b[0..4].copy_from_slice(b"\x7fELF");
            b[4] = 2;
            b[5] = 1;
            b[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
            b[0x38..0x3a].copy_from_slice(&u16::MAX.to_le_bytes());
            b[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
            b
        }] {
            let mut cursor = std::io::Cursor::new(hostile);
            assert!(read_metadata(&mut cursor).is_err());
        }
    }
}
