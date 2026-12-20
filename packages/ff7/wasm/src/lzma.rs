//! LZMA, the one compression 7th Heaven writes into an `.iro`.
//!
//! 7th Heaven's `IrosArc.GetData` gives each payload to SharpCompress's
//! `LzmaStream` with its default properties. It stores, under entry flag 2,
//! the plain length, the length of the properties, the properties, and the
//! raw coded stream with no end mark: the classic `.lzma` coding without its
//! file header. This is its decoder, over a slice, to a known length: the
//! range coder and the literal, match and repeat states of Igor Pavlov's
//! reference decoder (`LzmaSpec.cpp`, public domain).
//!
//! Ported from gelnika's `ff7-mods` crate (`crates/ff7-mods/src/lzma.rs`,
//! MIT OR Apache-2.0).

/// A probability's bits, and the one it starts at: a half.
const BITS: u32 = 11;
const HALF: u16 = 1 << (BITS - 1);
/// How far a probability moves toward the bit it saw.
const MOVE: u32 = 5;
/// The range coder renormalises below this.
const TOP: u32 = 1 << 24;

/// The states, and the first a literal ends in.
const STATES: usize = 12;
const POS_STATES_MAX: usize = 1 << 4;
/// Distances below this slot are their slot; slots up to `END_POS` code their
/// low bits through probabilities, past it directly but for four aligned bits.
const START_POS: usize = 4;
const END_POS: usize = 14;
const FULL_DISTANCES: usize = 1 << (END_POS >> 1);
const ALIGN_BITS: u32 = 4;
/// Lengths from two, a low and a mid tree of eight each and a high of 256.
const MATCH_MIN: usize = 2;
const LEN_STATES: usize = 4;

/// The range coder. Its methods and [`Lengths::decode`] inline, so its state
/// stays in registers through a whole decode.
struct Range<'a> {
    /// The coded stream.
    data: &'a [u8],
    /// The next byte to read; it counts on past the end.
    at: usize,
    /// The coder's range.
    range: u32,
    /// The coder's code.
    code: u32,
}

impl<'a> Range<'a> {
    /// A coder over `data`, whose first byte is nought and whose next four
    /// are the first code.
    fn new(data: &'a [u8]) -> Option<Range<'a>> {
        if data.len() < 5 || data[0] != 0 {
            return None;
        }
        let code = u32::from_be_bytes([data[1], data[2], data[3], data[4]]);
        Some(Range {
            data,
            at: 5,
            range: 0xFFFF_FFFF,
            code,
        })
    }

    /// The next byte, or nought past the end — where `at` still counts on, so
    /// that [`decompress`] can see a stream that ran out.
    #[inline(always)]
    fn byte(&mut self) -> u8 {
        let b = self.data.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        b
    }

    /// Shifts in the next byte once the range is below [`TOP`].
    #[inline(always)]
    fn normalise(&mut self) {
        if self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | u32::from(self.byte());
        }
    }

    /// One bit under `prob`, which moves toward it — computed without a
    /// branch on the bit, which a literal's bits leave no way to predict.
    #[inline(always)]
    fn bit(&mut self, prob: &mut u16) -> u32 {
        let p = u32::from(*prob);
        let bound = (self.range >> BITS) * p;
        let bit = u32::from(self.code >= bound);
        let mask = bit.wrapping_neg();
        self.range = (bound & !mask) | (self.range.wrapping_sub(bound) & mask);
        self.code -= bound & mask;
        let toward = (((1 << BITS) - p) >> MOVE) & !mask;
        let away = (p >> MOVE) & mask;
        *prob = (p + toward - away) as u16;
        self.normalise();
        bit
    }

    /// `count` bits at even odds, highest first.
    #[inline(always)]
    fn direct(&mut self, count: u32) -> u32 {
        let mut value = 0;
        for _ in 0..count {
            self.range >>= 1;
            let bit = if self.code >= self.range {
                self.code -= self.range;
                1
            } else {
                0
            };
            value = (value << 1) | bit;
            self.normalise();
        }
        value
    }

    /// `count` bits down a tree of probabilities, highest first.
    #[inline(always)]
    fn tree(&mut self, probs: &mut [u16], count: u32) -> u32 {
        let mut m = 1usize;
        for _ in 0..count {
            m = (m << 1) + self.bit(&mut probs[m]) as usize;
        }
        (m - (1 << count)) as u32
    }

    /// `count` bits down a tree of probabilities, lowest first.
    #[inline(always)]
    fn reverse(&mut self, probs: &mut [u16], count: u32) -> u32 {
        let mut m = 1usize;
        let mut value = 0;
        for i in 0..count {
            let bit = self.bit(&mut probs[m]);
            m = (m << 1) + bit as usize;
            value |= bit << i;
        }
        value
    }
}

/// The probabilities of a match's or a repeat's length.
struct Lengths {
    /// Whether the length is past the low tree.
    choice: u16,
    /// Whether the length is past the mid tree.
    choice2: u16,
    /// Lengths 2 to 9, per position state.
    low: [[u16; 1 << 3]; POS_STATES_MAX],
    /// Lengths 10 to 17, per position state.
    mid: [[u16; 1 << 3]; POS_STATES_MAX],
    /// Lengths 18 to 273.
    high: [u16; 1 << 8],
}

impl Lengths {
    /// Every probability at a half.
    fn new() -> Lengths {
        Lengths {
            choice: HALF,
            choice2: HALF,
            low: [[HALF; 1 << 3]; POS_STATES_MAX],
            mid: [[HALF; 1 << 3]; POS_STATES_MAX],
            high: [HALF; 1 << 8],
        }
    }

    /// The next length, less [`MATCH_MIN`].
    #[inline(always)]
    fn decode(&mut self, rc: &mut Range<'_>, pos_state: usize) -> usize {
        if rc.bit(&mut self.choice) == 0 {
            return rc.tree(&mut self.low[pos_state], 3) as usize;
        }
        if rc.bit(&mut self.choice2) == 0 {
            return 8 + rc.tree(&mut self.mid[pos_state], 3) as usize;
        }
        16 + rc.tree(&mut self.high, 8) as usize
    }
}

/// **Decode `data`, coded under the five property bytes `props`, to `size`
/// bytes** — `None` where the properties are out of range, the stream asks for
/// a distance before its start, or it runs out before `size` bytes are out.
/// An encoder's flush writes every byte its decoder reads, so running out is
/// a damaged stream, and refusing it there bounds what a stated `size` can
/// make this allocate.
pub fn decompress(props: &[u8], data: &[u8], size: usize) -> Option<Vec<u8>> {
    let (&d, dict) = props.split_first()?;
    if d >= 9 * 5 * 5 || dict.len() < 4 {
        return None;
    }
    let (lc, lp, pb) = (u32::from(d % 9), u32::from((d / 9) % 5), u32::from(d / 45));
    let mut rc = Range::new(data)?;
    let mut out: Vec<u8> = Vec::new();
    let mut literals = vec![HALF; 0x300 << (lc + lp)];
    let mut is_match = [HALF; STATES << 4];
    let mut is_rep = [HALF; STATES];
    let mut is_rep_g0 = [HALF; STATES];
    let mut is_rep_g1 = [HALF; STATES];
    let mut is_rep_g2 = [HALF; STATES];
    let mut is_rep0_long = [HALF; STATES << 4];
    let mut slots = [[HALF; 1 << 6]; LEN_STATES];
    let mut special = [HALF; 1 + FULL_DISTANCES - END_POS];
    let mut align = [HALF; 1 << ALIGN_BITS];
    let mut lengths = Lengths::new();
    let mut reps = Lengths::new();
    let (mut rep0, mut rep1, mut rep2, mut rep3) = (0usize, 0usize, 0usize, 0usize);
    let mut state = 0usize;
    let pb_mask = (1usize << pb) - 1;
    let lp_mask = (1usize << lp) - 1;
    while out.len() < size {
        if rc.at > rc.data.len() {
            return None;
        }
        let pos_state = out.len() & pb_mask;
        if rc.bit(&mut is_match[(state << 4) + pos_state]) == 0 {
            let prev = out.last().copied().unwrap_or(0);
            let base = 0x300 * (((out.len() & lp_mask) << lc) + (usize::from(prev) >> (8 - lc)));
            let probs = &mut literals[base..base + 0x300];
            let mut symbol = 1usize;
            if state >= 7 {
                let mut matched = usize::from(*out.get(out.len().checked_sub(rep0 + 1)?)?);
                while symbol < 0x100 {
                    let match_bit = (matched >> 7) & 1;
                    matched <<= 1;
                    let bit = rc.bit(&mut probs[((1 + match_bit) << 8) + symbol]) as usize;
                    symbol = (symbol << 1) | bit;
                    if match_bit != bit {
                        break;
                    }
                }
            }
            while symbol < 0x100 {
                symbol = (symbol << 1) | rc.bit(&mut probs[symbol]) as usize;
            }
            out.push((symbol - 0x100) as u8);
            state = if state < 4 {
                0
            } else if state < 10 {
                state - 3
            } else {
                state - 6
            };
            continue;
        }
        let len;
        if rc.bit(&mut is_rep[state]) != 0 {
            if out.is_empty() {
                return None;
            }
            if rc.bit(&mut is_rep_g0[state]) == 0 {
                if rc.bit(&mut is_rep0_long[(state << 4) + pos_state]) == 0 {
                    state = if state < 7 { 9 } else { 11 };
                    let b = *out.get(out.len().checked_sub(rep0 + 1)?)?;
                    out.push(b);
                    continue;
                }
            } else {
                let dist;
                if rc.bit(&mut is_rep_g1[state]) == 0 {
                    dist = rep1;
                } else {
                    if rc.bit(&mut is_rep_g2[state]) == 0 {
                        dist = rep2;
                    } else {
                        dist = rep3;
                        rep3 = rep2;
                    }
                    rep2 = rep1;
                }
                rep1 = rep0;
                rep0 = dist;
            }
            len = reps.decode(&mut rc, pos_state);
            state = if state < 7 { 8 } else { 11 };
        } else {
            rep3 = rep2;
            rep2 = rep1;
            rep1 = rep0;
            len = lengths.decode(&mut rc, pos_state);
            state = if state < 7 { 7 } else { 10 };
            let slot = rc.tree(&mut slots[len.min(LEN_STATES - 1)], 6) as usize;
            rep0 = if slot < START_POS {
                slot
            } else {
                let direct = ((slot >> 1) - 1) as u32;
                let mut dist = (2 | (slot & 1)) << direct;
                if slot < END_POS {
                    dist += rc.reverse(&mut special[dist - slot..], direct) as usize;
                } else {
                    dist += (rc.direct(direct - ALIGN_BITS) << ALIGN_BITS) as usize;
                    dist += rc.reverse(&mut align, ALIGN_BITS) as usize;
                }
                dist
            };
            if rep0 == 0xFFFF_FFFF {
                break;
            }
        }
        let from = out.len().checked_sub(rep0 + 1)?;
        for k in 0..(len + MATCH_MIN).min(size - out.len()) {
            let b = out[from + k];
            out.push(b);
        }
    }
    (out.len() == size && rc.at <= rc.data.len()).then_some(out)
}
