// Codes are Exp-Golomb style: zeros telling the length, then the number itself.

/// A number that is no code of a valid stream.
const LONGEST: u32 = 20;

#[derive(Debug)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    bit: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Symbol {
    /// So many coefficients are zero.
    Zeros(u32),
    Value(i16),
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, bit: 0 }
    }

    // At least the next 57 bits; past the end there are only ones, which read as zeros.
    fn window(&self) -> u64 {
        let start = (self.bit / 8).min(self.data.len());
        let rest = &self.data[start..];
        let word = if let Some(bytes) = rest.first_chunk::<8>() {
            u64::from_be_bytes(*bytes)
        } else {
            let mut bytes = [0xFF; 8];
            bytes[..rest.len()].copy_from_slice(rest);
            u64::from_be_bytes(bytes)
        };
        word << (self.bit % 8)
    }

    // The number at the start of `window` and how many bits it takes.
    fn number(window: u64) -> Option<(u32, usize)> {
        let zeros = window.leading_zeros();
        if zeros > LONGEST {
            return None;
        }
        let length = 2 * zeros + 1;
        let number = u32::try_from(window >> (64 - length)).ok()?;
        Some((number, length as usize))
    }

    pub(crate) fn symbol(&mut self) -> Option<Symbol> {
        let window = self.window();
        if window >> 63 == 1 {
            let (run, length) = Self::number(window << 1)?;
            self.bit += 1 + length;
            return Some(Symbol::Zeros(run));
        }
        let (number, length) = Self::number(window)?;
        self.bit += length;
        signed(number).map(Symbol::Value)
    }

    /// A difference between two blocks' averages.
    pub(crate) fn difference(&mut self) -> Option<i16> {
        let window = self.window();
        if window >> 63 == 1 {
            self.bit += 2;
            return Some(0);
        }
        let (number, length) = Self::number(window)?;
        self.bit += length;
        signed(number)
    }

    pub(crate) fn align(&mut self) {
        self.bit = self.bit.next_multiple_of(8);
    }
}

fn signed(number: u32) -> Option<i16> {
    let magnitude = i32::try_from(number / 2).ok()?;
    let value = if number % 2 == 1 {
        magnitude
    } else {
        -magnitude
    };
    i16::try_from(value).ok()
}

#[derive(Debug, Default)]
pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    pending: u64,
    used: u32,
}

impl Writer {
    fn put(&mut self, bits: u64, count: u32) {
        self.pending = self.pending << count | bits;
        self.used += count;
        if self.used >= 32 {
            self.used -= 32;
            #[expect(clippy::cast_possible_truncation, reason = "takes the next 32 bits")]
            let word = (self.pending >> self.used) as u32;
            self.bytes.extend_from_slice(&word.to_be_bytes());
        }
    }

    fn number(&mut self, number: u32) {
        self.put(u64::from(number), 2 * number.ilog2() + 1);
    }

    pub(crate) fn zeros(&mut self, run: u32) {
        if run > 0 {
            self.put(1, 1);
            self.number(run);
        }
    }

    /// `value` must not be zero.
    pub(crate) fn value(&mut self, value: i16) {
        self.number(2 * u32::from(value.unsigned_abs()) + u32::from(value > 0));
    }

    pub(crate) fn difference(&mut self, value: i16) {
        if value == 0 {
            self.put(3, 2);
        } else {
            self.value(value);
        }
    }

    /// Fills the last byte up with zeros.
    pub(crate) fn align(&mut self) {
        let left = self.used.div_ceil(8);
        if left > 0 {
            #[expect(clippy::cast_possible_truncation, reason = "takes the last bits")]
            let word = (self.pending << (32 - self.used)) as u32;
            self.bytes
                .extend_from_slice(&word.to_be_bytes()[..left as usize]);
        }
        (self.pending, self.used) = (0, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::{Reader, Symbol, Writer};

    #[test]
    fn codes_read_back_as_written() {
        let values = [1, -1, 2, -2, 3, 100, -1000, 4095, i16::MAX, -i16::MAX];
        let runs = [1, 2, 3, 63, 64, 65, 122_880];
        let mut writer = Writer::default();
        for value in values {
            writer.value(value);
            writer.difference(0);
            writer.difference(value);
        }
        writer.align();
        for run in runs {
            writer.zeros(run);
        }
        writer.align();
        let mut reader = Reader::new(&writer.bytes);
        for value in values {
            assert_eq!(reader.symbol(), Some(Symbol::Value(value)));
            assert_eq!(reader.difference(), Some(0));
            assert_eq!(reader.difference(), Some(value));
        }
        reader.align();
        for run in runs {
            assert_eq!(reader.symbol(), Some(Symbol::Zeros(run)));
        }
        reader.align();
        assert_eq!(reader.bit, writer.bytes.len() * 8);
    }

    #[test]
    fn the_shortest_codes_are_the_published_ones() {
        let mut writer = Writer::default();
        writer.value(-1);
        writer.value(1);
        writer.zeros(1);
        writer.zeros(2);
        writer.align();
        assert_eq!(writer.bytes, [0b0100_1111, 0b1010_0000]);
    }

    #[test]
    fn reading_past_the_end_gives_zeros_and_long_codes_are_refused() {
        assert_eq!(Reader::new(&[]).symbol(), Some(Symbol::Zeros(1)));
        assert_eq!(Reader::new(&[0; 8]).symbol(), None);
        assert_eq!(Reader::new(&[0; 8]).difference(), None);
    }
}
