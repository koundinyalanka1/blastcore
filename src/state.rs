//! Versioned little-endian save-state encoding shared by every system.

pub struct StateWriter {
    pub buf: Vec<u8>,
}

impl Default for StateWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl StateWriter {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    pub fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }
    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    pub fn i32(&mut self, v: i32) {
        self.u32(v as u32);
    }
    pub fn bytes(&mut self, v: &[u8]) {
        self.u32(v.len() as u32);
        self.buf.extend_from_slice(v);
    }
    pub fn u16s(&mut self, v: &[u16]) {
        self.u32(v.len() as u32);
        for x in v {
            self.u16(*x);
        }
    }
}

/// Reader that never panics: reads past the end yield zeros and set `bad`.
pub struct StateReader<'a> {
    data: &'a [u8],
    pos: usize,
    pub bad: bool,
}

impl<'a> StateReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bad: false,
        }
    }
    fn take(&mut self, n: usize) -> &'a [u8] {
        if n > self.data.len() - self.pos {
            self.bad = true;
            self.pos = self.data.len();
            return &[];
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        s
    }
    fn arr<const K: usize>(&mut self) -> [u8; K] {
        let s = self.take(K);
        let mut a = [0; K];
        if s.len() == K {
            a.copy_from_slice(s);
        }
        a
    }
    pub fn u8(&mut self) -> u8 {
        self.arr::<1>()[0]
    }
    pub fn bool(&mut self) -> bool {
        self.u8() != 0
    }
    pub fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.arr())
    }
    pub fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.arr())
    }
    pub fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.arr())
    }
    pub fn i32(&mut self) -> i32 {
        self.u32() as i32
    }
    /// Borrow a length-prefixed block until validation is complete. On a
    /// length mismatch or truncation, return an empty slice and mark it bad.
    pub(crate) fn bytes_exact(&mut self, expected: usize) -> &'a [u8] {
        let n = self.u32() as usize;
        if n != expected {
            self.bad = true;
            return &[];
        }
        self.take(n)
    }
    /// Read a length-prefixed byte block into `dst`; a size mismatch marks the state bad.
    pub fn bytes_into(&mut self, dst: &mut [u8]) {
        let s = self.bytes_exact(dst.len());
        if s.len() == dst.len() {
            dst.copy_from_slice(s);
        }
    }
    pub fn bytes_vec(&mut self) -> Vec<u8> {
        let n = self.u32() as usize;
        self.take(n).to_vec()
    }
    pub fn u16s_into(&mut self, dst: &mut [u16]) {
        let n = self.u32() as usize;
        if n != dst.len() {
            self.bad = true;
            return;
        }
        for x in dst.iter_mut() {
            *x = self.u16();
        }
    }
    pub fn at_end(&self) -> bool {
        self.pos == self.data.len()
    }
    pub fn trailing_zero(&self) -> bool {
        self.data[self.pos..].iter().all(|&b| b == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_blocks_reject_wrong_sizes_and_truncation() {
        let data = [2, 0, 0, 0, 7, 9, 0, 0, 0, 0];
        let mut r = StateReader::new(&data);
        let block = r.bytes_exact(2);
        assert!(r.bytes_exact(0).is_empty());
        assert!(!r.bad && r.at_end());
        assert_eq!(block, &[7, 9]);
        assert_eq!(block.as_ptr(), data[4..].as_ptr());
        for (input, length) in [(&data[..5], 2), (&data[..], 3), (&data[..3], 0)] {
            let mut r = StateReader::new(input);
            assert!(r.bytes_exact(length).is_empty());
            assert!(r.bad);
        }
    }

    #[test]
    fn malformed_huge_length_marks_reader_bad_without_overflow() {
        let mut w = StateWriter::new();
        w.u32(u32::MAX);
        let mut r = StateReader::new(&w.buf);
        assert!(r.bytes_vec().is_empty());
        assert!(r.bad && r.at_end());
    }
}
