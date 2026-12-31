//! Replaces single files in a `.tar.gz` and leaves everything else as it is.
//!
//! The archive isn't unpacked and packed again with a tar program. Only the
//! contents of the replaced files are exchanged, together with the size and
//! checksum in their headers. All other bytes are copied, so owners, times,
//! links, attributes and the order can't change on the way.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::ops::Range;
use std::path::Path;

use flate2::{Compression, GzBuilder, read::MultiGzDecoder};
use tar::EntryType;

use crate::error::{Error, Result};

const BLOCK: usize = 512;
/// Where a tar header holds the size of the file and its own checksum.
const SIZE: Range<usize> = 124..136;
const CHECKSUM: Range<usize> = 148..156;
/// The largest size that fits into a header as octal digits.
const MAX_SIZE: usize = 0o77_777_777_777;

pub struct Archive {
    tar: Vec<u8>,
    entries: Vec<Entry>,
}

struct Entry {
    path: String,
    kind: EntryType,
    /// Where the contents start. The header is the block before.
    data: usize,
    size: usize,
    /// Whether the header alone says how large the file is.
    replaceable: bool,
}

impl Entry {
    fn header(&self) -> Range<usize> {
        self.data - BLOCK..self.data
    }

    fn contents(&self) -> Range<usize> {
        self.data..self.data + self.size
    }

    /// The end of the contents with the zeros that fill up the last block.
    fn end(&self) -> usize {
        self.data + self.size.next_multiple_of(BLOCK)
    }
}

impl Archive {
    pub fn is_supported(path: &Path) -> bool {
        let name = path.to_string_lossy().to_lowercase();
        name.ends_with(".tar.gz") || name.ends_with(".tgz")
    }

    pub fn read(path: &Path) -> Result<Self> {
        let file = std::fs::File::open(path)
            .map_err(|err| Error::Sign(format!("cannot open {}: {err}", path.display())))?;
        let mut tar = Vec::new();
        MultiGzDecoder::new(std::io::BufReader::new(file))
            .read_to_end(&mut tar)
            .map_err(|err| Error::Sign(format!("cannot unpack {}: {err}", path.display())))?;
        Self::parse(tar).map_err(|err| Error::Sign(format!("{}: {err}", path.display())))
    }

    fn parse(tar: Vec<u8>) -> std::io::Result<Self> {
        let mut entries = Vec::new();
        // Whether attributes for all files that follow set their size or name.
        let mut global_override = false;
        for entry in tar::Archive::new(tar.as_slice()).entries()? {
            let mut entry = entry?;
            let data = entry.raw_file_position() as usize;
            let kind = entry.header().entry_type();
            // For a sparse file, `size` would count the holes too.
            let sparse = kind == EntryType::GNUSparse;
            let size = if sparse {
                entry.header().entry_size()?
            } else {
                entry.size()
            };
            let size =
                usize::try_from(size).map_err(|_| std::io::Error::other("a file is too large"))?;
            let end = size
                .checked_next_multiple_of(BLOCK)
                .and_then(|size| size.checked_add(data));
            if data < BLOCK || end.is_none_or(|end| end > tar.len()) {
                return Err(std::io::Error::other("the archive is cut off"));
            }
            if kind == EntryType::XGlobalHeader {
                // The tar crate doesn't apply these to the files. Other programs do.
                global_override |= sets(
                    tar::PaxExtensions::new(&tar[data..data + size]),
                    &["size", "path", "linkpath"],
                )?;
            }
            let mut replaceable = !sparse;
            if let Some(extensions) = entry.pax_extensions()? {
                replaceable &= !sets(extensions, &["size"])?;
            }
            entries.push(Entry {
                path: String::from_utf8_lossy(&entry.path_bytes()).into_owned(),
                kind,
                data,
                size,
                replaceable,
            });
        }
        if global_override {
            // Also for the files before it: a later one could get their name.
            for entry in &mut entries {
                entry.replaceable = false;
            }
        }
        Ok(Self { tar, entries })
    }

    pub fn path(&self, index: usize) -> &str {
        without_dot(&self.entries[index].path)
    }

    pub fn contents(&self, index: usize) -> &[u8] {
        &self.tar[self.entries[index].contents()]
    }

    /// The files in the archive, without folders and links.
    pub fn files(&self) -> impl Iterator<Item = usize> {
        (0..self.entries.len()).filter(|index| self.entries[*index].kind.is_file())
    }

    /// The file that `name` stands for: a path in the archive if it has a slash,
    /// otherwise the only file with that name in any folder.
    pub fn find(&self, name: &str) -> Result<usize> {
        let found: Vec<usize> = self
            .files()
            .filter(|index| {
                let path = self.path(*index);
                if name.contains('/') {
                    path == without_dot(name)
                } else {
                    path.rsplit('/').next() == Some(name)
                }
            })
            .collect();
        match found[..] {
            [index] if self.is_overwritten(index) => Err(Error::Sign(format!(
                "{} is there more than once, or in a folder that is a link too",
                self.path(index)
            ))),
            [index] if self.entries[index].replaceable => Ok(index),
            [index] => Err(Error::Sign(format!(
                "{} is stored in a way that cannot be changed (sparse, larger than 8 GB, or with a name or size from a global header)",
                self.path(index)
            ))),
            [] => {
                let files: Vec<_> = self.files().map(|index| self.path(index)).collect();
                Err(Error::Sign(format!(
                    "{name} is missing. The archive has these files: {}",
                    shortened(&files)
                )))
            }
            _ => {
                let files: Vec<_> = found.iter().map(|index| self.path(*index)).collect();
                Err(Error::Sign(format!(
                    "{name} is there more than once: {}. Name its path in the archive, \
                     with ./ in front if it is in no folder",
                    shortened(&files)
                )))
            }
        }
    }

    /// Whether another entry takes the place of this file when the archive is
    /// unpacked: one with the same path, or a link in place of one of its folders.
    fn is_overwritten(&self, index: usize) -> bool {
        let parts = |index: usize| -> Vec<&str> {
            let path = self.entries[index].path.split('/');
            path.filter(|part| !matches!(*part, "" | ".")).collect()
        };
        let file = parts(index);
        (0..self.entries.len())
            .filter(|other| *other != index)
            .filter(|other| self.entries[*other].kind != EntryType::XGlobalHeader)
            .any(|other| {
                let path = parts(other);
                path == file || (!self.entries[other].kind.is_dir() && file.starts_with(&path))
            })
    }

    /// A finished `.tar.gz` with other contents for some files. The same archive
    /// and contents always give the same bytes.
    pub fn replace(&self, changes: &BTreeMap<usize, Vec<u8>>) -> Result<Vec<u8>> {
        let mut out = GzBuilder::new()
            .mtime(0)
            .write(Vec::new(), Compression::best());
        let mut copied = 0;
        for (index, contents) in changes {
            let entry = &self.entries[*index];
            if contents.len() > MAX_SIZE {
                return Err(Error::Sign(format!("{} is too large", entry.path)));
            }
            out.write_all(&self.tar[copied..entry.header().start])?;
            out.write_all(&header_with_size(&self.tar[entry.header()], contents.len()))?;
            out.write_all(contents)?;
            let padding = contents.len().next_multiple_of(BLOCK) - contents.len();
            out.write_all(&[0; BLOCK][..padding])?;
            copied = entry.end();
        }
        out.write_all(&self.tar[copied..])?;
        Ok(out.finish()?)
    }

    /// Compare a finished archive with this one. Only the contents of `changes`
    /// may be different, and they have to be the expected ones.
    pub fn check_changes(&self, new: &Self, changes: &BTreeMap<usize, Vec<u8>>) -> Result<()> {
        let changed = |what: &str| {
            Err(Error::Sign(format!(
                "{what} changed while packing the archive again. This is a bug in communique"
            )))
        };
        if self.entries.len() != new.entries.len() {
            return changed("the number of files");
        }
        let (mut end, mut new_end) = (0, 0);
        for (index, (old, new_entry)) in self.entries.iter().zip(&new.entries).enumerate() {
            // Long names and other attributes are stored in front of the header.
            let same_attributes = self.tar[end..old.header().start]
                == new.tar[new_end..new_entry.header().start]
                && old.path == new_entry.path
                && old.kind == new_entry.kind;
            let same = match changes.get(&index) {
                Some(contents) => {
                    without_size(&self.tar[old.header()])
                        == without_size(&new.tar[new_entry.header()])
                        && new.contents(index) == contents
                }
                None => {
                    self.tar[old.header().start..old.end()]
                        == new.tar[new_entry.header().start..new_entry.end()]
                }
            };
            if !same_attributes || !same {
                return changed(&old.path);
            }
            (end, new_end) = (old.end(), new_entry.end());
        }
        if self.tar[end..] != new.tar[new_end..] {
            return changed("the end of the archive");
        }
        Ok(())
    }
}

/// Whether attributes in front of a file replace one of these parts of its header.
/// Those of a sparse file always do.
fn sets(extensions: tar::PaxExtensions, names: &[&str]) -> std::io::Result<bool> {
    let mut found = false;
    for extension in extensions {
        let key = extension?.key_bytes();
        found |= names.iter().any(|name| key == name.as_bytes()) || key.starts_with(b"GNU.sparse.");
    }
    Ok(found)
}

fn without_dot(path: &str) -> &str {
    path.strip_prefix("./").unwrap_or(path)
}

fn shortened(files: &[&str]) -> String {
    const SHOWN: usize = 20;
    let mut text = files[..files.len().min(SHOWN)].join(", ");
    if files.len() > SHOWN {
        text.push_str(&format!(" and {} more", files.len() - SHOWN));
    }
    if text.is_empty() {
        text.push_str("none");
    }
    text
}

fn header_with_size(header: &[u8], size: usize) -> Vec<u8> {
    let mut header = header.to_vec();
    header[SIZE].copy_from_slice(format!("{size:011o}\0").as_bytes());
    // The checksum counts itself as spaces.
    header[CHECKSUM].fill(b' ');
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[CHECKSUM].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    header
}

fn without_size(header: &[u8]) -> Vec<u8> {
    let mut header = header.to_vec();
    header[SIZE].fill(0);
    header[CHECKSUM].fill(0);
    header
}

/// Whether these are the contents of a macOS program or library, also of one for
/// several processors.
pub fn is_macho(contents: &[u8]) -> bool {
    let word = |at: usize| {
        contents
            .get(at..at + 4)
            .map(|bytes| u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    };
    match word(0) {
        Some(0xfeed_face | 0xfeed_facf | 0xcefa_edfe | 0xcffa_edfe | 0xcafe_babf) => true,
        // Java classes start the same way. There the next number is the version of
        // Java, 45 or more, and here it is the number of processors.
        Some(0xcafe_babe) => word(4).is_some_and(|count| count < 45),
        _ => false,
    }
}
