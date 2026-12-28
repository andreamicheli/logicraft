//! What goes into a unit's side chain (input element 1): which channel counts to offer it and how the key's channels
//! map onto them. No FFI here, so it is tested on every platform.

/// The channel counts to offer the side chain, best first: the unit's main count, then stereo, then mono.
pub(crate) fn channel_choices(main: usize) -> impl Iterator<Item = usize> {
    [Some(main), (main != 2).then_some(2), (main != 1).then_some(1)].into_iter().flatten().filter(|&c| c > 0)
}

/// Fills channel `ch` of a side chain of `channels` channels with `dst.len()` frames of `src` from `start`. A mono
/// side chain hears the mean of all the key's channels; otherwise channels go across, the last repeating.
pub(crate) fn fill(dst: &mut [f32], ch: usize, channels: usize, src: &[Vec<f32>], start: usize) {
    dst.fill(0.0);
    let mut add = |from: &Vec<f32>, gain: f32| {
        for (d, s) in dst.iter_mut().zip(from.iter().skip(start)) {
            *d += s * gain;
        }
    };
    if channels == 1 {
        let gain = 1.0 / src.len().max(1) as f32;
        src.iter().for_each(|c| add(c, gain));
    } else if let Some(from) = src.get(ch.min(src.len().saturating_sub(1))) {
        add(from, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_mapped_onto_the_side_chains_channels() {
        let offered = |main| channel_choices(main).collect::<Vec<_>>();
        assert_eq!((offered(2), offered(1), offered(6)), (vec![2, 1], vec![1, 2], vec![6, 2, 1]));
        let key = vec![vec![1.0, 2.0, 3.0], vec![3.0, 4.0, 5.0]];
        let filled = |ch, channels, src: &[Vec<f32>], start| {
            let mut out = [9.0; 2];
            fill(&mut out, ch, channels, src, start);
            out
        };
        assert_eq!(filled(0, 1, &key, 1), [3.0, 4.0], "mono hears both channels");
        assert_eq!(filled(1, 2, &key, 0), [3.0, 4.0]);
        assert_eq!(filled(1, 2, &key[..1], 0), [1.0, 2.0], "a mono key reaches every channel");
        assert_eq!(filled(0, 2, &key, 2), [3.0, 0.0], "past the end of the key is silence");
        assert_eq!(filled(0, 2, &[], 0), [0.0, 0.0]);
    }
}
