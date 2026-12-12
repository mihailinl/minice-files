//! Paths in the JSON that crosses the process boundary, byte for byte: percent-encoded strings (`%` and every byte
//! that is not printable ASCII), so a non-UTF-8 name reaches the dialog and comes back unchanged.
//! `#[serde(with = "rawpath::one" | "rawpath::opt" | "rawpath::vec")]`.
use percent_encoding::{AsciiSet, CONTROLS};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const SET: &AsciiSet = &CONTROLS.add(b'%');

pub fn encode(p: &Path) -> String {
    percent_encoding::percent_encode(p.as_os_str().as_bytes(), SET).to_string()
}

pub fn decode(s: &str) -> PathBuf {
    PathBuf::from(OsString::from_vec(percent_encoding::percent_decode_str(s).collect()))
}

pub mod one {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::path::PathBuf;
    #[allow(clippy::ptr_arg)] // serde's `with` hands over the field's own type
    pub fn serialize<S: Serializer>(p: &PathBuf, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::encode(p))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
        Ok(super::decode(&String::deserialize(d)?))
    }
}

pub mod opt {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::path::PathBuf;
    pub fn serialize<S: Serializer>(p: &Option<PathBuf>, s: S) -> Result<S::Ok, S::Error> {
        p.as_deref().map(super::encode).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<String>::deserialize(d)?.map(|s| super::decode(&s)))
    }
}

pub mod vec {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::path::PathBuf;
    pub fn serialize<S: Serializer>(p: &[PathBuf], s: S) -> Result<S::Ok, S::Error> {
        p.iter().map(|p| super::encode(p)).collect::<Vec<_>>().serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<PathBuf>, D::Error> {
        Ok(Vec::<String>::deserialize(d)?.iter().map(|s| super::decode(s)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_round_trip() {
        for raw in [&b"/a b/%41/caf\xe9"[..], b"plain", b"\xff\xfe", b"tab\there"] {
            let p = PathBuf::from(OsString::from_vec(raw.to_vec()));
            assert_eq!(decode(&encode(&p)), p);
        }
        assert_eq!(encode(Path::new("/a b/%41")), "/a b/%2541", "printable ASCII stays readable, % is escaped");
    }
}
