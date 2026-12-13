//! Speaker layouts as AAX stem formats. A stem's channels come in Pro Tools' film order, centre after left, which for
//! every layout with a centre is not plugframe's: the glue reorders them as the stem's speakers say.

use plugframe::wrapper::MAX_CHANNELS;
use plugframe::{Layout, Speaker, panics};

use super::layout::{self, PF_LAYOUT_NONE};

/// A layout's AAX stem format, and its speakers in the stem's order.
struct Stem {
    layout: Layout,
    format: u32,
    speakers: &'static [Speaker],
}

/// The SDK's `AAX_STEM_FORMAT(index, channels)`.
const fn format(index: u32, channels: u32) -> u32 {
    index << 16 | channels
}

use Speaker::{
    Center as C, Left as L, Lfe, Mono as M, Right as R, SideLeft as Lss, SideRight as Rss,
    SurroundLeft as Ls, SurroundRight as Rs, TopFrontLeft as Ltf, TopFrontRight as Rtf,
    TopMiddleLeft as Ltm, TopMiddleRight as Rtm, TopRearLeft as Ltr, TopRearRight as Rtr,
    WideLeft as Lw, WideRight as Rw,
};

/// Each layout's stem, the SDK's `AAX_EStemFormat` with the order its comment gives. The 7.x stems' Lsr and Rsr are
/// plugframe's Ls and Rs, and their Lss and Rss its sides; 7.1.2's Lts and Rts are its Ltm and Rtm.
const STEMS: [Stem; 13] = [
    Stem {
        layout: Layout::Mono,
        format: format(0, 1),
        speakers: &[M],
    },
    Stem {
        layout: Layout::Stereo,
        format: format(1, 2),
        speakers: &[L, R],
    },
    // LCR
    Stem {
        layout: Layout::Lcr,
        format: format(2, 3),
        speakers: &[L, C, R],
    },
    // Quad
    Stem {
        layout: Layout::Quad,
        format: format(4, 4),
        speakers: &[L, R, Ls, Rs],
    },
    // 5_0
    Stem {
        layout: Layout::Surround50,
        format: format(5, 5),
        speakers: &[L, C, R, Ls, Rs],
    },
    // 5_1
    Stem {
        layout: Layout::Surround51,
        format: format(6, 6),
        speakers: &[L, C, R, Ls, Rs, Lfe],
    },
    // 7_0_DTS
    Stem {
        layout: Layout::Surround70,
        format: format(11, 7),
        speakers: &[L, C, R, Lss, Rss, Ls, Rs],
    },
    // 7_1_DTS
    Stem {
        layout: Layout::Surround71,
        format: format(12, 8),
        speakers: &[L, C, R, Lss, Rss, Ls, Rs, Lfe],
    },
    // 5_1_2
    Stem {
        layout: Layout::Surround512,
        format: format(22, 8),
        speakers: &[L, C, R, Ls, Rs, Lfe, Ltm, Rtm],
    },
    // 5_1_4
    Stem {
        layout: Layout::Surround514,
        format: format(24, 10),
        speakers: &[L, C, R, Ls, Rs, Lfe, Ltf, Rtf, Ltr, Rtr],
    },
    // 7_1_2
    Stem {
        layout: Layout::Surround712,
        format: format(13, 10),
        speakers: &[L, C, R, Lss, Rss, Ls, Rs, Lfe, Ltm, Rtm],
    },
    // 7_1_4
    Stem {
        layout: Layout::Surround714,
        format: format(26, 12),
        speakers: &[L, C, R, Lss, Rss, Ls, Rs, Lfe, Ltf, Rtf, Ltr, Rtr],
    },
    // 9_1_6
    Stem {
        layout: Layout::Surround916,
        format: format(30, 16),
        speakers: &[
            L, C, R, Lw, Rw, Lss, Rss, Ls, Rs, Lfe, Ltf, Rtf, Ltm, Rtm, Ltr, Rtr,
        ],
    },
];

/// The AAX stem format of the layout numbered `layout`; 0 for none.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub extern "C" fn plugframe_aax_stem(layout: u32) -> u32 {
    layout::layout(layout)
        .and_then(|layout| STEMS.iter().find(|stem| stem.layout == layout))
        .map_or(0, |stem| stem.format)
}

/// The number of the layout whose AAX stem format is `stem`, and in `order`, for each of its channels in plugframe's
/// order, the stem's channel it is; `PF_LAYOUT_NONE` for a stem of no layout, `order` left as it is.
///
/// # Safety
///
/// `order` holds `PF_MAX_CHANNELS` writable indices.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub unsafe extern "C" fn plugframe_aax_layout(stem: u32, order: *mut u32) -> u32 {
    panics::caught(PF_LAYOUT_NONE, || {
        let Some((layout, channels)) = stem_layout(stem) else {
            return PF_LAYOUT_NONE;
        };
        if order.is_null() {
            return PF_LAYOUT_NONE;
        }
        for (index, &channel) in channels.iter().take(layout.channels()).enumerate() {
            // SAFETY: the caller passes `PF_MAX_CHANNELS` indices, and a layout has no more channels.
            unsafe { *order.add(index) = channel as u32 };
        }
        layout::number(layout)
    })
}

/// The layout whose stem format is `format`, and for each of its channels in plugframe's order, the stem's channel it
/// is; `None` for a stem of no layout.
fn stem_layout(format: u32) -> Option<(Layout, [usize; MAX_CHANNELS])> {
    let stem = STEMS.iter().find(|stem| stem.format == format)?;
    let mut order = [0; MAX_CHANNELS];
    for (index, speaker) in stem.layout.speakers().iter().enumerate() {
        order[index] = stem.speakers.iter().position(|each| each == speaker)?;
    }
    Some((stem.layout, order))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_layout_has_a_stem_of_its_speakers() {
        for (number, stem) in STEMS.iter().enumerate() {
            assert_eq!(layout::layout(number as u32), Some(stem.layout));
            assert_eq!(plugframe_aax_stem(number as u32), stem.format);
            assert_eq!(stem.format & 0xFFFF, stem.layout.channels() as u32);
            let mut speakers = stem.speakers.to_vec();
            let mut theirs = stem.layout.speakers().to_vec();
            speakers.sort_by_key(|speaker| *speaker as usize);
            theirs.sort_by_key(|speaker| *speaker as usize);
            assert_eq!(speakers, theirs, "{:?}", stem.layout);
        }
        assert_eq!(plugframe_aax_stem(PF_LAYOUT_NONE), 0);
    }

    /// The layout and order of `stem`.
    fn read(stem: u32) -> (u32, Vec<u32>) {
        let mut order = [u32::MAX; MAX_CHANNELS];
        // SAFETY: `order` holds `MAX_CHANNELS` indices.
        let number = unsafe { plugframe_aax_layout(stem, order.as_mut_ptr()) };
        let channels = plugframe_aax_stem(number) as usize & 0xFFFF;
        (number, order[..channels].to_vec())
    }

    #[test]
    fn a_stem_s_channels_are_taken_in_plugframe_s_order() {
        let number = layout::number;
        assert_eq!(read(format(0, 1)), (number(Layout::Mono), vec![0]));
        assert_eq!(read(format(1, 2)), (number(Layout::Stereo), vec![0, 1]));
        // L C R Ls Rs LFE, read as L R C LFE Ls Rs.
        assert_eq!(
            read(format(6, 6)),
            (number(Layout::Surround51), vec![0, 2, 1, 5, 3, 4])
        );
        // L C R Lss Rss Lsr Rsr LFE, read as L R C LFE Ls(r) Rs(r) Lss Rss.
        assert_eq!(
            read(format(12, 8)),
            (number(Layout::Surround71), vec![0, 2, 1, 7, 5, 6, 3, 4])
        );
        // L C R Lw Rw Lss Rss Lsr Rsr LFE Ltf Rtf Ltm Rtm Ltr Rtr, read as plugframe's L R C LFE Ls Rs Lss Rss Ltf Rtf
        // Ltr Rtr Ltm Rtm Lw Rw.
        assert_eq!(
            read(format(30, 16)),
            (
                number(Layout::Surround916),
                vec![0, 2, 1, 9, 7, 8, 5, 6, 10, 11, 14, 15, 12, 13, 3, 4]
            )
        );
    }

    #[test]
    fn a_stem_of_no_layout_is_none() {
        let mut order = [7; MAX_CHANNELS];
        // LCRS, and the SDK's Any.
        for stem in [format(3, 4), 0xFFFF_0000] {
            // SAFETY: `order` holds `MAX_CHANNELS` indices.
            let number = unsafe { plugframe_aax_layout(stem, order.as_mut_ptr()) };
            assert_eq!(number, PF_LAYOUT_NONE);
        }
        assert_eq!(order, [7; MAX_CHANNELS]);
    }
}
