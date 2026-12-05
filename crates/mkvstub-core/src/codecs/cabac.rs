//! A CABAC arithmetic encoder, as specified by H.264 and H.265 (H.265
//! clause 9.3.4): decision, bypass and terminate bins, and the final flush.
//!
//! The tables were copied from ffmpeg's `libavcodec/cabac.c`, which stores
//! them interleaved; they're laid out here as in the standard.

use bitstream_io::{BigEndian, BitWrite, BitWriter};

/// `rangeTabLps[pStateIdx][qRangeIdx]` (H.265 table 9-52).
const RANGE_TAB_LPS: [[u8; 4]; 64] = [
    [128, 176, 208, 240],
    [128, 167, 197, 227],
    [128, 158, 187, 216],
    [123, 150, 178, 205],
    [116, 142, 169, 195],
    [111, 135, 160, 185],
    [105, 128, 152, 175],
    [100, 122, 144, 166],
    [95, 116, 137, 158],
    [90, 110, 130, 150],
    [85, 104, 123, 142],
    [81, 99, 117, 135],
    [77, 94, 111, 128],
    [73, 89, 105, 122],
    [69, 85, 100, 116],
    [66, 80, 95, 110],
    [62, 76, 90, 104],
    [59, 72, 86, 99],
    [56, 69, 81, 94],
    [53, 65, 77, 89],
    [51, 62, 73, 85],
    [48, 59, 69, 80],
    [46, 56, 66, 76],
    [43, 53, 63, 72],
    [41, 50, 59, 69],
    [39, 48, 56, 65],
    [37, 45, 54, 62],
    [35, 43, 51, 59],
    [33, 41, 48, 56],
    [32, 39, 46, 53],
    [30, 37, 43, 50],
    [29, 35, 41, 48],
    [27, 33, 39, 45],
    [26, 31, 37, 43],
    [24, 30, 35, 41],
    [23, 28, 33, 39],
    [22, 27, 32, 37],
    [21, 26, 30, 35],
    [20, 24, 29, 33],
    [19, 23, 27, 31],
    [18, 22, 26, 30],
    [17, 21, 25, 28],
    [16, 20, 23, 27],
    [15, 19, 22, 25],
    [14, 18, 21, 24],
    [14, 17, 20, 23],
    [13, 16, 19, 22],
    [12, 15, 18, 21],
    [12, 14, 17, 20],
    [11, 14, 16, 19],
    [11, 13, 15, 18],
    [10, 12, 15, 17],
    [10, 12, 14, 16],
    [9, 11, 13, 15],
    [9, 11, 12, 14],
    [8, 10, 12, 14],
    [8, 9, 11, 13],
    [7, 9, 11, 12],
    [7, 9, 10, 12],
    [7, 8, 10, 11],
    [6, 8, 9, 11],
    [6, 7, 9, 10],
    [6, 7, 8, 9],
    [2, 2, 2, 2],
];

/// `transIdxLps[pStateIdx]` (H.265 table 9-53). After a most probable
/// symbol the state just goes up by one, to at most 62.
const TRANS_IDX_LPS: [u8; 64] = [
    0, 0, 1, 2, 2, 4, 4, 5, 6, 7, 8, 9, 9, 11, 11, 12, 13, 13, 15, 15, 16, 16,
    18, 18, 19, 19, 21, 21, 22, 22, 23, 24, 24, 25, 26, 26, 27, 27, 28, 29, 29,
    30, 30, 30, 31, 32, 32, 33, 33, 33, 34, 34, 35, 35, 35, 36, 36, 36, 37, 37,
    37, 38, 38, 63,
];

/// The probability state of one context.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Context {
    state: u8,
    mps: bool,
}

impl Context {
    /// A context initialised from its init value and the slice QP (H.265
    /// 9.3.2.2).
    pub(crate) fn new(init_value: u8, slice_qp: i32) -> Self {
        let slope = i32::from(init_value >> 4) * 5 - 45;
        let offset = (i32::from(init_value & 15) << 3) - 16;
        let pre =
            (((slope * slice_qp.clamp(0, 51)) >> 4) + offset).clamp(1, 126);
        let mps = pre > 63;
        let state = if mps { pre - 64 } else { 63 - pre };
        Self {
            state: u8::try_from(state).expect("state is 0 to 62"),
            mps,
        }
    }
}

/// The arithmetic encoder, writing into a bit writer.
pub(crate) struct Encoder<'a> {
    out: &'a mut BitWriter<Vec<u8>, BigEndian>,
    low: u32,
    range: u32,
    outstanding: u32,
    first_bit: bool,
}

impl<'a> Encoder<'a> {
    /// Starts encoding at the writer's current, byte-aligned, position.
    pub(crate) fn new(out: &'a mut BitWriter<Vec<u8>, BigEndian>) -> Self {
        Self {
            out,
            low: 0,
            range: 510,
            outstanding: 0,
            first_bit: true,
        }
    }

    /// Encodes a bin with a context (9.3.4.3.2).
    pub(crate) fn decision(&mut self, context: &mut Context, bin: bool) {
        let q = (self.range >> 6) & 3;
        let lps =
            u32::from(RANGE_TAB_LPS[usize::from(context.state)][q as usize]);
        self.range -= lps;
        if bin == context.mps {
            context.state = (context.state + 1).min(62);
        } else {
            self.low += self.range;
            self.range = lps;
            if context.state == 0 {
                context.mps = !context.mps;
            }
            context.state = TRANS_IDX_LPS[usize::from(context.state)];
        }
        self.renormalise();
    }

    /// Encodes a bin with equal probabilities (9.3.4.3.4).
    pub(crate) fn bypass(&mut self, bin: bool) {
        self.low <<= 1;
        if bin {
            self.low += self.range;
        }
        if self.low >= 1024 {
            self.put_bit(true);
            self.low -= 1024;
        } else if self.low < 512 {
            self.put_bit(false);
        } else {
            self.low -= 512;
            self.outstanding += 1;
        }
    }

    /// Encodes a terminating bin (9.3.4.3.5). A 1 ends the arithmetic
    /// coding: the flush's last bit doubles as the RBSP stop bit.
    pub(crate) fn terminate(&mut self, bin: bool) {
        self.range -= 2;
        if bin {
            self.low += self.range;
            self.range = 2;
            self.renormalise();
            self.put_bit((self.low >> 9) & 1 != 0);
            let last = ((self.low >> 7) & 3) | 1;
            self.out.write::<2, u32>(last).expect("writing to memory");
        } else {
            self.renormalise();
        }
    }

    fn renormalise(&mut self) {
        while self.range < 256 {
            if self.low < 256 {
                self.put_bit(false);
            } else if self.low >= 512 {
                self.low -= 512;
                self.put_bit(true);
            } else {
                self.low -= 256;
                self.outstanding += 1;
            }
            self.range <<= 1;
            self.low <<= 1;
        }
    }

    fn put_bit(&mut self, bit: bool) {
        if self.first_bit {
            self.first_bit = false;
        } else {
            self.out.write_bit(bit).expect("writing to memory");
        }
        for _ in 0..self.outstanding {
            self.out.write_bit(!bit).expect("writing to memory");
        }
        self.outstanding = 0;
    }
}
