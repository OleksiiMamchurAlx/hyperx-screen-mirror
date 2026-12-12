#![forbid(unsafe_op_in_unsafe_fn)]

pub const LED_POSITIONS: usize = 144;
pub const FEATURE_BYTES: usize = 65;
pub const REPORTS_PER_FRAME: usize = 10;
pub type Frame = [[u8; 3]; LED_POSITIONS];
pub type FeatureReport = [u8; FEATURE_BYTES];

pub fn encode_volatile_frame(frame: &Frame) -> [FeatureReport; REPORTS_PER_FRAME] {
    let mut reports = [[0; FEATURE_BYTES]; REPORTS_PER_FRAME];
    // A new live color frame consists of an F2 header and nine sixteen-color reports.
    reports[0][1..3].copy_from_slice(&[0x04, 0xf2]);
    reports[0][9] = 9;
    let (color_groups, _) = frame.as_chunks::<16>();
    for (report, colors) in reports[1..].iter_mut().zip(color_groups) {
        let (color_fields, _) = report[1..].as_chunks_mut::<4>();
        for (field, rgb) in color_fields.iter_mut().zip(colors) {
            field[0] = 0x81;
            field[1..].copy_from_slice(rgb);
        }
    }
    reports
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod host;

#[cfg(all(windows, target_arch = "x86_64"))]
pub use host::{LiveOutput, Metadata, probe};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_and_color_reports_have_exact_sizes_and_only_live_opcodes() {
        let reports = encode_volatile_frame(&[[31, 47, 83]; LED_POSITIONS]);
        let mut expected_init = [0; 65];
        expected_init[1] = 4;
        expected_init[2] = 0xf2;
        expected_init[9] = 9;
        assert_eq!(reports[0], expected_init);
        for report in &reports[1..] {
            assert_eq!(report[0], 0);
            assert!(
                report[1..]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|entry| *entry == [0x81, 31, 47, 83])
            );
        }
    }

    #[test]
    fn packet_boundaries_preserve_all_rgb_ordering() {
        let frame = std::array::from_fn(|i| [i as u8, (i + 1) as u8, (i + 2) as u8]);
        let reports = encode_volatile_frame(&frame);
        let positions: Vec<_> = reports[1..]
            .iter()
            .flat_map(|report| {
                report[1..]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|x| [x[1], x[2], x[3]])
            })
            .collect();
        assert_eq!(positions, frame);
    }
}
