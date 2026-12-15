//! AES (FIPS 197) and its modes: CBC, CTR, GCM (NIST SP 800-38A and 800-38D), and the key wrap of RFC 3394.
//!
//! The cipher is bitsliced: it has no table, so the time does not depend on the key or on the data. It works on
//! eight blocks at a time. A state is eight planes of 128 bits. The bit `8 * p + b` of the plane `k` is the bit
//! `k` of the byte `p` of the block `b`.

pub const BLOCK: usize = 16;
type Block = [u8; BLOCK];
/// The number of blocks that the cipher calculates at a time.
const LANES: usize = 8;
type Planes = [u128; 8];

/// The error of a mode: the data, the length, or the tag is not valid. A caller does not learn the reason.
#[derive(Debug, PartialEq, Eq)]
pub struct Invalid;

pub struct Aes {
    rounds: usize,
    keys: [Planes; 15],
}

/// Transposes a matrix of 8 by 8 bits: the bit `j` of the byte `i` goes to the bit `i` of the byte `j`.
fn transpose(mut x: u64) -> u64 {
    for (shift, mask) in [(7, 0x00AA00AA00AA00AA), (14, 0x0000CCCC0000CCCC), (28, 0x00000000F0F0F0F0)] {
        let t = (x ^ (x >> shift)) & mask;
        x ^= t ^ (t << shift);
    }
    x
}

fn to_planes(blocks: &[Block; LANES]) -> Planes {
    let mut q = [0u128; 8];
    for p in 0..BLOCK {
        let bits = transpose(u64::from_le_bytes(std::array::from_fn(|b| blocks[b][p])));
        for (k, plane) in q.iter_mut().enumerate() {
            *plane |= u128::from((bits >> (8 * k)) as u8) << (8 * p);
        }
    }
    q
}

fn from_planes(q: &Planes) -> [Block; LANES] {
    let mut blocks = [[0; BLOCK]; LANES];
    for p in 0..BLOCK {
        let bits = transpose(u64::from_le_bytes(std::array::from_fn(|k| (q[k] >> (8 * p)) as u8)));
        for (block, byte) in blocks.iter_mut().zip(bits.to_le_bytes()) {
            block[p] = byte;
        }
    }
    blocks
}

/// SubBytes: the circuit of Boyar and Peralta ("A depth-16 circuit for the AES S-box", 2011).
fn sub_bytes(q: &mut Planes) {
    let [x7, x6, x5, x4, x3, x2, x1, x0] = *q;
    // The linear layer at the input.
    let y14 = x3 ^ x5;
    let y13 = x0 ^ x6;
    let y9 = x0 ^ x3;
    let y8 = x0 ^ x5;
    let t0 = x1 ^ x2;
    let y1 = t0 ^ x7;
    let y4 = y1 ^ x3;
    let y12 = y13 ^ y14;
    let y2 = y1 ^ x0;
    let y5 = y1 ^ x6;
    let y3 = y5 ^ y8;
    let t1 = x4 ^ y12;
    let y15 = t1 ^ x5;
    let y20 = t1 ^ x1;
    let y6 = y15 ^ x7;
    let y10 = y15 ^ t0;
    let y11 = y20 ^ y9;
    let y7 = x7 ^ y11;
    let y17 = y10 ^ y11;
    let y19 = y10 ^ y8;
    let y16 = t0 ^ y11;
    let y21 = y13 ^ y16;
    let y18 = x0 ^ y16;
    // The inversion in the field of 256 elements.
    let t2 = y12 & y15;
    let t4 = (y3 & y6) ^ t2;
    let t6 = (y4 & x7) ^ t2;
    let t7 = y13 & y16;
    let t9 = (y5 & y1) ^ t7;
    let t11 = (y2 & y7) ^ t7;
    let t12 = y9 & y11;
    let t14 = (y14 & y17) ^ t12;
    let t16 = (y8 & y10) ^ t12;
    let t21 = t4 ^ t14 ^ y20;
    let t22 = t6 ^ t16 ^ y19;
    let t23 = t9 ^ t14 ^ y21;
    let t24 = t11 ^ t16 ^ y18;
    let t25 = t21 ^ t22;
    let t26 = t21 & t23;
    let t27 = t24 ^ t26;
    let t29 = (t25 & t27) ^ t22;
    let t30 = t23 ^ t24;
    let t31 = t22 ^ t26;
    let t33 = (t31 & t30) ^ t24;
    let t34 = t23 ^ t33;
    let t35 = t27 ^ t33;
    let t36 = t24 & t35;
    let t37 = t36 ^ t34;
    let t38 = t27 ^ t36;
    let t40 = t25 ^ (t29 & t38);
    let t41 = t40 ^ t37;
    let t42 = t29 ^ t33;
    let t43 = t29 ^ t40;
    let t44 = t33 ^ t37;
    let t45 = t42 ^ t41;
    let z0 = t44 & y15;
    let z1 = t37 & y6;
    let z2 = t33 & x7;
    let z3 = t43 & y16;
    let z4 = t40 & y1;
    let z5 = t29 & y7;
    let z6 = t42 & y11;
    let z7 = t45 & y17;
    let z8 = t41 & y10;
    let z9 = t44 & y12;
    let z10 = t37 & y3;
    let z11 = t33 & y4;
    let z12 = t43 & y13;
    let z13 = t40 & y5;
    let z14 = t29 & y2;
    let z15 = t42 & y9;
    let z16 = t45 & y14;
    let z17 = t41 & y8;
    // The linear layer at the output.
    let t46 = z15 ^ z16;
    let t47 = z10 ^ z11;
    let t48 = z5 ^ z13;
    let t49 = z9 ^ z10;
    let t50 = z2 ^ z12;
    let t51 = z2 ^ z5;
    let t52 = z7 ^ z8;
    let t53 = z0 ^ z3;
    let t54 = z6 ^ z7;
    let t55 = z16 ^ z17;
    let t56 = z12 ^ t48;
    let t57 = t50 ^ t53;
    let t58 = z4 ^ t46;
    let t59 = z3 ^ t54;
    let t60 = t46 ^ t57;
    let t61 = z14 ^ t57;
    let t62 = t52 ^ t58;
    let t63 = t49 ^ t58;
    let t64 = z4 ^ t59;
    let t65 = t61 ^ t62;
    let t66 = z1 ^ t63;
    let s0 = t59 ^ t63;
    let s6 = t56 ^ !t62;
    let s7 = t48 ^ !t60;
    let t67 = t64 ^ t65;
    let s3 = t53 ^ t66;
    let s4 = t51 ^ t66;
    let s5 = t47 ^ t65;
    let s1 = t64 ^ !s3;
    let s2 = t55 ^ !t67;
    *q = [s7, s6, s5, s4, s3, s2, s1, s0];
}

/// The inverse of the affine transformation of SubBytes.
fn inverse_affine(q: &mut Planes) {
    let x = [!q[0], !q[1], q[2], q[3], q[4], !q[5], !q[6], q[7]];
    *q = std::array::from_fn(|i| x[(i + 2) % 8] ^ x[(i + 5) % 8] ^ x[(i + 7) % 8]);
}

/// The inverse of SubBytes. SubBytes is `A(I(x))` with the inversion `I` and the affine transformation `A`. The
/// inversion is its own inverse, so the inverse of SubBytes is `B(S(B(x)))` with `B`, the inverse of `A`.
fn inverse_sub_bytes(q: &mut Planes) {
    inverse_affine(q);
    sub_bytes(q);
    inverse_affine(q);
}

/// The bytes of the row `r`. The byte `4 * c + r` of a block is in the column `c`.
const ROW: u128 = 0x0000_00FF_0000_00FF_0000_00FF_0000_00FF;

fn shift_rows(q: &mut Planes) {
    for x in q {
        *x = (0..4).fold(0, |out, r| out | (x.rotate_right(32 * r) & (ROW << (8 * r))));
    }
}

fn inverse_shift_rows(q: &mut Planes) {
    for x in q {
        *x = (0..4).fold(0, |out, r| out | (x.rotate_left(32 * r) & (ROW << (8 * r))));
    }
}

/// Each byte gets the byte `rows` rows below it, in the same column.
fn rows_up(x: u128, rows: u32) -> u128 {
    let low = (0..4 - rows).fold(0, |m, r| m | ROW << (8 * r));
    ((x >> (8 * rows)) & low) | ((x << (32 - 8 * rows)) & !low)
}

/// Multiplies each byte by 2 in the field of AES.
fn double(q: &Planes) -> Planes {
    [q[7], q[0] ^ q[7], q[1], q[2] ^ q[7], q[3] ^ q[7], q[4], q[5], q[6]]
}

fn mix_columns(q: &mut Planes) {
    let next: Planes = q.map(|x| rows_up(x, 1));
    let sum: Planes = std::array::from_fn(|k| q[k] ^ next[k]);
    let twice = double(&sum);
    *q = std::array::from_fn(|k| twice[k] ^ next[k] ^ rows_up(sum[k], 2));
}

fn inverse_mix_columns(q: &mut Planes) {
    // The inverse matrix is the matrix of MixColumns times the matrix with the row (5, 0, 4, 0).
    let sum: Planes = q.map(|x| x ^ rows_up(x, 2));
    let four = double(&double(&sum));
    *q = std::array::from_fn(|k| q[k] ^ four[k]);
    mix_columns(q);
}

fn add_key(q: &mut Planes, key: &Planes) {
    for (x, k) in q.iter_mut().zip(key) {
        *x ^= k;
    }
}

impl Aes {
    /// `None` if the key does not have 16, 24, or 32 bytes.
    pub fn new(key: &[u8]) -> Option<Aes> {
        let words = match key.len() {
            16 | 24 | 32 => key.len() / 4,
            _ => return None,
        };
        let rounds = words + 6;
        let mut w = [[0u8; 4]; 60];
        for (to, from) in w.iter_mut().zip(key.chunks_exact(4)) {
            to.copy_from_slice(from);
        }
        let mut constant = 1u8;
        for i in words..4 * (rounds + 1) {
            let mut t = w[i - 1];
            if i % words == 0 {
                t.rotate_left(1);
                t = sub_word(t);
                t[0] ^= constant;
                // The constant is public: the branch does not depend on the key.
                constant = if constant & 0x80 == 0 { constant << 1 } else { (constant << 1) ^ 0x1B };
            } else if words == 8 && i % 8 == 4 {
                t = sub_word(t);
            }
            w[i] = std::array::from_fn(|b| w[i - words][b] ^ t[b]);
        }
        let mut keys = [[0; 8]; 15];
        for (to, from) in keys.iter_mut().zip(w.chunks_exact(4)) {
            let block: Block = std::array::from_fn(|p| from[p / 4][p % 4]);
            *to = to_planes(&[block; LANES]);
        }
        Some(Aes { rounds, keys })
    }

    fn encrypt(&self, blocks: &mut [Block; LANES]) {
        let mut q = to_planes(blocks);
        add_key(&mut q, &self.keys[0]);
        for key in &self.keys[1..self.rounds] {
            sub_bytes(&mut q);
            shift_rows(&mut q);
            mix_columns(&mut q);
            add_key(&mut q, key);
        }
        sub_bytes(&mut q);
        shift_rows(&mut q);
        add_key(&mut q, &self.keys[self.rounds]);
        *blocks = from_planes(&q);
    }

    fn decrypt(&self, blocks: &mut [Block; LANES]) {
        let mut q = to_planes(blocks);
        add_key(&mut q, &self.keys[self.rounds]);
        for key in self.keys[1..self.rounds].iter().rev() {
            inverse_shift_rows(&mut q);
            inverse_sub_bytes(&mut q);
            add_key(&mut q, key);
            inverse_mix_columns(&mut q);
        }
        inverse_shift_rows(&mut q);
        inverse_sub_bytes(&mut q);
        add_key(&mut q, &self.keys[0]);
        *blocks = from_planes(&q);
    }

    fn encrypt_one(&self, block: Block) -> Block {
        let mut blocks = [[0; BLOCK]; LANES];
        blocks[0] = block;
        self.encrypt(&mut blocks);
        blocks[0]
    }

    fn decrypt_one(&self, block: Block) -> Block {
        let mut blocks = [[0; BLOCK]; LANES];
        blocks[0] = block;
        self.decrypt(&mut blocks);
        blocks[0]
    }

    /// CBC with the padding of PKCS #7 (RFC 2315, section 10.3).
    pub fn cbc_encrypt(&self, iv: &Block, data: &[u8]) -> Vec<u8> {
        let pad = BLOCK - data.len() % BLOCK;
        let mut out = Vec::with_capacity(data.len() + pad);
        out.extend_from_slice(data);
        out.resize(data.len() + pad, pad as u8);
        let mut last = *iv;
        for block in out.as_chunks_mut::<BLOCK>().0 {
            last = self.encrypt_one(xor(block, &last));
            *block = last;
        }
        out
    }

    pub fn cbc_decrypt(&self, iv: &Block, data: &[u8]) -> Result<Vec<u8>, Invalid> {
        let (blocks, rest) = data.as_chunks::<BLOCK>();
        if blocks.is_empty() || !rest.is_empty() {
            return Err(Invalid);
        }
        let mut out = Vec::with_capacity(data.len());
        let mut last = *iv;
        for part in blocks.chunks(LANES) {
            let mut batch = [[0; BLOCK]; LANES];
            batch[..part.len()].copy_from_slice(part);
            self.decrypt(&mut batch);
            for (plain, cipher) in batch.iter().zip(part) {
                out.extend_from_slice(&xor(plain, &last));
                last = *cipher;
            }
        }
        // The check reads the full last block, whatever the padding is.
        let end = out.len() - BLOCK;
        let pad = out[out.len() - 1];
        let mut bad = u8::from(pad == 0) | u8::from(pad > BLOCK as u8);
        for (i, byte) in out[end..].iter().enumerate() {
            bad |= u8::from(i + pad as usize >= BLOCK) & u8::from(*byte != pad);
        }
        if std::hint::black_box(bad) != 0 {
            return Err(Invalid);
        }
        out.truncate(out.len() - pad as usize);
        Ok(out)
    }

    /// CTR. The low `bits` bits (1 to 128) of `counter` count the blocks, and the other bits do not change.
    /// An error: the data has more blocks than the counter has values.
    pub fn ctr(&self, counter: &Block, bits: u32, data: &[u8]) -> Result<Vec<u8>, Invalid> {
        let blocks = data.len().div_ceil(BLOCK) as u128;
        if bits < 128 && blocks > 1 << bits {
            return Err(Invalid);
        }
        let mask = u128::MAX >> (128 - bits);
        let start = u128::from_be_bytes(*counter);
        let mut out = data.to_vec();
        for (i, part) in out.chunks_mut(LANES * BLOCK).enumerate() {
            let first = (i * LANES) as u128;
            let mut batch: [Block; LANES] = std::array::from_fn(|b| ((start & !mask) | (start.wrapping_add(first + b as u128) & mask)).to_be_bytes());
            self.encrypt(&mut batch);
            for (x, k) in part.iter_mut().zip(batch.as_flattened()) {
                *x ^= k;
            }
        }
        Ok(out)
    }

    /// The first counter block of GCM and the key of GHASH.
    fn gcm_start(&self, iv: &[u8]) -> (Block, Ghash) {
        let ghash = Ghash::new(&self.encrypt_one([0; BLOCK]));
        let first = match <&[u8; 12]>::try_from(iv) {
            Ok(iv) => {
                let mut first = [0; BLOCK];
                first[..12].copy_from_slice(iv);
                first[15] = 1;
                first
            }
            Err(_) => ghash.run(&[], iv),
        };
        (first, ghash)
    }

    fn gcm_crypt(&self, first: &Block, data: &[u8]) -> Result<Vec<u8>, Invalid> {
        // NIST SP 800-38D, section 5.2.1.1: the data has at most 2^32 - 2 blocks.
        if data.len() as u64 / BLOCK as u64 > u64::from(u32::MAX) - 2 {
            return Err(Invalid);
        }
        let mut counter = *first;
        let low = u32::from_be_bytes([first[12], first[13], first[14], first[15]]).wrapping_add(1);
        counter[12..].copy_from_slice(&low.to_be_bytes());
        self.ctr(&counter, 32, data)
    }

    fn gcm_tag(&self, first: &Block, ghash: &Ghash, aad: &[u8], cipher: &[u8]) -> Block {
        xor(&ghash.run(aad, cipher), &self.encrypt_one(*first))
    }

    /// GCM. The result is the ciphertext and then the tag of `tag_len` bytes (at most 16).
    pub fn gcm_encrypt(&self, iv: &[u8], aad: &[u8], tag_len: usize, data: &[u8]) -> Result<Vec<u8>, Invalid> {
        let (first, ghash) = self.gcm_start(iv);
        let mut out = self.gcm_crypt(&first, data)?;
        let tag = self.gcm_tag(&first, &ghash, aad, &out);
        out.extend_from_slice(&tag[..tag_len]);
        Ok(out)
    }

    /// `data` is the ciphertext and then the tag.
    pub fn gcm_decrypt(&self, iv: &[u8], aad: &[u8], tag_len: usize, data: &[u8]) -> Result<Vec<u8>, Invalid> {
        let (cipher, tag) = data.split_at_checked(data.len().wrapping_sub(tag_len)).ok_or(Invalid)?;
        let (first, ghash) = self.gcm_start(iv);
        if !super::equal(&self.gcm_tag(&first, &ghash, aad, cipher)[..tag_len], tag) {
            return Err(Invalid);
        }
        self.gcm_crypt(&first, cipher)
    }

    /// The key wrap of RFC 3394, section 2.2.1. The data has 16 bytes or more, in parts of 8 bytes.
    pub fn wrap(&self, data: &[u8]) -> Result<Vec<u8>, Invalid> {
        if data.len() < 16 || !data.len().is_multiple_of(8) {
            return Err(Invalid);
        }
        let mut out = [&WRAP_IV[..], data].concat();
        let n = data.len() / 8;
        for t in 1..=6 * n {
            let i = (t - 1) % n + 1;
            let mut block = [0; BLOCK];
            block[..8].copy_from_slice(&out[..8]);
            block[8..].copy_from_slice(&out[8 * i..8 * i + 8]);
            let block = self.encrypt_one(block);
            for (x, (y, z)) in out.iter_mut().zip(block.iter().zip((t as u64).to_be_bytes())) {
                *x = y ^ z;
            }
            out[8 * i..8 * i + 8].copy_from_slice(&block[8..]);
        }
        Ok(out)
    }

    pub fn unwrap(&self, data: &[u8]) -> Result<Vec<u8>, Invalid> {
        if data.len() < 24 || !data.len().is_multiple_of(8) {
            return Err(Invalid);
        }
        let mut out = data.to_vec();
        let n = data.len() / 8 - 1;
        for t in (1..=6 * n).rev() {
            let i = (t - 1) % n + 1;
            let mut block = [0; BLOCK];
            for (x, (y, z)) in block.iter_mut().zip(out.iter().zip((t as u64).to_be_bytes())) {
                *x = y ^ z;
            }
            block[8..].copy_from_slice(&out[8 * i..8 * i + 8]);
            let block = self.decrypt_one(block);
            out[..8].copy_from_slice(&block[..8]);
            out[8 * i..8 * i + 8].copy_from_slice(&block[8..]);
        }
        if !super::equal(&out[..8], &WRAP_IV) {
            return Err(Invalid);
        }
        out.drain(..8);
        Ok(out)
    }
}

const WRAP_IV: [u8; 8] = [0xA6; 8];

fn xor(a: &Block, b: &Block) -> Block {
    std::array::from_fn(|i| a[i] ^ b[i])
}

/// SubWord of the key expansion, with the circuit of the cipher.
fn sub_word(word: [u8; 4]) -> [u8; 4] {
    let mut blocks = [[0; BLOCK]; LANES];
    blocks[0][..4].copy_from_slice(&word);
    let mut q = to_planes(&blocks);
    sub_bytes(&mut q);
    let out = from_planes(&q)[0];
    [out[0], out[1], out[2], out[3]]
}

/// GHASH (NIST SP 800-38D, section 6.4). The multiplication has no table: it uses the integer multiplication of
/// the processor on numbers with three zero bits after each bit, so that a carry does not reach the next bit.
struct Ghash {
    /// The high half and the low half of the key.
    h: [u64; 2],
}

/// The low 64 bits of the product of two polynomials over the field of two elements.
fn multiply(x: u64, y: u64) -> u64 {
    const M: [u64; 4] = [0x1111_1111_1111_1111, 0x2222_2222_2222_2222, 0x4444_4444_4444_4444, 0x8888_8888_8888_8888];
    let x = M.map(|m| x & m);
    let y = M.map(|m| y & m);
    (0..4).fold(0, |out, k| out | ((0..4).fold(0, |z, i| z ^ x[i].wrapping_mul(y[(4 + k - i) % 4])) & M[k]))
}

impl Ghash {
    fn new(key: &Block) -> Ghash {
        Ghash { h: halves(key) }
    }

    /// The hash of the additional data, of the ciphertext, and of their lengths.
    fn run(&self, aad: &[u8], data: &[u8]) -> Block {
        let mut y = [0; 2];
        for part in [aad, data] {
            for bytes in part.chunks(BLOCK) {
                let mut block = [0; BLOCK];
                block[..bytes.len()].copy_from_slice(bytes);
                y = self.step(y, halves(&block));
            }
        }
        y = self.step(y, [aad.len() as u64 * 8, data.len() as u64 * 8]);
        let mut out = [0; BLOCK];
        out[..8].copy_from_slice(&y[0].to_be_bytes());
        out[8..].copy_from_slice(&y[1].to_be_bytes());
        out
    }

    /// `(y ^ x) * h`. The bits of GHASH are in the reverse order. The product of the numbers with reversed bits
    /// gives the high half of each product of 64 bits. The middle part is the method of Karatsuba.
    fn step(&self, y: [u64; 2], x: [u64; 2]) -> [u64; 2] {
        let [h1, h0] = self.h;
        let (y1, y0) = (y[0] ^ x[0], y[1] ^ x[1]);
        let high = |a: u64, b: u64| multiply(a.reverse_bits(), b.reverse_bits()).reverse_bits() >> 1;
        let (a, b) = (multiply(y0, h0), multiply(y1, h1));
        let (ah, bh) = (high(y0, h0), high(y1, h1));
        let c = multiply(y0 ^ y1, h0 ^ h1) ^ a ^ b;
        let ch = high(y0 ^ y1, h0 ^ h1) ^ ah ^ bh;
        let (v0, v1, v2, v3) = (a, ah ^ c, b ^ ch, bh);
        // The product has 255 bits: one shift to the left puts it in its place.
        let v3 = v3 << 1 | v2 >> 63;
        let v2 = v2 << 1 | v1 >> 63;
        let v1 = v1 << 1 | v0 >> 63;
        let v0 = v0 << 1;
        // The reduction by x^128 + x^7 + x^2 + x + 1.
        let v2 = v2 ^ v0 ^ (v0 >> 1) ^ (v0 >> 2) ^ (v0 >> 7);
        let v1 = v1 ^ (v0 << 63) ^ (v0 << 62) ^ (v0 << 57);
        let v3 = v3 ^ v1 ^ (v1 >> 1) ^ (v1 >> 2) ^ (v1 >> 7);
        let v2 = v2 ^ (v1 << 63) ^ (v1 << 62) ^ (v1 << 57);
        [v3, v2]
    }
}

fn halves(block: &Block) -> [u64; 2] {
    let v = u128::from_be_bytes(*block);
    [(v >> 64) as u64, v as u64]
}

#[cfg(test)]
mod tests {
    use super::super::unhex;
    use super::*;

    fn block(text: &str) -> Block {
        unhex(text).try_into().unwrap()
    }

    /// The S-box from its definition (FIPS 197, section 5.1.1): the inverse in the field, and the affine
    /// transformation.
    fn s_box(x: u8) -> u8 {
        let mul = |mut a: u8, mut b: u8| {
            let mut p = 0;
            while b != 0 {
                p ^= a * (b & 1);
                a = (a << 1) ^ (0x1B * (a >> 7));
                b >>= 1;
            }
            p
        };
        let i = (0..=255).find(|y| mul(x, *y) == 1).unwrap_or(0);
        i ^ i.rotate_left(1) ^ i.rotate_left(2) ^ i.rotate_left(3) ^ i.rotate_left(4) ^ 0x63
    }

    #[test]
    fn the_circuit_of_the_s_box_is_the_s_box() {
        for start in [0u8, 128] {
            let blocks: [Block; LANES] = std::array::from_fn(|b| std::array::from_fn(|p| start + (b * 16 + p) as u8));
            let mut q = to_planes(&blocks);
            assert_eq!(from_planes(&q), blocks);
            sub_bytes(&mut q);
            assert_eq!(from_planes(&q), blocks.map(|b| b.map(s_box)));
            inverse_sub_bytes(&mut q);
            assert_eq!(from_planes(&q), blocks);
        }
    }

    // FIPS 197, appendix C.
    #[test]
    fn the_cipher_gives_the_vectors_of_fips_197() {
        let plain = block("00112233445566778899aabbccddeeff");
        for (key, cipher) in [
            ("000102030405060708090a0b0c0d0e0f", "69c4e0d86a7b0430d8cdb78070b4c55a"),
            ("000102030405060708090a0b0c0d0e0f1011121314151617", "dda97ca4864cdfe06eaf70a0ec0d7191"),
            ("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f", "8ea2b7ca516745bfeafc49904b496089"),
        ] {
            let aes = Aes::new(&unhex(key)).unwrap();
            assert_eq!(aes.encrypt_one(plain), block(cipher));
            assert_eq!(aes.decrypt_one(block(cipher)), plain);
        }
        assert!(Aes::new(&[0; 15]).is_none());
    }

    // NIST SP 800-38A, appendix F: the keys and the four blocks of plaintext.
    const KEY_128: &str = "2b7e151628aed2a6abf7158809cf4f3c";
    const KEY_192: &str = "8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b";
    const KEY_256: &str = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
    const PLAIN: &str = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";

    // NIST SP 800-38A, F.2.1, F.2.3, and F.2.5. The vectors have no padding: the full block of padding that the
    // function adds comes after them.
    #[test]
    fn cbc_gives_the_vectors_of_sp_800_38a() {
        let iv = block("000102030405060708090a0b0c0d0e0f");
        for (key, cipher) in [
            (KEY_128, "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b273bed6b8e3c1743b7116e69e222295163ff1caa1681fac09120eca307586e1a7"),
            (KEY_192, "4f021db243bc633d7178183a9fa071e8b4d9ada9ad7dedf4e5e738763f69145a571b242012fb7ae07fa9baac3df102e008b0e27988598881d920a9e64f5615cd"),
            (KEY_256, "f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d39f23369a9d9bacfa530e26304231461b2eb05e2c39be9fcda6c19078c6a9d1b"),
        ] {
            let aes = Aes::new(&unhex(key)).unwrap();
            let out = aes.cbc_encrypt(&iv, &unhex(PLAIN));
            assert_eq!(out[..64], unhex(cipher)[..]);
            assert_eq!(out.len(), 80);
            assert_eq!(aes.cbc_decrypt(&iv, &out).unwrap(), unhex(PLAIN));
        }
    }

    #[test]
    fn cbc_refuses_each_bad_padding() {
        let aes = Aes::new(&unhex(KEY_128)).unwrap();
        let iv = [0; BLOCK];
        for len in 0..300 {
            let data = vec![7; len];
            assert_eq!(aes.cbc_decrypt(&iv, &aes.cbc_encrypt(&iv, &data)).unwrap(), data);
        }
        // One block whose last byte the IV changes: only the padding of 1 byte is valid.
        let one = aes.cbc_encrypt(&iv, &[0; 15]);
        for x in 0..=255u8 {
            let mut iv = [0; BLOCK];
            iv[15] = x;
            assert_eq!(aes.cbc_decrypt(&iv, &one).is_ok(), x == 0, "the last byte is {}", x ^ 1);
        }
        assert_eq!(aes.cbc_decrypt(&iv, &[]), Err(Invalid));
        assert_eq!(aes.cbc_decrypt(&iv, &one[..15]), Err(Invalid));
    }

    // NIST SP 800-38A, F.5.1, F.5.3, and F.5.5.
    #[test]
    fn ctr_gives_the_vectors_of_sp_800_38a() {
        let counter = block("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        for (key, cipher) in [
            (KEY_128, "874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff5ae4df3edbd5d35e5b4f09020db03eab1e031dda2fbe03d1792170a0f3009cee"),
            (KEY_192, "1abc932417521ca24f2b0459fe7e6e0b090339ec0aa6faefd5ccc2c6f4ce8e941e36b26bd1ebc670d1bd1d665620abf74f78a7f6d29809585a97daec58c6b050"),
            (KEY_256, "601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c52b0930daa23de94ce87017ba2d84988ddfc9c58db67aada613c2dd08457941a6"),
        ] {
            let aes = Aes::new(&unhex(key)).unwrap();
            for bits in [16, 64, 128] {
                assert_eq!(aes.ctr(&counter, bits, &unhex(PLAIN)).unwrap(), unhex(cipher));
            }
        }
    }

    #[test]
    fn the_counter_of_ctr_stays_in_its_bits() {
        let aes = Aes::new(&unhex(KEY_128)).unwrap();
        let mut counter = [0xAA; BLOCK];
        counter[15] = 0xFF;
        // 4 bits: the counter 0xF is followed by 0x0, and the high bits stay.
        let out = aes.ctr(&counter, 4, &[0; 16 * 16]).unwrap();
        counter[15] = 0xF0;
        assert_eq!(out[16..32], aes.encrypt_one(counter));
        assert_eq!(aes.ctr(&counter, 4, &[0; 16 * 16 + 1]), Err(Invalid));
        assert!(aes.ctr(&[0xFF; 16], 128, &[0; 40]).is_ok());
    }

    // "The Galois/Counter Mode of Operation (GCM)", McGrew and Viega (the submission to NIST), appendix B, test
    // cases 1 to 6, 13, and 16. The test cases are also in the test vectors of NIST for GCM.
    #[test]
    fn gcm_gives_the_vectors_of_its_specification() {
        const K: &str = "feffe9928665731c6d6a8f9467308308";
        const P: &str = "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b391aafd255";
        const A: &str = "feedfacedeadbeeffeedfacedeadbeefabaddad2";
        let long_iv = "9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a728c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b";
        let k2 = format!("{K}{K}");
        for (key, iv, plain, aad, cipher, tag) in [
            ("00000000000000000000000000000000", "000000000000000000000000", "", "", "", "58e2fccefa7e3061367f1d57a4e7455a"),
            ("00000000000000000000000000000000", "000000000000000000000000", "00000000000000000000000000000000", "", "0388dace60b6a392f328c2b971b2fe78", "ab6e47d42cec13bdf53a67b21257bddf"),
            (K, "cafebabefacedbaddecaf888", P, "", "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091473f5985", "4d5c2af327cd64a62cf35abd2ba6fab4"),
            (K, "cafebabefacedbaddecaf888", &P[..120], A, "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091", "5bc94fbc3221a5db94fae95ae7121a47"),
            (K, "cafebabefacedbad", &P[..120], A, "61353b4c2806934a777ff51fa22a4755699b2a714fcdc6f83766e5f97b6c742373806900e49f24b22b097544d4896b424989b5e1ebac0f07c23f4598", "3612d2e79e3b0785561be14aaca2fccb"),
            (K, long_iv, &P[..120], A, "8ce24998625615b603a033aca13fb894be9112a5c3a211a8ba262a3cca7e2ca701e4a9a4fba43c90ccdcb281d48c7c6fd62875d2aca417034c34aee5", "619cc5aefffe0bfa462af43c1699d050"),
            ("0000000000000000000000000000000000000000000000000000000000000000", "000000000000000000000000", "", "", "", "530f8afbc74536b9a963b4f1c4cb738b"),
            (&k2, "cafebabefacedbaddecaf888", &P[..120], A, "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662", "76fc6ece0f4e1768cddf8853bb2d551b"),
        ] {
            let aes = Aes::new(&unhex(key)).unwrap();
            let (iv, aad, plain) = (unhex(iv), unhex(aad), unhex(plain));
            let expected = [unhex(cipher), unhex(tag)].concat();
            assert_eq!(aes.gcm_encrypt(&iv, &aad, 16, &plain).unwrap(), expected);
            assert_eq!(aes.gcm_decrypt(&iv, &aad, 16, &expected).unwrap(), plain);
            assert_eq!(aes.gcm_decrypt(&iv, &aad, 12, &expected[..expected.len() - 4]).unwrap(), plain, "a short tag");
            for i in 0..expected.len() {
                let mut bad = expected.clone();
                bad[i] ^= 1;
                assert_eq!(aes.gcm_decrypt(&iv, &aad, 16, &bad), Err(Invalid));
            }
            assert_eq!(aes.gcm_decrypt(&iv, &[1], 16, &expected), Err(Invalid));
            assert_eq!(aes.gcm_decrypt(&iv, &aad, 16, &expected[..15]), Err(Invalid));
        }
    }

    // RFC 3394, sections 4.1, 4.3, 4.5, and 4.6.
    #[test]
    fn the_key_wrap_gives_the_vectors_of_rfc_3394() {
        let kek = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let data = "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f";
        for (k, d, cipher) in [
            (16, 16, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5"),
            (32, 16, "64e8c3f9ce0f5ba263e9777905818a2a93c8191e7d6e8ae7"),
            (32, 24, "a8f9bc1612c68b3ff6e6f4fbe30e71e4769c8b80a32cb8958cd5d17d6b254da1"),
            (32, 32, "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21"),
        ] {
            let aes = Aes::new(&unhex(kek)[..k]).unwrap();
            assert_eq!(aes.wrap(&unhex(data)[..d]).unwrap(), unhex(cipher));
            assert_eq!(aes.unwrap(&unhex(cipher)).unwrap(), unhex(data)[..d]);
            let mut bad = unhex(cipher);
            bad[3] ^= 1;
            assert_eq!(aes.unwrap(&bad), Err(Invalid));
        }
        let aes = Aes::new(&[0; 16]).unwrap();
        assert_eq!(aes.wrap(&[0; 8]), Err(Invalid));
        assert_eq!(aes.wrap(&[0; 20]), Err(Invalid));
        assert_eq!(aes.unwrap(&[0; 16]), Err(Invalid));
    }
}
