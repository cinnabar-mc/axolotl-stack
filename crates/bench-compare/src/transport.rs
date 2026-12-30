use bytes::Bytes;

pub const SIZES: [usize; 4] = [32, 512, 4096, 65536];

pub fn payload(size: usize) -> Bytes {
    let mut bytes: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
    bytes[0] = 0xfe;
    Bytes::from(bytes)
}
