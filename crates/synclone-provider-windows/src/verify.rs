//! Checking content Windows asked for while it streams (D-067): with
//! progressive hydration a program reads a file's first bytes before the
//! rest is here, so the last bytes are held back until all of it has
//! matched what Synclone knows of the cloud's file.

use md5::Digest as _;

/// The hashes rclone reports that can be made from the bytes as they pass,
/// with rclone's names; hex, lower case, as rclone writes them.
pub(crate) enum Hasher {
    Md5(md5::Md5),
    Sha1(sha1::Sha1),
    Sha256(sha2::Sha256),
    QuickXor(QuickXor),
}

impl Hasher {
    /// `None` for a hash type that cannot be made here.
    pub fn new(kind: &str) -> Option<Self> {
        Some(match kind.to_ascii_lowercase().as_str() {
            "md5" => Self::Md5(md5::Md5::new()),
            "sha1" => Self::Sha1(sha1::Sha1::new()),
            "sha256" => Self::Sha256(sha2::Sha256::new()),
            "quickxor" => Self::QuickXor(QuickXor::default()),
            _ => return None,
        })
    }

    pub fn update(&mut self, b: &[u8]) {
        match self {
            Self::Md5(h) => h.update(b),
            Self::Sha1(h) => h.update(b),
            Self::Sha256(h) => h.update(b),
            Self::QuickXor(h) => h.update(b),
        }
    }

    pub fn hex(self) -> String {
        let bytes: Vec<u8> = match self {
            Self::Md5(h) => h.finalize().to_vec(),
            Self::Sha1(h) => h.finalize().to_vec(),
            Self::Sha256(h) => h.finalize().to_vec(),
            Self::QuickXor(h) => h.finalize().to_vec(),
        };
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Microsoft's QuickXorHash (OneDrive's hash): 160 bits, each byte XORed in
/// 11 bits further on, the length XORed into the last 8 bytes. Follows the
/// published reference implementation.
#[derive(Default)]
pub(crate) struct QuickXor {
    data: [u64; 3],
    shift_so_far: usize,
    length: u64,
}

impl QuickXor {
    const WIDTH: usize = 160;
    const SHIFT: usize = 11;

    pub fn update(&mut self, a: &[u8]) {
        let mut index = self.shift_so_far / 64;
        let mut offset = self.shift_so_far % 64;
        let iterations = a.len().min(Self::WIDTH);
        for i in 0..iterations {
            let last = index == self.data.len() - 1;
            let bits = if last { 32 } else { 64 };
            if offset <= bits - 8 {
                for j in (i..a.len()).step_by(Self::WIDTH) {
                    self.data[index] ^= (a[j] as u64) << offset;
                }
            } else {
                let index2 = if last { 0 } else { index + 1 };
                let low = bits - offset;
                let mut x = 0u8;
                for j in (i..a.len()).step_by(Self::WIDTH) {
                    x ^= a[j];
                }
                self.data[index] ^= (x as u64) << offset;
                self.data[index2] ^= (x as u64) >> low;
            }
            offset += Self::SHIFT;
            while offset >= bits {
                index = if last { 0 } else { index + 1 };
                offset -= bits;
            }
        }
        self.shift_so_far = (self.shift_so_far + Self::SHIFT * (a.len() % Self::WIDTH)) % Self::WIDTH;
        self.length += a.len() as u64;
    }

    pub fn finalize(self) -> [u8; 20] {
        let mut out = [0u8; 20];
        out[..8].copy_from_slice(&self.data[0].to_le_bytes());
        out[8..16].copy_from_slice(&self.data[1].to_le_bytes());
        out[16..].copy_from_slice(&self.data[2].to_le_bytes()[..4]);
        for (i, b) in self.length.to_le_bytes().iter().enumerate() {
            out[12 + i] ^= b;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(kind: &str, parts: &[&[u8]]) -> String {
        let mut h = Hasher::new(kind).unwrap();
        for p in parts {
            h.update(p);
        }
        h.hex()
    }

    #[test]
    fn the_common_hashes() {
        assert_eq!(hex("md5", &[b"abc"]), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(hex("SHA1", &[b"a", b"bc"]), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            hex("sha256", &[b"abc"]),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(Hasher::new("dropbox").is_none());
    }

    /// Values rclone itself gives (`rclone hashsum quickxor`), for the
    /// same content fed whole and in uneven pieces.
    #[test]
    fn quickxor_matches_rclone() {
        let body: Vec<u8> = (0..1_000_003u32).map(|i| (i % 251) as u8).collect();
        for (content, want) in QUICKXOR_VECTORS.iter().map(|(n, w)| (&body[..*n], *w)) {
            assert_eq!(hex("quickxor", &[content]), want, "{} bytes", content.len());
            let pieces: Vec<&[u8]> = content.chunks(157).collect();
            assert_eq!(hex("quickxor", &pieces), want, "{} bytes in pieces", content.len());
            let (a, b) = content.split_at(content.len() / 3);
            assert_eq!(hex("quickxor", &[a, b]), want, "{} bytes in two", content.len());
        }
    }

    /// (length of the prefix of `i % 251`, rclone's quickxor).
    const QUICKXOR_VECTORS: &[(usize, &str)] = &[
        (0, "0000000000000000000000000000000000000000"),
        (1, "0000000000000000000000000100000000000000"),
        (3, "0008800000000000000000000300000000000000"),
        (20, "e00990888644a60218e000085c800216c0800638"),
        (159, "ffe1062e59d08b4755b393849275a1127cf9221d"),
        (160, "ffe1062e59d08b4755b39384ad75a1127cf9c20e"),
        (161, "5fe1062e59d08b4755b39384ac75a1127cf9c20e"),
        (1000, "29ba617290a89576f5ff75a6f79d2f533797d5eb"),
        (65536, "41707991637dddcc5db33165c9c8f4007793eb74"),
        (1_000_003, "0d59ba0d912d5abdd51c93e5179b5b2d70705747"),
    ];
}
