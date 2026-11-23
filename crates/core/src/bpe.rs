use crate::Result;
use std::collections::HashMap;
use std::path::Path;

/// Turns a typed name into the tokens that the wake word model expects.
pub struct Bpe {
    scores: HashMap<Vec<char>, f32>,
    longest: usize,
}

impl Bpe {
    pub fn load(path: &Path) -> Result<Self> {
        let model = std::fs::read(path)?;
        let scores: HashMap<Vec<char>, f32> = fields(&model)
            .filter(|(field, _)| *field == 1)
            .filter_map(|(_, piece)| {
                let (mut text, mut score) = (None, 0.0);
                for (field, value) in fields(piece) {
                    match field {
                        1 => text = std::str::from_utf8(value).ok(),
                        2 => score = f32::from_le_bytes(value.try_into().ok()?),
                        _ => {}
                    }
                }
                Some((text?.chars().collect(), score))
            })
            .collect();
        let longest = scores
            .keys()
            .map(Vec::len)
            .max()
            .ok_or("bpe.model has no pieces")?;
        Ok(Self { scores, longest })
    }

    /// Finds the best-scored split, as SentencePiece does. A greedy split would differ from training.
    pub fn encode(&self, name: &str) -> Result<String> {
        let text: Vec<char> = name
            .split_whitespace()
            .flat_map(|word| {
                std::iter::once('▁').chain(word.to_uppercase().chars().collect::<Vec<_>>())
            })
            .collect();
        let mut best: Vec<Option<(f32, usize)>> = vec![None; text.len() + 1];
        best[0] = Some((0.0, 0));
        for end in 1..=text.len() {
            for start in end.saturating_sub(self.longest)..end {
                if let (Some((total, _)), Some(score)) =
                    (best[start], self.scores.get(&text[start..end]))
                    && best[end].is_none_or(|(old, _)| total + score > old)
                {
                    best[end] = Some((total + score, start));
                }
            }
        }
        if text.is_empty() || best[text.len()].is_none() {
            return Err(format!("cannot spell \"{name}\": use letters only").into());
        }
        let (mut pieces, mut end) = (Vec::new(), text.len());
        while end > 0 {
            let start = best[end].expect("every split point has a score").1;
            pieces.push(text[start..end].iter().collect::<String>());
            end = start;
        }
        pieces.reverse();
        Ok(pieces.join(" "))
    }
}

/// Reads length-delimited and fixed-32 protobuf fields, the only kinds that bpe.model needs.
fn fields(mut bytes: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    fn varint(bytes: &mut &[u8]) -> Option<u64> {
        let (mut value, mut shift) = (0, 0);
        loop {
            let (&byte, rest) = bytes.split_first()?;
            *bytes = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(value);
            }
            shift += 7;
        }
    }
    std::iter::from_fn(move || {
        loop {
            let key = varint(&mut bytes)?;
            let size = match key & 7 {
                0 => {
                    varint(&mut bytes)?;
                    continue;
                }
                1 => 8,
                2 => varint(&mut bytes)? as usize,
                5 => 4,
                _ => return None,
            };
            let (value, rest) = bytes.split_at_checked(size)?;
            bytes = rest;
            return Some((key >> 3, value));
        }
    })
}
