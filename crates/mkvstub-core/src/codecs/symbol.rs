//! AV1's multi-symbol arithmetic encoder, the inverse of the decoder in the
//! AV1 specification's section 8.2.
//!
//! This is libaom's encoder (`aom_dsp/entenc.c`) in its classic form, with
//! output kept as 16-bit words so carries can be propagated at the end.
//! Probabilities are never adapted: the stub's frames disable CDF updates.

/// `EC_PROB_SHIFT`: the bits of probability precision dropped.
const PROB_SHIFT: u32 = 6;

/// `EC_MIN_PROB`: the probability every symbol is guaranteed.
const MIN_PROB: u32 = 4;

/// The total of a CDF: probabilities are in 32768ths.
const PROB_TOP: u32 = 1 << 15;

/// The encoder for one tile.
pub(crate) struct Encoder {
    low: u64,
    range: u32,
    /// Bits in `low` beyond those due to be written out, offset so that it
    /// crosses zero once a byte and a carry bit are ready.
    count: i32,
    /// Output bytes, each possibly carrying into the byte before.
    words: Vec<u16>,
}

impl Encoder {
    pub(crate) const fn new() -> Self {
        Self {
            low: 0,
            range: 0x8000,
            count: -9,
            words: Vec::new(),
        }
    }

    /// Encodes `symbol` with a CDF as the specification lists it: the
    /// cumulative probabilities of each symbol but the last, increasing.
    pub(crate) fn symbol(&mut self, symbol: usize, cdf: &[u16]) {
        let last = cdf.len();
        assert!(symbol <= last, "symbol {symbol} is outside its CDF");
        // The inverse CDF libaom stores: 32768 less the probability of
        // the symbols up to and including each.
        let inverse =
            |i: usize| cdf.get(i).map_or(0, |&p| PROB_TOP - u32::from(p));
        let scale = |f: u32| {
            ((self.range >> 8) * (f >> PROB_SHIFT)) >> (7 - PROB_SHIFT)
        };
        let remaining = u32::try_from(last - symbol).expect("CDFs are short");
        let v = scale(inverse(symbol)) + MIN_PROB * remaining;
        let (low, range) = if symbol == 0 {
            (self.low, self.range - v)
        } else {
            let u = scale(inverse(symbol - 1)) + MIN_PROB * (remaining + 1);
            (self.low + u64::from(self.range - u), u - v)
        };
        self.normalise(low, range);
    }

    /// Encodes a boolean whose probability of being 1 is `one` 32768ths.
    pub(crate) fn bool(&mut self, value: bool, one: u16) {
        let zero = u16::try_from(PROB_TOP - u32::from(one))
            .expect("a probability is under 32768");
        self.symbol(usize::from(value), &[zero]);
    }

    /// Shifts the range back to 16 bits, setting aside whole bytes of
    /// `low` as they're decided.
    fn normalise(&mut self, mut low: u64, range: u32) {
        let shift = range.leading_zeros() as i32 - 16;
        let mut count = self.count;
        let mut s = count + shift;
        if s >= 0 {
            count += 16;
            let mut mask = (1u64 << count) - 1;
            if s >= 8 {
                self.words.push(word(low >> count));
                low &= mask;
                count -= 8;
                mask >>= 8;
            }
            self.words.push(word(low >> count));
            s = count + shift - 24;
            low &= mask;
        }
        self.low = low << shift;
        self.range = range << shift;
        self.count = s;
    }

    /// Ends the tile: writes the fewest bits that decode as everything
    /// encoded whatever follows, then resolves carries.
    pub(crate) fn finish(mut self) -> Vec<u8> {
        let mut count = self.count;
        let mut s = count + 10;
        let mask = 0x3FFF;
        let mut end = ((self.low + mask) & !mask) | (mask + 1);
        if s > 0 {
            let mut rest = (1u64 << (count + 16)) - 1;
            loop {
                self.words.push(word(end >> (count + 16)));
                end &= rest;
                s -= 8;
                count -= 8;
                rest >>= 8;
                if s <= 0 {
                    break;
                }
            }
        }
        let mut bytes = vec![0; self.words.len()];
        let mut carry = 0;
        for (byte, &word) in bytes.iter_mut().zip(&self.words).rev() {
            carry += u32::from(word);
            *byte = carry as u8;
            carry >>= 8;
        }
        bytes
    }
}

/// An output byte with its carry bit.
fn word(value: u64) -> u16 {
    u16::try_from(value).expect("a byte and a carry")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The specification's symbol decoder (8.2.2 to 8.2.4), without CDF
    /// adaptation.
    struct Decoder<'a> {
        data: &'a [u8],
        position: usize,
        value: u32,
        range: u32,
        max_bits: i64,
    }

    impl<'a> Decoder<'a> {
        fn bits(&mut self, n: u32) -> u32 {
            (0..n).fold(0, |value, _| {
                let byte =
                    self.data.get(self.position / 8).copied().unwrap_or(0);
                let bit = (byte >> (7 - self.position % 8)) & 1;
                self.position += 1;
                value << 1 | u32::from(bit)
            })
        }

        /// `init_symbol`.
        fn new(data: &'a [u8]) -> Self {
            let size = data.len() as i64;
            let mut decoder = Self {
                data,
                position: 0,
                value: 0,
                range: 1 << 15,
                max_bits: 8 * size - 15,
            };
            let n = (8 * size).min(15) as u32;
            let buf = decoder.bits(n) << (15 - n);
            decoder.value = ((1 << 15) - 1) ^ buf;
            decoder
        }

        /// `read_symbol`.
        fn symbol(&mut self, cdf: &[u16]) -> usize {
            let n = cdf.len() + 1;
            let mut cur = self.range;
            let mut symbol = 0;
            let mut prev;
            loop {
                prev = cur;
                let f = PROB_TOP
                    - cdf.get(symbol).map_or(PROB_TOP, |&p| u32::from(p));
                cur = (((self.range >> 8) * (f >> PROB_SHIFT))
                    >> (7 - PROB_SHIFT))
                    + MIN_PROB * (n - symbol - 1) as u32;
                if self.value >= cur {
                    break;
                }
                symbol += 1;
            }
            self.range = prev - cur;
            self.value -= cur;
            let bits = 15 - (u32::BITS - 1 - self.range.leading_zeros());
            self.range <<= bits;
            let n = (bits as i64).min(self.max_bits.max(0)) as u32;
            let new = self.bits(n) << (bits - n);
            self.value = new ^ (((self.value + 1) << bits) - 1);
            self.max_bits -= i64::from(bits);
            symbol
        }

        /// `exit_symbol`: checks the trailing bit and the zero padding.
        fn exit(mut self) {
            assert!(self.max_bits >= -14);
            let trailing = self.position as i64 - (self.max_bits + 15).min(15);
            self.position += self.max_bits.max(0) as usize;
            assert_eq!(
                self.position,
                self.data.len() * 8,
                "padding ends the tile"
            );
            self.position = trailing as usize;
            assert_eq!(self.bits(1), 1, "trailing bit");
            while self.position < self.data.len() * 8 {
                assert_eq!(self.bits(1), 0, "padding");
            }
        }
    }

    /// A small deterministic pseudo-random sequence.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, below: u32) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            ((self.0 >> 33) % u64::from(below)) as u32
        }
    }

    /// A random CDF over 2 to 16 symbols, each at least 1/32768 likely.
    fn cdf(rng: &mut Lcg) -> Vec<u16> {
        let symbols = 2 + rng.next(15);
        let mut points: Vec<u16> = (1..symbols)
            .map(|_| 1 + rng.next(PROB_TOP - 1) as u16)
            .collect();
        points.sort_unstable();
        points.dedup();
        points
    }

    #[test]
    fn round_trips_through_the_specification_decoder() {
        let mut rng = Lcg(1);
        for length in [0, 1, 2, 5, 40, 1000] {
            for _ in 0..50 {
                let symbols: Vec<(Vec<u16>, usize)> = (0..length)
                    .map(|_| {
                        let cdf = cdf(&mut rng);
                        // Mostly the likeliest symbol, as in a real stream.
                        let symbol = if rng.next(4) == 0 {
                            rng.next(cdf.len() as u32 + 1) as usize
                        } else {
                            0
                        };
                        (cdf, symbol)
                    })
                    .collect();
                let mut encoder = Encoder::new();
                for (cdf, symbol) in &symbols {
                    encoder.symbol(*symbol, cdf);
                }
                let data = encoder.finish();
                let mut decoder = Decoder::new(&data);
                for (cdf, symbol) in &symbols {
                    assert_eq!(decoder.symbol(cdf), *symbol);
                }
                decoder.exit();
            }
        }
    }
}
