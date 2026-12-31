//! The clip analysis as Pro Tools drives it: a run over clips of different formats, each handed over block by block,
//! and what the plugin keeps of the last run.

use plugframe::{Analysis, Layout, Plugin};
use plugframe_example_analysis::ClipAnalysis;

/// The frames in a block the host hands over. No clip's length is a multiple of it, so each clip's last block is short.
const BLOCK: usize = 1_000;

/// Runs one clip of `layout`, one vector of samples a channel, through `analysis`.
fn clip(analysis: &mut dyn Analysis, sample_rate: f64, layout: Layout, channels: &[Vec<f32>]) {
    assert!(analysis.begin_clip(sample_rate, layout));
    let frames = channels[0].len();
    for start in (0..frames).step_by(BLOCK) {
        let end = (start + BLOCK).min(frames);
        let block: Vec<&[f32]> = channels
            .iter()
            .map(|channel| &channel[start..end])
            .collect();
        analysis.add(&block);
    }
    analysis.end_clip();
}

/// A stereo clip of 0.1 s at 48 kHz, whose every sample is 0.5 or -0.5.
fn square_wave() -> Vec<Vec<f32>> {
    let channel: Vec<f32> = (0..4_800)
        .map(|frame| if frame % 2 == 0 { 0.5 } else { -0.5 })
        .collect();
    vec![channel.clone(), channel]
}

/// A mono clip of 0.5 s at 44.1 kHz, silent but for one full-scale sample.
fn click() -> Vec<Vec<f32>> {
    let mut channel = vec![0.0; 22_050];
    channel[100] = 1.0;
    vec![channel]
}

fn assert_close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} is not {expected}"
    );
}

#[test]
fn a_run_measures_each_clip() {
    let plugin = ClipAnalysis::new();
    let mut analysis = plugin.analysis().expect("the plugin makes an analysis");
    assert!(plugin.results().clips().is_empty());
    analysis.begin_run();
    clip(analysis.as_mut(), 48_000.0, Layout::Stereo, &square_wave());
    clip(analysis.as_mut(), 44_100.0, Layout::Mono, &click());
    let clips = plugin.results().clips();
    assert_eq!(clips.len(), 2);
    // Every sample of the square wave has the same magnitude, so its peak and RMS level agree.
    assert_close(clips[0].peak_db, 20.0 * 0.5f64.log10());
    assert_close(clips[0].rms_db, 20.0 * 0.5f64.log10());
    assert_close(clips[0].seconds, 0.1);
    // The click's one sample is full scale, and its mean square is 1 in 22,050.
    assert_close(clips[1].peak_db, 0.0);
    assert_close(clips[1].rms_db, -10.0 * 22_050f64.log10());
    assert_close(clips[1].seconds, 0.5);
}

#[test]
fn a_new_run_replaces_the_clips_of_the_last() {
    let plugin = ClipAnalysis::new();
    let mut analysis = plugin.analysis().expect("the plugin makes an analysis");
    analysis.begin_run();
    clip(analysis.as_mut(), 48_000.0, Layout::Stereo, &square_wave());
    clip(analysis.as_mut(), 44_100.0, Layout::Mono, &click());
    analysis.begin_run();
    assert!(plugin.results().clips().is_empty());
    clip(analysis.as_mut(), 44_100.0, Layout::Mono, &click());
    let clips = plugin.results().clips();
    assert_eq!(clips.len(), 1);
    assert_close(clips[0].seconds, 0.5);
}

#[test]
fn a_clip_without_a_level_measures_negative_infinity() {
    // Silence, samples that are no level, and no samples.
    for (sample, frames) in [
        (0.0, 2_500),
        (f32::NAN, 2_500),
        (f32::INFINITY, 2_500),
        (0.0, 0),
    ] {
        let plugin = ClipAnalysis::new();
        let mut analysis = plugin.analysis().expect("the plugin makes an analysis");
        analysis.begin_run();
        clip(
            analysis.as_mut(),
            48_000.0,
            Layout::Stereo,
            &[vec![sample; frames], vec![sample; frames]],
        );
        let clips = plugin.results().clips();
        assert_eq!(clips[0].peak_db, f64::NEG_INFINITY, "{frames} of {sample}");
        assert_eq!(clips[0].rms_db, f64::NEG_INFINITY, "{frames} of {sample}");
        assert_close(clips[0].seconds, frames as f64 / 48_000.0);
    }
}
