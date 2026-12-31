//! How SSH writes numbers and strings. Everything that is read here comes from a program that may lie.

/// Reads one value after the other, and gives nothing as soon as something is missing.
#[derive(Clone, Copy)]
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader(bytes)
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    pub fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    pub fn number(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn string(&mut self) -> Option<&'a [u8]> {
        let count = self.number()?;
        self.take(count as usize)
    }

    pub fn text(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.string()?).ok()
    }

    /// A number of any length without the zeros in front.
    pub fn large(&mut self) -> Option<&'a [u8]> {
        let bytes = self.string()?;
        let zeros = bytes.iter().take_while(|b| **b == 0).count();
        Some(&bytes[zeros..])
    }

    pub fn rest(&self) -> &'a [u8] {
        self.0
    }

    pub fn done(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn byte(mut self, byte: u8) -> Writer {
        self.0.push(byte);
        self
    }

    pub fn number(mut self, number: u32) -> Writer {
        self.0.extend(number.to_be_bytes());
        self
    }

    pub fn string(self, bytes: &[u8]) -> Writer {
        let mut all = self.number(bytes.len() as u32);
        all.0.extend(bytes);
        all
    }

    /// A number of any length. One zero in front says that it isn't negative.
    pub fn large(self, bytes: &[u8]) -> Writer {
        let zeros = bytes.iter().take_while(|b| **b == 0).count();
        let bytes = &bytes[zeros..];
        if bytes.first().is_some_and(|b| b & 0x80 != 0) {
            let mut all = self.number(bytes.len() as u32 + 1).byte(0);
            all.0.extend(bytes);
            all
        } else {
            self.string(bytes)
        }
    }
}
