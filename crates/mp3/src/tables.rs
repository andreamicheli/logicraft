//! Constant tables of ISO/IEC 11172-3 (MPEG-1 Audio) that Layer III needs. The numbers of
//! [`WINDOW_HALF`], the long scalefactor bands and [`SLEN`] are copied from craft-audio
//! (`crates/audio/src/mp3/tables.rs`); see the README.

use std::sync::OnceLock;

/// Bit rates in kbit/s by `bitrate_index` 1 to 14 (§2.4.2.3).
pub(crate) const BITRATES: [u32; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];

/// Sample rates in Hz by `sampling_frequency` (§2.4.2.3).
pub(crate) const RATES: [u32; 3] = [44_100, 48_000, 32_000];

/// Boundaries of the 22 long scalefactor bands, by `sampling_frequency` (Table 3-B.8). The last
/// band has no scalefactor of its own.
pub(crate) const LONG_BANDS: [[u16; 23]; 3] = [
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342, 418, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330, 384, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448, 550, 576],
];

/// Boundaries of the 13 short scalefactor bands over the 192 lines of one short window (Table 3-B.8).
pub(crate) const SHORT_BANDS: [[u16; 14]; 3] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
];

/// Bits per scalefactor of the lower and the upper bands by `scalefac_compress` (§2.4.2.7).
pub(crate) const SLEN: [(u32, u32); 16] =
    [(0, 0), (0, 1), (0, 2), (0, 3), (3, 0), (1, 1), (1, 2), (1, 3), (2, 1), (2, 2), (2, 3), (3, 1), (3, 2), (3, 3), (4, 2), (4, 3)];

/// What `preflag` adds to the long scalefactors (Table 3-B.6).
pub(crate) const PRETAB: [u8; 22] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0];

/// The first half of the synthesis window (Table 3-B.3) in units of 2^-16. The analysis window
/// (Table 3-C.1) is the same prototype divided by 32.
const WINDOW_HALF: [i32; 257] = [
    0, -1, -1, -1, -1, -1, -1, -2, -2, -2, -2, -3, -3, -4, -4, -5, //
    -5, -6, -7, -7, -8, -9, -10, -11, -13, -14, -16, -17, -19, -21, -24, -26, //
    -29, -31, -35, -38, -41, -45, -49, -53, -58, -63, -68, -73, -79, -85, -91, -97, //
    -104, -111, -117, -125, -132, -139, -147, -154, -161, -169, -176, -183, -190, -196, -202, -208, //
    213, 218, 222, 225, 227, 228, 228, 227, 224, 221, 215, 208, 200, 189, 177, 163, //
    146, 127, 106, 83, 57, 29, -2, -36, -72, -111, -153, -197, -244, -294, -347, -401, //
    -459, -519, -581, -645, -711, -779, -848, -919, -991, -1064, -1137, -1210, -1283, -1356, -1428, -1498, //
    -1567, -1634, -1698, -1759, -1817, -1870, -1919, -1962, -2001, -2032, -2057, -2075, -2085, -2087, -2080, -2063, //
    2037, 2000, 1952, 1893, 1822, 1739, 1644, 1535, 1414, 1280, 1131, 970, 794, 605, 402, 185, //
    -45, -288, -545, -814, -1095, -1388, -1692, -2006, -2330, -2663, -3004, -3351, -3705, -4063, -4425, -4788, //
    -5153, -5517, -5879, -6237, -6589, -6935, -7271, -7597, -7910, -8209, -8491, -8755, -8998, -9219, -9416, -9585, //
    -9727, -9838, -9916, -9959, -9966, -9935, -9863, -9750, -9592, -9389, -9139, -8840, -8492, -8092, -7640, -7134, //
    6574, 5959, 5288, 4561, 3776, 2935, 2037, 1082, 70, -998, -2122, -3300, -4533, -5818, -7154, -8540, //
    -9975, -11455, -12980, -14548, -16155, -17799, -19478, -21189, -22929, -24694, -26482, -28289, -30112, -31947, -33791, -35640, //
    -37489, -39336, -41176, -43006, -44821, -46617, -48390, -50137, -51853, -53534, -55178, -56778, -58333, -59838, -61289, -62684, //
    -64019, -65290, -66494, -67629, -68692, -69679, -70590, -71420, -72169, -72835, -73415, -73908, -74313, -74630, -74856, -74992, //
    75038,
];

/// The 512 analysis window coefficients `C[i]` (Table 3-C.1): the prototype filter is symmetric,
/// and every other block of 64 is negated.
pub(crate) fn analysis_window() -> [f32; 512] {
    std::array::from_fn(|i| {
        let (j, sign) = if i <= 256 { (i, 1.0) } else { (512 - i, if i % 64 == 0 { 1.0 } else { -1.0 }) };
        sign * WINDOW_HALF[j] as f32 / (65_536.0 * 32.0)
    })
}

/// The alias-reduction butterflies `(cs, ca)` (Table 3-B.9).
pub(crate) fn alias_coefficients() -> [(f32, f32); 8] {
    [-0.6f64, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037].map(|c| {
        let n = (1.0 + c * c).sqrt();
        ((1.0 / n) as f32, (c / n) as f32)
    })
}

/// The largest quantized magnitude: 15 plus the 13 `linbits` of table 23.
pub(crate) const MAX_QUANT: usize = 8206;

/// `i^(4/3)` for every quantized magnitude.
pub(crate) fn pow43() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| (0..=MAX_QUANT).map(|i| (i as f64).powf(4.0 / 3.0) as f32).collect())
}

/// The threshold of hearing in quiet at `hz`, dB SPL (Terhardt's approximation).
pub(crate) fn threshold_in_quiet_db(hz: f64) -> f64 {
    let k = hz.max(20.0) / 1000.0;
    3.64 * k.powf(-0.8) - 6.5 * (-0.6 * (k - 3.3) * (k - 3.3)).exp() + 0.001 * k.powi(4)
}

/// Critical-band rate of `hz` in Bark (Zwicker and Terhardt).
pub(crate) fn bark(hz: f64) -> f64 {
    13.0 * (0.000_76 * hz).atan() + 3.5 * (hz / 7500.0).powi(2).atan()
}
