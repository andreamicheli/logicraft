//! Writing bit fields, most significant bit first.

#[derive(Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    acc: u64,
    held: u32,
}

impl BitWriter {
    /// Appends the low `bits` (at most 32) bits of `value`.
    pub fn put(&mut self, value: u32, bits: u32) {
        let mask = (1u64 << bits) - 1;
        self.acc = (self.acc << bits) | (u64::from(value) & mask);
        self.held += bits;
        while self.held >= 8 {
            self.held -= 8;
            self.bytes.push((self.acc >> self.held) as u8);
        }
    }

    /// The bits written so far.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.bytes.len() * 8 + self.held as usize
    }

    /// The bytes, the last one filled up with zero bits.
    pub fn finish(mut self) -> Vec<u8> {
        if self.held > 0 {
            self.put(0, 8 - self.held);
        }
        self.bytes
    }
}
