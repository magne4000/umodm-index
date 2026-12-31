//! The compression of the Legendary Edition's packages. `oozextract` reads
//! it. The writer makes Kraken streams, which the game's own decoder reads as
//! it reads the Leviathan ones of the shipped files: each block names its
//! codec.

use oozextract::Extractor;

/// The bytes one block of a package decodes to, at most.
pub const BLOCK: usize = 0x40000;
/// Half a block is coded on its own, with its own streams.
const HALF: usize = 0x20000;
/// The end of each half that no match reaches: a decoder copies in strides.
const TAIL: usize = 32;

pub struct Decoder(Extractor);

impl Decoder {
    pub fn new() -> Self {
        Self(Extractor::new())
    }

    pub fn block(&mut self, packed: &[u8], size: usize) -> Result<Vec<u8>, String> {
        let mut out = vec![0; size];
        match self.0.read_from_slice(packed, &mut out) {
            Ok(read) if read == size => Ok(out),
            Ok(read) => Err(format!("a block holds {read} bytes, not {size}")),
            Err(error) => Err(format!("a block cannot be decompressed: {error}")),
        }
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Compresses one block of at most [`BLOCK`] bytes.
pub fn compress(data: &[u8]) -> Vec<u8> {
    debug_assert!(!data.is_empty() && data.len() <= BLOCK);
    let mut out = vec![0x8C, 0x06, 0, 0, 0];
    let mut finder = Finder::new(data);
    let mut start = 0;
    while start < data.len() {
        let end = data.len().min(start + HALF);
        let size = end - start;
        let at = out.len();
        out.extend([0; 3]);
        let (literals, mode) = match finder.half(start, end, &mut out) {
            true if out.len() - at - 3 < size => (false, 1),
            _ => (true, 0),
        };
        if literals {
            out.truncate(at + 3);
            out.extend(&data[start..end]);
        }
        let used = out.len() - at - 3;
        be24(&mut out[at..], 0x80_0000 | mode << 19 | used);
        start = end;
    }
    let size = out.len() - 5;
    if size >= data.len() || size > 0x3_FFFF {
        let mut stored = vec![0xCC, 0x06];
        stored.extend(data);
        return stored;
    }
    be24(&mut out[2..], size - 1);
    out
}

fn be24(out: &mut [u8], value: usize) {
    out[0] = (value >> 16) as u8;
    out[1] = (value >> 8) as u8;
    out[2] = value as u8;
}

/// Finds the matches of a block, whose halves share one history.
struct Finder<'a> {
    data: &'a [u8],
    /// The last position of each hash, plus one.
    head: Vec<u32>,
    /// The position before each one with its hash, plus one.
    chain: Vec<u32>,
    /// Where hashing stopped.
    hashed: usize,
}

const HASH_BITS: u32 = 15;
/// How many earlier positions a search tries.
const DEPTH: usize = 12;
/// A match this long ends the search.
const ENOUGH: usize = 96;

/// What one half is made of.
#[derive(Default)]
struct Streams {
    literals: Vec<u8>,
    commands: Vec<u8>,
    offsets: Vec<u8>,
    /// The low bits of each offset: how many, and their value.
    offset_bits: Vec<(u32, u32)>,
    lengths: Vec<u8>,
    long_lengths: Vec<u32>,
}

impl Streams {
    fn length(&mut self, value: usize) {
        if value < 255 {
            self.lengths.push(value as u8);
        } else {
            self.lengths.push(255);
            self.long_lengths.push((value - 255) as u32);
        }
    }

    fn offset(&mut self, distance: usize) {
        let value = distance as u32 + 248;
        let high = value >> 4;
        let bits = high.ilog2();
        self.offsets.push(((bits - 4) << 4 | value & 15) as u8);
        self.offset_bits.push((bits, high - (1 << bits)));
    }

    fn write(&self, out: &mut Vec<u8>) {
        // A set high bit here would announce something else than the stream.
        array(&self.literals, true, out);
        array(&self.commands, false, out);
        array(&self.offsets, true, out);
        array(&self.lengths, false, out);
        // Two bit streams, one from each end: the values alternate.
        let (mut front, mut back) = (Bits::default(), Bits::default());
        let count = self.long_lengths.len() as u32 + 1;
        back.push(0, count.ilog2());
        back.push(count, count.ilog2() + 1);
        for (i, &(bits, value)) in self.offset_bits.iter().enumerate() {
            let side = if i % 2 == 0 { &mut front } else { &mut back };
            side.push(value, bits);
        }
        for (i, &value) in self.long_lengths.iter().enumerate() {
            let side = if i % 2 == 0 { &mut front } else { &mut back };
            let value = value + 64;
            let bits = value.ilog2() + 1;
            side.push(0, bits - 7);
            side.push(value, bits);
        }
        out.extend(front.finish());
        out.extend(back.finish().iter().rev());
    }
}

impl<'a> Finder<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            head: vec![0; 1 << HASH_BITS],
            chain: vec![0; data.len()],
            hashed: 0,
        }
    }

    /// The four bytes at `at`, as one number.
    #[inline]
    fn word(&self, at: usize) -> u32 {
        let bytes = self.data[at..].first_chunk();
        u32::from_le_bytes(*bytes.expect("four bytes are left"))
    }

    #[inline]
    fn hash(word: u32) -> usize {
        (word.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    /// Makes every position before `end` findable.
    fn fill(&mut self, end: usize) {
        let end = end.min(self.data.len().saturating_sub(3));
        if self.hashed >= end {
            return;
        }
        let words = self.data[self.hashed..end + 3].array_windows();
        for (word, before) in words.zip(&mut self.chain[self.hashed..end]) {
            let head = &mut self.head[Self::hash(u32::from_le_bytes(*word))];
            self.hashed += 1;
            *before = *head;
            *head = self.hashed as u32;
        }
    }

    /// How many bytes from `from` on are those from `at` on, up to `end`.
    #[inline]
    fn matching(&self, from: usize, at: usize, end: usize) -> usize {
        let b = &self.data[at..end];
        let a = &self.data[from..from + b.len()];
        let ((many, rest), (others, last)) = (a.as_chunks::<16>(), b.as_chunks::<16>());
        for (n, (x, y)) in many.iter().zip(others).enumerate() {
            let x = u128::from_le_bytes(*x) ^ u128::from_le_bytes(*y);
            if x != 0 {
                return 16 * n + (x.trailing_zeros() / 8) as usize;
            }
        }
        let same = rest.iter().zip(last).take_while(|(x, y)| x == y).count();
        16 * many.len() + same
    }

    /// The best match at `at`, that ends by `end`: its length and distance.
    fn best(&mut self, at: usize, end: usize, recent: &[usize; 3]) -> Option<(usize, usize)> {
        let mut best = (0, 0, 0);
        if at + 4 > end {
            return self.near(at, end, recent);
        }
        let word = self.word(at);
        for &distance in recent {
            // Its first three bytes tell most of those that do not match.
            if distance <= at && (self.word(at - distance) ^ word) << 8 == 0 {
                let length = self.matching(at - distance, at, end);
                // A recent distance costs no offset.
                if length >= 3 && length + 3 > best.0 {
                    best = (length + 3, length, distance);
                }
            }
        }
        if best.1 < ENOUGH {
            self.fill(at);
            let mut next = self.head[Self::hash(word)] as usize;
            for _ in 0..DEPTH {
                if next == 0 {
                    break;
                }
                let from = next - 1;
                next = self.chain[from] as usize;
                let distance = at - from;
                // A longer one than the best so far has the same byte there too.
                let past = at + best.0;
                if past >= end {
                    break;
                }
                if distance < 8
                    || self.data[from + best.0] != self.data[past]
                    || self.word(from) != word
                {
                    continue;
                }
                let length = self.matching(from, at, end);
                // A far match must save more than its offset costs.
                let cost = usize::from(distance > 0x1000) + usize::from(distance > 0x8000);
                if length >= 4 + cost && length > best.0 {
                    best = (length, length, distance);
                    if length >= ENOUGH {
                        break;
                    }
                }
            }
        }
        (best.1 > 0).then_some((best.1, best.2))
    }

    /// [`Finder::best`] for the last bytes, too few to look for.
    fn near(&self, at: usize, end: usize, recent: &[usize; 3]) -> Option<(usize, usize)> {
        let mut best = (0, 0);
        for &distance in recent.iter().filter(|&&distance| distance <= at) {
            let length = self.matching(at - distance, at, end);
            if length >= 3 && length > best.0 {
                best = (length, distance);
            }
        }
        (best.0 > 0).then_some(best)
    }

    /// Codes the bytes of one half. False: it has nothing to gain.
    fn half(&mut self, start: usize, end: usize, out: &mut Vec<u8>) -> bool {
        if end - start < 128 {
            return false;
        }
        let mut at = start;
        if start == 0 {
            // The first eight bytes of a block come before its streams.
            out.extend(&self.data[..8]);
            at = 8;
        }
        let limit = end - TAIL;
        let mut streams = Streams::default();
        let mut recent = [8; 3];
        let mut pending = at;
        while at < limit {
            let Some((mut length, mut distance)) = self.best(at, limit, &recent) else {
                // Data that does not repeat is skipped faster and faster.
                at += 1 + (at - pending) / 64;
                continue;
            };
            // A better match may start one byte later.
            while at + 1 < limit && length < ENOUGH {
                match self.best(at + 1, limit, &recent) {
                    Some((later, from)) if later > length + 1 => {
                        (length, distance) = (later, from);
                        at += 1;
                    }
                    _ => break,
                }
            }
            let index = match recent.iter().position(|&known| known == distance) {
                Some(index) => index,
                None => {
                    streams.offset(distance);
                    3
                }
            };
            recent.copy_within(0..index.min(2), 1);
            recent[0] = distance;
            let run = at - pending;
            let mut command = run.min(3) | index << 6;
            streams.literals.extend(&self.data[pending..at]);
            if run >= 3 {
                streams.length(run - 3);
            }
            if length < 17 {
                command |= (length - 2) << 2;
            } else {
                command |= 15 << 2;
                streams.length(length - 17);
            }
            streams.commands.push(command as u8);
            at += length;
            pending = at;
        }
        streams.literals.extend(&self.data[pending..end]);
        if streams.commands.is_empty() {
            return false;
        }
        streams.write(out);
        true
    }
}

/// Bits, the first in a byte's highest place.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    fn push(&mut self, value: u32, bits: u32) {
        self.held = self.held << bits | u64::from(value);
        self.count += bits;
        while self.count >= 8 {
            self.count -= 8;
            self.bytes.push((self.held >> self.count) as u8);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.push(0, 8 - self.count);
        }
        self.bytes
    }
}

/// Writes one stream: by its symbols' frequencies when that is shorter.
/// `plain`: its size takes the form whose high bit is clear.
fn array(data: &[u8], plain: bool, out: &mut Vec<u8>) {
    if data.len() >= 64 {
        let packed = huffman(data);
        if packed.len() + 5 < data.len() {
            let (size, kind) = (packed.len(), if data.len() < SIX { 2 } else { 4 });
            let gain = data.len() - size - 1;
            if !plain && size < 1024 && gain < 1024 {
                let head = 0x80_0000 | kind << 20 | gain << 10 | size;
                out.extend([0; 3]);
                let at = out.len() - 3;
                be24(&mut out[at..], head);
            } else {
                let count = data.len() - 1;
                out.push((kind << 4 | count >> 14) as u8);
                out.extend((((count & 0x3FFF) << 18 | size) as u32).to_be_bytes());
            }
            out.extend(packed);
            return;
        }
    }
    if !plain && data.len() <= 0xFFF {
        out.extend((0x8000 | data.len() as u16).to_be_bytes());
    } else {
        out.extend([0; 3]);
        let at = out.len() - 3;
        be24(&mut out[at..], data.len());
    }
    out.extend(data);
}

/// From this size on, a stream is cut in two groups of three.
const SIX: usize = 0x4000;
const LONGEST: usize = 11;

fn huffman(data: &[u8]) -> Vec<u8> {
    let mut counts = [0u32; 256];
    for &byte in data {
        counts[byte as usize] += 1;
    }
    let mut out = Bits::default();
    if counts.iter().filter(|&&count| count > 0).count() == 1 {
        // Sparse, one symbol.
        out.push(0b00, 2);
        out.push(1, 8);
        out.push(u32::from(data[0]), 8);
        return out.finish();
    }
    let lengths = code_lengths(&counts);
    let best = (0..4).min_by_key(|&forced| {
        let mut bits = Bits::default();
        write_lengths(&lengths, forced, &mut bits);
        bits.bytes.len() * 8 + bits.count as usize
    });
    write_lengths(&lengths, best.unwrap_or(0), &mut out);
    let mut out = out.finish();
    // The codes, turned around: the streams start at a byte's lowest bit.
    let mut codes = [(0u16, 0u32); 256];
    let mut slot = 0;
    for length in 1..=LONGEST {
        for symbol in 0..256 {
            if lengths[symbol] as usize == length {
                let code = (slot >> (LONGEST - length)) as u16;
                codes[symbol] = (code.reverse_bits() >> (16 - length), length as u32);
                slot += 1 << (LONGEST - length);
            }
        }
    }
    debug_assert_eq!(slot, 1 << LONGEST);
    if data.len() < SIX {
        let [a, b, c] = three(data, &codes);
        out.extend((a.len() as u16).to_le_bytes());
        out.extend(a);
        out.extend(c);
        out.extend(b.iter().rev());
    } else {
        let (left, right) = data.split_at(data.len().div_ceil(2));
        let [a, b, c] = three(left, &codes);
        let size = a.len() + b.len() + c.len() + 2;
        out.extend(&(size as u32).to_le_bytes()[..3]);
        out.extend((a.len() as u16).to_le_bytes());
        out.extend(a);
        out.extend(c);
        out.extend(b.iter().rev());
        let [a, b, c] = three(right, &codes);
        out.extend((a.len() as u16).to_le_bytes());
        out.extend(a);
        out.extend(c);
        out.extend(b.iter().rev());
    }
    out
}

fn three(data: &[u8], codes: &[(u16, u32); 256]) -> [Vec<u8>; 3] {
    std::array::from_fn(|which| {
        let mut out = Vec::with_capacity(data.len() / 3);
        let (mut held, mut count) = (0u64, 0);
        for &byte in data.iter().skip(which).step_by(3) {
            let (code, length) = codes[byte as usize];
            held |= u64::from(code) << count;
            count += length;
            while count >= 8 {
                out.push(held as u8);
                held >>= 8;
                count -= 8;
            }
        }
        if count > 0 {
            out.push(held as u8);
        }
        out
    })
}

/// A complete code of at most [`LONGEST`] bits.
fn code_lengths(counts: &[u32; 256]) -> [u8; 256] {
    let mut lengths = [0u8; 256];
    let mut symbols: Vec<usize> = (0..256).filter(|&s| counts[s] > 0).collect();
    symbols.sort_by_key(|&s| (counts[s], s));
    // Huffman's tree, from two queues: the leaves, and the nodes made so far.
    let leaves = symbols.len();
    let mut weight: Vec<u64> = symbols.iter().map(|&s| u64::from(counts[s])).collect();
    let mut parent = vec![0usize; 2 * leaves - 1];
    let (mut leaf, mut node) = (0, leaves);
    for made in leaves..2 * leaves - 1 {
        let mut sum = 0;
        for _ in 0..2 {
            let from_leaves = leaf < leaves && (node >= made || weight[leaf] <= weight[node]);
            let taken = if from_leaves { &mut leaf } else { &mut node };
            parent[*taken] = made;
            sum += weight[*taken];
            *taken += 1;
        }
        weight.push(sum);
    }
    let mut depth = vec![0usize; 2 * leaves - 1];
    for at in (0..2 * leaves - 2).rev() {
        depth[at] = depth[parent[at]] + 1;
    }
    // Codes too long are cut, then others grow or shrink until the code is
    // complete again.
    let mut lens: Vec<usize> = depth[..leaves].iter().map(|&d| d.min(LONGEST)).collect();
    let mut used: usize = lens.iter().map(|&l| 1 << (LONGEST - l)).sum();
    while used > 1 << LONGEST {
        // The rarest symbol whose code may grow.
        let at = (0..leaves)
            .filter(|&i| lens[i] < LONGEST)
            .max_by_key(|&i| (lens[i], leaves - i));
        let at = at.expect("256 symbols fit in 11 bits");
        used -= 1 << (LONGEST - lens[at] - 1);
        lens[at] += 1;
    }
    while used < 1 << LONGEST {
        // The commonest symbol whose code may shrink.
        let free = (1 << LONGEST) - used;
        let at = (0..leaves)
            .rev()
            .find(|&i| 1 << (LONGEST - lens[i]) <= free);
        let at = at.expect("the longest code fills the smallest gap");
        used += 1 << (LONGEST - lens[at]);
        lens[at] -= 1;
    }
    for (&symbol, &length) in symbols.iter().zip(&lens) {
        lengths[symbol] = length as u8;
    }
    lengths
}

/// Writes which symbols have a code, by runs, and the length of each, as its
/// distance from a running mean.
fn write_lengths(lengths: &[u8; 256], forced: u32, out: &mut Bits) {
    let gamma = |out: &mut Bits, run: usize| {
        let value = run as u32 + 1;
        out.push(0, value.ilog2() - 1);
        out.push(value, value.ilog2() + 1);
    };
    out.push(0b01, 2);
    out.push(forced, 2);
    out.push(u32::from(lengths[0] > 0), 1);
    let (mut symbol, mut mean) = (0, 32i32);
    while symbol < 256 {
        let zeros = lengths[symbol..].iter().take_while(|&&l| l == 0).count();
        if zeros > 0 {
            gamma(out, zeros);
            symbol += zeros;
            continue;
        }
        let run = lengths[symbol..].iter().take_while(|&&l| l > 0).count();
        gamma(out, run);
        for &length in &lengths[symbol..symbol + run] {
            let length = i32::from(length);
            let away = length - ((mean + 2) >> 2);
            let value = if away < 0 { -2 * away - 1 } else { 2 * away } as u32;
            out.push(0, value >> forced);
            out.push(1 << forced | value & ((1 << forced) - 1), forced + 1);
            mean = length + ((3 * mean + 2) >> 2);
        }
        symbol += run;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(data: &[u8]) -> usize {
        let packed = compress(data);
        let back = Decoder::new()
            .block(&packed, data.len())
            .map_err(|e| format!("{} {:x?} {e}", data.len(), &packed[..8]))
            .unwrap();
        assert!(back == data, "{} bytes differ", data.len());
        packed.len()
    }

    /// A linear congruential generator: the same bytes on every machine.
    fn noise(count: usize, mask: u8) -> Vec<u8> {
        let mut state = 0x1234_5678u32;
        let step = |_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as u8 & mask
        };
        (0..count).map(step).collect()
    }

    #[test]
    fn blocks_of_every_shape_come_back() {
        for size in [
            1,
            7,
            8,
            9,
            127,
            128,
            129,
            4096,
            HALF - 1,
            HALF,
            HALF + 1,
            BLOCK - 5,
            BLOCK,
        ] {
            assert_eq!(
                round_trip(&noise(size, 0xFF)).cmp(&size),
                std::cmp::Ordering::Greater
            );
            for mask in [0, 1, 0x0F, 0x7F] {
                round_trip(&noise(size, mask));
            }
        }
        // Long runs, long matches, and a word that comes back far away.
        let mut mixed = vec![7; 70_000];
        mixed.extend(noise(3_000, 0x3F));
        mixed.extend(b"a word that comes back".repeat(900));
        mixed.extend(noise(90_000, 0xFF));
        mixed.extend_from_within(60_000..140_000);
        mixed.truncate(BLOCK);
        assert!(round_trip(&mixed) < 100_000);
        // Rare symbols beyond what a code of 11 bits tells apart.
        let mut skewed = vec![0; 200_000];
        for (i, byte) in skewed.iter_mut().enumerate().skip(1) {
            *byte = (i.trailing_zeros() * 13) as u8 ^ (i % 7 == 0) as u8;
        }
        round_trip(&skewed);
    }
}
