//! Shared adversarial PNG fixtures. Never inflate metadata while authoring tests.
pub(crate) fn chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 12);
    append_chunk(&mut out, kind, payload);
    out
}

pub(crate) fn append_chunk(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    let crc = fixture_crc(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

// Keep the fixture checksum independent of the production CRC library.
pub(crate) fn fixture_crc(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

#[test]
fn png_crc_matches_iend_and_checks_cancellation_at_64_kib() {
    assert_eq!(super::crc32(b"IEND", &|| false).unwrap(), 0xae42_6082);
    let bytes = vec![0x5a; (64 << 10) + 1];
    assert_eq!(
        super::crc32(&bytes, &|| false).unwrap(),
        fixture_crc(&bytes)
    );
    let calls = std::cell::Cell::new(0);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() == 2
    };
    let err = super::crc32(&bytes, &cancelled).unwrap_err();
    assert_eq!(err.to_string(), "operation cancelled");
}

pub(crate) fn with_metadata(png: &[u8], metadata: &[Vec<u8>]) -> Vec<u8> {
    assert_eq!(&png[12..16], b"IHDR");
    let mut out = png[..33].to_vec();
    for bytes in metadata {
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(&png[33..]);
    out
}

/// A small fixed-Huffman zlib stream that expands to `len` zero bytes.
/// This creates the 40 MiB metadata bomb without allocating its inflated form
/// or adding compression dependencies to the asset crate.
pub(crate) fn compressed_zeroes(len: usize) -> Vec<u8> {
    struct Bits {
        bytes: Vec<u8>,
        bits: u32,
        count: u32,
    }
    impl Bits {
        fn put(&mut self, bits: u32, count: u32) {
            self.bits |= bits << self.count;
            self.count += count;
            while self.count >= 8 {
                self.bytes.push(self.bits as u8);
                self.bits >>= 8;
                self.count -= 8;
            }
        }
        fn symbol(&mut self, symbol: u32) {
            let (code, count) = match symbol {
                0..=143 => (0x30 + symbol, 8),
                144..=255 => (0x190 + symbol - 144, 9),
                256..=279 => (symbol - 256, 7),
                280..=287 => (0xc0 + symbol - 280, 8),
                _ => unreachable!(),
            };
            self.put(code.reverse_bits() >> (32 - count), count);
        }
    }
    let mut bits = Bits {
        bytes: vec![0x78, 0x01],
        bits: 0,
        count: 0,
    };
    bits.put(0b011, 3); // final, fixed-Huffman block
    if len != 0 {
        bits.symbol(0);
        let mut left = len - 1;
        while left >= 258 {
            bits.symbol(285); // length 258
            bits.put(0, 5); // distance 1
            left -= 258;
        }
        for _ in 0..left {
            bits.symbol(0);
        }
    }
    bits.symbol(256);
    if bits.count != 0 {
        bits.bytes.push(bits.bits as u8);
    }
    let adler = (((len % 65521) as u32) << 16) | 1;
    bits.bytes.extend_from_slice(&adler.to_be_bytes());
    bits.bytes
}

pub(crate) fn metadata_bomb() -> Vec<Vec<u8>> {
    let compressed = compressed_zeroes(40 << 20);
    let mut iccp = b"profile\0\0".to_vec();
    iccp.extend_from_slice(&compressed);
    let mut ztxt = b"comment\0\0".to_vec();
    ztxt.extend_from_slice(&compressed);
    let mut itxt = b"comment\0\x01\0\0\0".to_vec();
    itxt.extend_from_slice(&compressed);
    vec![
        chunk(b"iCCP", &iccp),
        chunk(b"zTXt", &ztxt),
        chunk(b"iTXt", &itxt),
    ]
}

pub(crate) fn zlib_stored(bytes: &[u8]) -> Vec<u8> {
    assert!(bytes.len() <= 65535);
    let len = bytes.len() as u16;
    let mut out = vec![0x78, 0x01, 1];
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(bytes);
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

pub(crate) fn custom_png(
    width: u32,
    depth: u8,
    color: u8,
    interlace: u8,
    extra: &[Vec<u8>],
    row: &[u8],
) -> Vec<u8> {
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&1u32.to_be_bytes());
    header.extend_from_slice(&[depth, color, 0, 0, interlace]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    out.extend_from_slice(&chunk(b"IHDR", &header));
    for bytes in extra {
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(&chunk(b"IDAT", &zlib_stored(row)));
    out.extend_from_slice(&chunk(b"IEND", &[]));
    out
}
