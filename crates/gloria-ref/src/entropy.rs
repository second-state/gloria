//! The Entropy interface with the random number generator of the operating system.

use std::io::Read;

use gloria::host::Entropy;

/// The random bytes of the operating system. On Unix it reads `/dev/urandom`: the kernel gives bytes from its
/// cryptographic generator there. This type uses only the standard library, so other systems have no source:
/// `new` gives an error there, and a host for such a system implements `Entropy` with the interface of its system.
pub struct OsEntropy {
    source: std::fs::File,
}

impl OsEntropy {
    /// Opens the source. The error says why the system gives no random bytes.
    pub fn new() -> std::io::Result<OsEntropy> {
        #[cfg(unix)]
        {
            Ok(OsEntropy { source: std::fs::File::open("/dev/urandom")? })
        }
        #[cfg(not(unix))]
        {
            Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "OsEntropy reads /dev/urandom, which only a Unix system has"))
        }
    }
}

impl Entropy for OsEntropy {
    fn fill(&mut self, bytes: &mut [u8]) {
        // A read of `/dev/urandom` does not fail on a system that works. A page must not run with bytes that
        // a script can predict, so an error stops the program.
        self.source.read_exact(bytes).expect("the operating system gives random bytes");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn two_reads_give_different_bytes() {
        let mut e = OsEntropy::new().unwrap();
        let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
        e.fill(&mut a);
        e.fill(&mut b);
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 32]);
    }
}
