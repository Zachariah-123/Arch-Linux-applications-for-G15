//! Pure-Rust zero-dependency QR Code generator (Byte mode, ECC Level L, Versions 1..=4).
//! Supports URLs up to 78 UTF-8 bytes — plenty for `http://192.168.x.x:53317/`.

pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>, // true = dark
}

impl QrMatrix {
    pub fn get(&self, x: usize, y: usize) -> bool {
        self.modules[y * self.size + x]
    }
}

struct VersionSpec {
    version: usize,
    size: usize,
    data_codewords: usize,
    ec_codewords: usize,
    align_pos: Option<usize>,
}

const SPECS: &[VersionSpec] = &[
    VersionSpec { version: 1, size: 21, data_codewords: 19, ec_codewords: 7,  align_pos: None },
    VersionSpec { version: 2, size: 25, data_codewords: 34, ec_codewords: 10, align_pos: Some(18) },
    VersionSpec { version: 3, size: 29, data_codewords: 55, ec_codewords: 15, align_pos: Some(22) },
    VersionSpec { version: 4, size: 33, data_codewords: 80, ec_codewords: 20, align_pos: Some(26) },
];

/// Encode UTF-8 text into a scannable QR matrix (ECC-L). Returns `None` if text > 78 bytes.
pub fn encode(text: &str) -> Option<QrMatrix> {
    let bytes = text.as_bytes();
    let spec = SPECS.iter().find(|s| bytes.len() + 2 <= s.data_codewords)?;

    // 1. Build bit stream: Byte mode (0100) + 8-bit length + data + terminator + pad bytes
    let mut bits = Vec::with_capacity(spec.data_codewords * 8);
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, bytes.len() as u32, 8);
    for &b in bytes {
        push_bits(&mut bits, b as u32, 8);
    }
    let total_bits = spec.data_codewords * 8;
    let term = (total_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }

    let mut data = Vec::with_capacity(spec.data_codewords);
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for (i, &bit) in chunk.iter().enumerate() {
            if bit {
                byte |= 1 << (7 - i);
            }
        }
        data.push(byte);
    }
    let pads = [0xECu8, 0x11u8];
    let mut pi = 0;
    while data.len() < spec.data_codewords {
        data.push(pads[pi % 2]);
        pi += 1;
    }

    // 2. Reed-Solomon ECC (single block for Versions 1..=4 Level L)
    let ec = rs_encode(&data, spec.ec_codewords);
    let mut codewords = data;
    codewords.extend_from_slice(&ec);

    // 3. Build base matrix with function patterns
    let n = spec.size;
    let mut modules = vec![false; n * n];
    let mut reserved = vec![false; n * n];

    place_finder(&mut modules, &mut reserved, n, 0, 0);
    place_finder(&mut modules, &mut reserved, n, n - 7, 0);
    place_finder(&mut modules, &mut reserved, n, 0, n - 7);

    // Timing patterns
    for i in 8..(n - 8) {
        let dark = i % 2 == 0;
        set_mod(&mut modules, &mut reserved, n, i, 6, dark);
        set_mod(&mut modules, &mut reserved, n, 6, i, dark);
    }

    // Alignment pattern (Versions 2..=4)
    if let Some(a) = spec.align_pos {
        for dy in -2i32..=2 {
            for dx in -2i32..=2 {
                let dark = dx.abs().max(dy.abs()) != 1;
                set_mod(
                    &mut modules,
                    &mut reserved,
                    n,
                    (a as i32 + dx) as usize,
                    (a as i32 + dy) as usize,
                    dark,
                );
            }
        }
    }

    // Dark module
    set_mod(&mut modules, &mut reserved, n, 8, 4 * spec.version + 9, true);

    // Reserve format info strips
    for i in 0..9 {
        if i != 6 {
            reserved[8 * n + i] = true;
            reserved[i * n + 8] = true;
        }
    }
    for i in 0..8 {
        reserved[8 * n + (n - 1 - i)] = true;
        reserved[(n - 1 - i) * n + 8] = true;
    }

    // 4. Place data + EC bits in standard zig-zag order
    let mut bit_idx = 0usize;
    let total_cw_bits = codewords.len() * 8;
    let mut x = n as i32 - 1;
    let mut upward = true;
    while x > 0 {
        if x == 6 {
            x -= 1;
        }
        let ys: Vec<usize> = if upward {
            (0..n).rev().collect()
        } else {
            (0..n).collect()
        };
        for y in ys {
            for dx in [0i32, -1i32] {
                let cx = (x + dx) as usize;
                let idx = y * n + cx;
                if !reserved[idx] {
                    let dark = if bit_idx < total_cw_bits {
                        let b = codewords[bit_idx / 8];
                        ((b >> (7 - (bit_idx % 8))) & 1) == 1
                    } else {
                        false
                    };
                    modules[idx] = dark;
                    bit_idx += 1;
                }
            }
        }
        x -= 2;
        upward = !upward;
    }

    // 5. Evaluate all 8 mask patterns and choose lowest penalty score
    let mut best_modules = modules.clone();
    let mut best_score = u32::MAX;
    for mask in 0..8u8 {
        let mut cand = modules.clone();
        for y in 0..n {
            for x in 0..n {
                let idx = y * n + x;
                if !reserved[idx] && mask_bit(mask, x, y) {
                    cand[idx] = !cand[idx];
                }
            }
        }
        write_format_info(&mut cand, n, mask);
        let score = penalty_score(&cand, n);
        if score < best_score {
            best_score = score;
            best_modules = cand;
        }
    }

    Some(QrMatrix {
        size: n,
        modules: best_modules,
    })
}

fn push_bits(out: &mut Vec<bool>, val: u32, count: usize) {
    for i in (0..count).rev() {
        out.push(((val >> i) & 1) == 1);
    }
}

fn set_mod(mods: &mut [bool], res: &mut [bool], n: usize, x: usize, y: usize, dark: bool) {
    mods[y * n + x] = dark;
    res[y * n + x] = true;
}

fn place_finder(mods: &mut [bool], res: &mut [bool], n: usize, ox: usize, oy: usize) {
    for dy in -1i32..=7 {
        for dx in -1i32..=7 {
            let x = ox as i32 + dx;
            let y = oy as i32 + dy;
            if x < 0 || y < 0 || x >= n as i32 || y >= n as i32 {
                continue;
            }
            let in_box = (0..=6).contains(&dx) && (0..=6).contains(&dy);
            let dark = in_box
                && (dx == 0
                    || dx == 6
                    || dy == 0
                    || dy == 6
                    || ((2..=4).contains(&dx) && (2..=4).contains(&dy)));
            set_mod(mods, res, n, x as usize, y as usize, dark);
        }
    }
}

fn mask_bit(mask: u8, x: usize, y: usize) -> bool {
    match mask {
        0 => (x + y) % 2 == 0,
        1 => y % 2 == 0,
        2 => x % 3 == 0,
        3 => (x + y) % 3 == 0,
        4 => (y / 2 + x / 3) % 2 == 0,
        5 => ((x * y) % 2) + ((x * y) % 3) == 0,
        6 => (((x * y) % 2) + ((x * y) % 3)) % 2 == 0,
        _ => (((x + y) % 2) + ((x * y) % 3)) % 2 == 0,
    }
}

fn write_format_info(mods: &mut [bool], n: usize, mask: u8) {
    // ECC Level L = 01
    let data = ((0b01u16) << 3) | (mask as u16);
    let mut rem = data << 10;
    let gen = 0b101_0011_0111u16;
    for i in (10..15).rev() {
        if ((rem >> i) & 1) == 1 {
            rem ^= gen << (i - 10);
        }
    }
    let fmt = ((data << 10) | rem) ^ 0b101_0100_0001_0010u16;
    let bit = |i: usize| ((fmt >> i) & 1) == 1;

    // Top-left copy
    for i in 0..6 {
        mods[8 * n + i] = bit(14 - i);
    }
    mods[8 * n + 7] = bit(8);
    mods[8 * n + 8] = bit(7);
    mods[7 * n + 8] = bit(6);
    for i in 0..6 {
        mods[(5 - i) * n + 8] = bit(5 - i);
    }

    // Bottom-left & top-right copy
    for i in 0..7 {
        mods[(n - 1 - i) * n + 8] = bit(14 - i);
    }
    for i in 0..8 {
        mods[8 * n + (n - 8 + i)] = bit(7 - i);
    }
}

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut res = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            res ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1D;
        }
        b >>= 1;
    }
    res
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut gen = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; gen.len() + 1];
        for (i, &c) in gen.iter().enumerate() {
            next[i] ^= c;
            next[i + 1] ^= gf_mul(c, root);
        }
        gen = next;
        root = gf_mul(root, 2);
    }
    gen
}

fn rs_encode(data: &[u8], ec_len: usize) -> Vec<u8> {
    let gen = rs_generator(ec_len);
    let mut rem = vec![0u8; ec_len];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[ec_len - 1] = 0;
        for (i, &g) in gen[1..].iter().enumerate() {
            rem[i] ^= gf_mul(g, factor);
        }
    }
    rem
}

fn penalty_score(mods: &[bool], n: usize) -> u32 {
    let mut score = 0u32;
    // Runs of 5+
    for y in 0..n {
        let mut run = 1u32;
        for x in 1..n {
            if mods[y * n + x] == mods[y * n + x - 1] {
                run += 1;
            } else {
                if run >= 5 {
                    score += run - 2;
                }
                run = 1;
            }
        }
        if run >= 5 {
            score += run - 2;
        }
    }
    for x in 0..n {
        let mut run = 1u32;
        for y in 1..n {
            if mods[y * n + x] == mods[(y - 1) * n + x] {
                run += 1;
            } else {
                if run >= 5 {
                    score += run - 2;
                }
                run = 1;
            }
        }
        if run >= 5 {
            score += run - 2;
        }
    }
    // 2x2 blocks
    for y in 0..(n - 1) {
        for x in 0..(n - 1) {
            let v = mods[y * n + x];
            if mods[y * n + x + 1] == v
                && mods[(y + 1) * n + x] == v
                && mods[(y + 1) * n + x + 1] == v
            {
                score += 3;
            }
        }
    }
    score
}
