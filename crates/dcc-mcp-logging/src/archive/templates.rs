//! Dictionary of literal spans interleaved with decimal byte runs. Length
//! prefixes retain leading zeroes, signs, fractional separators and raw bytes.
//! Fall back to plain zstd for irregular records or exhausted budgets.

use super::{MAX_BYTES, invalid};
use std::collections::HashMap;
use std::io;

const DEFINE: u8 = 255;
const MAX_FIELDS: usize = 32;
const MAX_LINE: usize = 4096;

pub(super) fn encode(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut dict = HashMap::new();
    let mut out = Vec::new();
    for line in bytes.split_inclusive(|&c| c == b'\n') {
        if line.len() > MAX_LINE {
            return None;
        }
        let mut literals = Vec::new();
        let mut digits = Vec::new();
        let mut tail = line;
        while let Some(start) = tail.iter().position(u8::is_ascii_digit) {
            if digits.len() == MAX_FIELDS {
                return None;
            }
            literals.push(&tail[..start]);
            tail = &tail[start..];
            let len = tail.iter().take_while(|c| c.is_ascii_digit()).count();
            digits.push(&tail[..len]);
            tail = &tail[len..];
        }
        literals.push(tail);
        if let Some(id) = dict.get(&literals) {
            out.push(*id);
        } else {
            if dict.len() >= DEFINE as usize {
                return None;
            }
            out.push(DEFINE);
            out.push(digits.len() as u8);
            for span in &literals {
                out.extend_from_slice(&(span.len() as u16).to_le_bytes());
                out.extend_from_slice(span);
            }
            dict.insert(literals, dict.len() as u8);
        }
        for value in digits {
            out.push(u8::try_from(value.len()).ok()?);
            out.extend_from_slice(value);
        }
        if out.len() > MAX_BYTES {
            return None;
        }
    }
    Some(out)
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> io::Result<&'a [u8]> {
    input.split_off(..count).ok_or_else(invalid)
}

pub(super) fn decode(mut input: &[u8]) -> io::Result<Vec<u8>> {
    let mut dict: Vec<Vec<&[u8]>> = Vec::new();
    let mut out = Vec::new();
    while !input.is_empty() {
        let id = take(&mut input, 1)?[0];
        let spans = if id == DEFINE {
            let count = take(&mut input, 1)?[0] as usize;
            if count > MAX_FIELDS || dict.len() >= DEFINE as usize {
                return Err(invalid());
            }
            let mut spans = Vec::with_capacity(count + 1);
            let mut literal_len = 0;
            for _ in 0..=count {
                let pair = take(&mut input, 2)?;
                let len = u16::from_le_bytes([pair[0], pair[1]]) as usize;
                literal_len += len;
                if literal_len > MAX_LINE {
                    return Err(invalid());
                }
                spans.push(take(&mut input, len)?);
            }
            dict.push(spans);
            dict.last().ok_or_else(invalid)?
        } else {
            dict.get(id as usize).ok_or_else(invalid)?
        };
        let start = out.len();
        for (index, literal) in spans.iter().enumerate() {
            if index != 0 {
                let len = take(&mut input, 1)?[0] as usize;
                let digits = take(&mut input, len)?;
                if len == 0 || !digits.iter().all(u8::is_ascii_digit) {
                    return Err(invalid());
                }
                out.extend_from_slice(digits);
            }
            out.extend_from_slice(literal);
            if out.len() > MAX_BYTES || out.len() - start > MAX_LINE {
                return Err(invalid());
            }
        }
        if out.len() == start {
            return Err(invalid());
        }
    }
    Ok(out)
}
