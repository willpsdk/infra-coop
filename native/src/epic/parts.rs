//! Epic carries slightly smaller packets than Steam, for which the engine sizes
//! its own. Anything too long travels in parts.

use super::api::MAX_PACKET;

const WHOLE: u8 = 0;
const PART: u8 = 1;
const ROOM: usize = MAX_PACKET - 5;

pub(super) fn split(data: &[u8], number: u16) -> Option<Vec<Vec<u8>>> {
    if data.len() < MAX_PACKET {
        return Some(vec![[&[WHOLE], data].concat()]);
    }
    let count = u8::try_from(data.len().div_ceil(ROOM)).ok()?;
    let [low, high] = number.to_le_bytes();
    Some(
        data.chunks(ROOM)
            .zip(0u8..)
            .map(|(part, index)| [&[PART, low, high, index, count], part].concat())
            .collect(),
    )
}

// The packet that is being put together, per sender and channel.
#[derive(Default)]
pub(super) struct Joiner {
    number: u16,
    parts: Vec<Option<Vec<u8>>>,
}

impl Joiner {
    pub(super) fn add(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        match data {
            [WHOLE, rest @ ..] => Some(rest.to_vec()),
            [PART, low, high, index, count, rest @ ..] if index < count => {
                let number = u16::from_le_bytes([*low, *high]);
                if number != self.number || self.parts.len() != usize::from(*count) {
                    self.number = number;
                    self.parts = vec![None; usize::from(*count)];
                }
                self.parts[usize::from(*index)] = Some(rest.to_vec());
                if self.parts.iter().any(Option::is_none) {
                    return None;
                }
                Some(
                    std::mem::take(&mut self.parts)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .collect(),
                )
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_of_every_size_come_out_as_they_went_in() {
        let mut joiner = Joiner::default();
        for (number, size) in [0, 1, 1168, 1169, 1170, 1200, 2330, 2331, 60_000]
            .into_iter()
            .enumerate()
        {
            let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let parts = split(&data, number as u16).unwrap();
            assert!(parts.iter().all(|part| part.len() <= MAX_PACKET));
            // Unreliable packets may arrive in any order.
            let done: Vec<_> = parts
                .iter()
                .rev()
                .filter_map(|part| joiner.add(part))
                .collect();
            assert_eq!(done, [data]);
        }
    }

    #[test]
    fn a_lost_or_broken_part_does_not_mix_packets() {
        let mut joiner = Joiner::default();
        let (first, second) = (vec![1; 2000], vec![2; 2000]);
        assert_eq!(joiner.add(&split(&first, 1).unwrap()[0]), None);
        let parts = split(&second, 2).unwrap();
        assert_eq!(joiner.add(&parts[1]), None);
        assert_eq!(joiner.add(&parts[0]), Some(second));
        assert_eq!(joiner.add(&[]), None);
        assert_eq!(joiner.add(&[PART, 0, 0, 5, 2, 9]), None);
        assert_eq!(joiner.add(&[7, 7]), None);
        assert!(split(&vec![0; 1 << 20], 3).is_none());
    }
}
