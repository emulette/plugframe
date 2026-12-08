//! The gain's analysis keeps the peak of the last clip analysed, as its analysis AudioSuite plugin runs it.

use plugframe::{Layout, Plugin};
use plugframe_probe::Probe;

const ANALYSES: &str = "the gain has an analysis";

#[test]
fn the_last_clip_s_peak_is_kept() {
    let gain = Probe::new();
    assert_eq!(gain.last_peak_db(), None);
    let mut analysis = gain.analysis().expect(ANALYSES);
    analysis.begin_run();
    for peak in [0.5f32, 0.25] {
        assert!(analysis.begin_clip(48_000.0, Layout::Stereo));
        analysis.add(&[&[0.1, -peak], &[0.0, 0.05]]);
        analysis.add(&[&[0.0], &[0.0]]);
        analysis.end_clip();
    }
    let db = gain.last_peak_db().expect(ANALYSES);
    assert!((db - 20.0 * 0.25f64.log10()).abs() < 1e-9);
}
