//! Own independent vectors assembled at the bit level from ODA §2.
use mini_fem_dwg_reader::{bits::BitReader, detect_version, read, ErrorKind, Limits, Version};

#[derive(Default)]
struct Stream {
    bytes: Vec<u8>,
    len: usize,
}
impl Stream {
    fn put(&mut self, value: u64, count: usize) {
        for i in (0..count).rev() {
            if self.len % 8 == 0 {
                self.bytes.push(0);
            }
            if (value >> i) & 1 != 0 {
                *self.bytes.last_mut().unwrap() |= 1 << (7 - self.len % 8);
            }
            self.len += 1;
        }
    }
    fn bytes(&mut self, values: &[u8]) {
        for b in values {
            self.put(u64::from(*b), 8);
        }
    }
}

#[test]
fn unaligned_reads_and_eof_are_bounded() {
    let mut r = BitReader::new(&[0b1010_0110, 0b0101_1010]).unwrap();
    assert_eq!(r.bits(3).unwrap(), 5);
    assert_eq!(r.byte().unwrap(), 0b0011_0010);
    assert_eq!(r.position(), 11);
    assert_eq!(r.byte().unwrap_err().kind, ErrorKind::UnexpectedEof);
    assert_eq!(r.position(), 11);
    assert!(r.bits(65).is_err());
    assert!(r.skip(usize::MAX).is_err());
}

#[test]
fn bitshort_bitlong_and_bitdouble_forms() {
    let mut s = Stream::default();
    for (opcode, bytes) in [(0, &[1, 1][..]), (1, &[15][..]), (2, &[][..]), (3, &[][..])] {
        s.put(opcode, 2);
        s.bytes(bytes);
    }
    s.put(0, 2);
    s.bytes(&0x1234_5678u32.to_le_bytes());
    s.put(1, 2);
    s.bytes(&[23]);
    s.put(2, 2);
    s.put(0, 2);
    s.bytes(&(-7.25f64).to_le_bytes());
    s.put(1, 2);
    s.put(2, 2);
    s.put(3, 2);
    let mut r = BitReader::new(&s.bytes).unwrap();
    for n in [257, 15, 0, 256] {
        assert_eq!(r.bit_short().unwrap(), n);
    }
    for n in [0x1234_5678, 23, 0] {
        assert_eq!(r.bit_long().unwrap(), n);
    }
    for x in [-7.25, 1.0, 0.0] {
        assert_eq!(r.bit_double().unwrap(), x);
    }
    assert_eq!(r.bit_double().unwrap_err().kind, ErrorKind::InvalidEncoding);
    assert!(BitReader::new(&[0xc0]).unwrap().bit_long().is_err());
}

#[test]
fn double_default_patches_follow_byte_order() {
    let default = f64::from_le_bytes([1, 2, 3, 4, 5, 6, 0xf0, 0x3f]);
    let mut s = Stream::default();
    s.put(0, 2);
    s.put(1, 2);
    s.bytes(&[9, 10, 11, 12]);
    s.put(2, 2);
    s.bytes(&[13, 14, 15, 16, 17, 18]);
    s.put(3, 2);
    s.bytes(&(-25.5f64).to_le_bytes());
    let mut r = BitReader::new(&s.bytes).unwrap();
    assert_eq!(
        r.default_double(default).unwrap().to_le_bytes(),
        default.to_le_bytes()
    );
    assert_eq!(
        r.default_double(default).unwrap().to_le_bytes(),
        [9, 10, 11, 12, 5, 6, 0xf0, 0x3f]
    );
    assert_eq!(
        r.default_double(default).unwrap().to_le_bytes(),
        [15, 16, 17, 18, 13, 14, 0xf0, 0x3f]
    );
    assert_eq!(r.default_double(default).unwrap(), -25.5);
    assert!(r.default_double(f64::NAN).is_err());
}

#[test]
fn modular_numbers_have_distinct_signed_and_unsigned_endings() {
    assert_eq!(
        BitReader::new(&[0x82, 0x24])
            .unwrap()
            .modular_signed()
            .unwrap(),
        4610
    );
    assert_eq!(
        BitReader::new(&[0x85, 0x4b])
            .unwrap()
            .modular_signed()
            .unwrap(),
        -1413
    );
    assert_eq!(
        BitReader::new(&[0x85, 0x4b])
            .unwrap()
            .modular_unsigned()
            .unwrap(),
        9605
    );
    assert_eq!(
        BitReader::new(&[0x31, 0xf4, 0x8d, 0])
            .unwrap()
            .modular_short()
            .unwrap(),
        4_650_033
    );
    assert!(BitReader::new(&[0x80; 11])
        .unwrap()
        .modular_unsigned()
        .is_err());
    assert!(BitReader::new(&[0xff; 4]).unwrap().modular_short().is_err());
}

#[test]
fn handles_are_big_endian_and_relative_arithmetic_is_checked() {
    let mut r = BitReader::new(&[0x52, 0x05, 0xe7, 0x60, 0x80, 0xa1, 0x05, 0xc1, 0x07]).unwrap();
    assert_eq!(r.handle().unwrap().resolve(0).unwrap(), 0x5e7);
    assert_eq!(r.handle().unwrap().resolve(100).unwrap(), 101);
    assert_eq!(r.handle().unwrap().resolve(100).unwrap(), 99);
    assert_eq!(r.handle().unwrap().resolve(100).unwrap(), 105);
    assert_eq!(r.handle().unwrap().resolve(100).unwrap(), 93);
    assert!(BitReader::new(&[0x60])
        .unwrap()
        .handle()
        .unwrap()
        .resolve(u64::MAX)
        .is_err());
    assert!(BitReader::new(&[0x80])
        .unwrap()
        .handle()
        .unwrap()
        .resolve(0)
        .is_err());
    assert!(BitReader::new(&[0x59]).unwrap().handle().is_err());
}

#[test]
fn versions_are_not_support_claims() {
    for (signature, version) in [
        (b"AC1012", Version::R13),
        (b"AC1014", Version::R14),
        (b"AC1018", Version::R2004),
        (b"AC1021", Version::R2007),
        (b"AC1024", Version::R2010),
        (b"AC1027", Version::R2013),
        (b"AC1032", Version::R2018),
    ] {
        assert_eq!(detect_version(signature).unwrap(), version);
        assert_eq!(
            read(signature, &Limits::default()).unwrap_err().kind,
            ErrorKind::UnsupportedVersion
        );
    }
    assert_eq!(detect_version(b"AC1015").unwrap(), Version::R2000);
}

#[test]
fn limits_and_bad_inputs() {
    assert_eq!(
        read(&[], &Limits::default()).unwrap_err().kind,
        ErrorKind::UnexpectedEof
    );
    let limits = Limits {
        max_file_bytes: 5,
        ..Limits::default()
    };
    assert_eq!(
        read(b"AC1015", &limits).unwrap_err().kind,
        ErrorKind::LimitExceeded
    );
    assert_eq!(
        read(b"AC1015", &Limits::default()).unwrap_err().kind,
        ErrorKind::UnexpectedEof
    );
    assert_eq!(
        read(b"AC1999", &Limits::default()).unwrap_err().kind,
        ErrorKind::UnsupportedVersion
    );
}
