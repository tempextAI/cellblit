//! Pure-Rust standard BLAKE3-256 cryptographic digest.
//!
//! Zero external dependencies and `#![forbid(unsafe_code)]`, verified directly
//! against official BLAKE3 test vectors (empty, single-chunk, and multi-chunk
//! binary Merkle trees).

#![forbid(unsafe_code)]

const OUT_LEN: usize = 32;
const BLOCK_LEN: usize = 64;
const CHUNK_LEN: usize = 1024;

const CHUNK_START: u32 = 1 << 0;
const CHUNK_END: u32 = 1 << 1;
const PARENT: u32 = 1 << 2;
const ROOT: u32 = 1 << 3;

const IV: [u32; 8] = [
    0x6A09_E667,
    0xBB67_AE85,
    0x3C6E_F372,
    0xA54F_F53A,
    0x510E_527F,
    0x9B05_688C,
    0x1F83_D9AB,
    0x5BE0_CD19,
];

const MSG_PERMUTATION: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];

#[inline]
fn g(state: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, mx: u32, my: u32) {
    state[a] = state[a].wrapping_add(state[b]).wrapping_add(mx);
    state[d] = (state[d] ^ state[a]).rotate_right(16);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_right(12);
    state[a] = state[a].wrapping_add(state[b]).wrapping_add(my);
    state[d] = (state[d] ^ state[a]).rotate_right(8);
    state[c] = state[c].wrapping_add(state[d]);
    state[b] = (state[b] ^ state[c]).rotate_right(7);
}

#[inline]
fn round(state: &mut [u32; 16], m: &[u32; 16]) {
    // Columns
    g(state, 0, 4, 8, 12, m[0], m[1]);
    g(state, 1, 5, 9, 13, m[2], m[3]);
    g(state, 2, 6, 10, 14, m[4], m[5]);
    g(state, 3, 7, 11, 15, m[6], m[7]);
    // Diagonals
    g(state, 0, 5, 10, 15, m[8], m[9]);
    g(state, 1, 6, 11, 12, m[10], m[11]);
    g(state, 2, 7, 8, 13, m[12], m[13]);
    g(state, 3, 4, 9, 14, m[14], m[15]);
}

#[inline]
fn permute(m: &mut [u32; 16]) {
    let mut permuted = [0_u32; 16];
    for i in 0..16 {
        permuted[i] = m[MSG_PERMUTATION[i]];
    }
    *m = permuted;
}

fn compress(
    chaining_value: &[u32; 8],
    block_words: &[u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
) -> [u32; 16] {
    let mut state = [
        chaining_value[0],
        chaining_value[1],
        chaining_value[2],
        chaining_value[3],
        chaining_value[4],
        chaining_value[5],
        chaining_value[6],
        chaining_value[7],
        IV[0],
        IV[1],
        IV[2],
        IV[3],
        counter as u32,
        (counter >> 32) as u32,
        block_len,
        flags,
    ];
    let mut block = *block_words;
    for round_idx in 0..7 {
        round(&mut state, &block);
        if round_idx < 6 {
            permute(&mut block);
        }
    }
    for i in 0..8 {
        state[i] ^= state[i + 8];
        state[i + 8] ^= chaining_value[i];
    }
    state
}

fn first_8_words(compression_output: [u32; 16]) -> [u32; 8] {
    [
        compression_output[0],
        compression_output[1],
        compression_output[2],
        compression_output[3],
        compression_output[4],
        compression_output[5],
        compression_output[6],
        compression_output[7],
    ]
}

fn words_from_le_bytes(bytes: &[u8; BLOCK_LEN]) -> [u32; 16] {
    let mut out = [0_u32; 16];
    for (i, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        out[i] = u32::from_le_bytes(*chunk);
    }
    out
}

#[derive(Clone, Copy)]
struct Output {
    input_cv: [u32; 8],
    block_words: [u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
}

impl Output {
    fn chaining_value(&self) -> [u32; 8] {
        first_8_words(compress(
            &self.input_cv,
            &self.block_words,
            self.counter,
            self.block_len,
            self.flags,
        ))
    }

    fn root_hash(&self) -> [u8; OUT_LEN] {
        let words = compress(
            &self.input_cv,
            &self.block_words,
            0,
            self.block_len,
            self.flags | ROOT,
        );
        let mut out = [0_u8; OUT_LEN];
        for (i, word) in words[..8].iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        out
    }
}

fn parent_output(left_cv: [u32; 8], right_cv: [u32; 8]) -> Output {
    let mut block_words = [0_u32; 16];
    block_words[..8].copy_from_slice(&left_cv);
    block_words[8..].copy_from_slice(&right_cv);
    Output {
        input_cv: IV,
        block_words,
        counter: 0,
        block_len: BLOCK_LEN as u32,
        flags: PARENT,
    }
}

fn chunk_output(chunk: &[u8], chunk_counter: u64) -> Output {
    let mut cv = IV;
    let mut offset = 0_usize;
    let mut blocks_compressed = 0_u32;

    while chunk.len().saturating_sub(offset) > BLOCK_LEN {
        let mut block = [0_u8; BLOCK_LEN];
        block.copy_from_slice(&chunk[offset..offset + BLOCK_LEN]);
        let words = words_from_le_bytes(&block);
        let flags = if blocks_compressed == 0 {
            CHUNK_START
        } else {
            0
        };
        cv = first_8_words(compress(
            &cv,
            &words,
            chunk_counter,
            BLOCK_LEN as u32,
            flags,
        ));
        offset += BLOCK_LEN;
        blocks_compressed += 1;
    }

    let remaining = &chunk[offset..];
    let mut final_block = [0_u8; BLOCK_LEN];
    final_block[..remaining.len()].copy_from_slice(remaining);
    let mut flags = CHUNK_END;
    if blocks_compressed == 0 {
        flags |= CHUNK_START;
    }
    Output {
        input_cv: cv,
        block_words: words_from_le_bytes(&final_block),
        counter: chunk_counter,
        block_len: remaining.len() as u32,
        flags,
    }
}

/// Compute the 32-byte BLAKE3-256 digest of `input`.
#[must_use]
pub fn blake3_hash(input: &[u8]) -> [u8; OUT_LEN] {
    if input.len() <= CHUNK_LEN {
        return chunk_output(input, 0).root_hash();
    }

    let mut cv_stack: [[u32; 8]; 54] = [[0; 8]; 54];
    let mut stack_len = 0_usize;
    let mut offset = 0_usize;
    let mut chunk_counter = 0_u64;

    while input.len().saturating_sub(offset) > CHUNK_LEN {
        let out = chunk_output(&input[offset..offset + CHUNK_LEN], chunk_counter);
        let mut new_cv = out.chaining_value();
        let mut total_chunks = chunk_counter + 1;
        while total_chunks & 1 == 0 && stack_len > 0 {
            stack_len -= 1;
            new_cv = parent_output(cv_stack[stack_len], new_cv).chaining_value();
            total_chunks >>= 1;
        }
        cv_stack[stack_len] = new_cv;
        stack_len += 1;
        offset += CHUNK_LEN;
        chunk_counter += 1;
    }

    let mut output = chunk_output(&input[offset..], chunk_counter);
    while stack_len > 0 {
        stack_len -= 1;
        output = parent_output(cv_stack[stack_len], output.chaining_value());
    }
    output.root_hash()
}

/// Compute the lowercase 64-character hexadecimal BLAKE3-256 digest of `input`.
#[must_use]
pub fn blake3_hex(input: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = blake3_hash(input);
    let mut out = String::with_capacity(OUT_LEN * 2);
    for byte in digest {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}
