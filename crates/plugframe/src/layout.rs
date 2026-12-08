//! The speaker layouts a plugin's main input and output take, and the speaker each of a layout's channels feeds.
//!
//! A layout's channels come in one order, plugframe's, whatever the format: the order of the WAVE channel mask, which
//! VST3 and CLAP keep. The AU and AAX adapters reorder their hosts' channels into it.

use crate::errors;

/// A speaker layout of a bus: its channels, each feeding one speaker, in the order its variant lists.
///
/// Ls and Rs are the surrounds of a layout without side surrounds, and the rear surrounds of one with them, Lss and
/// Rss. The heights are top front (Ltf, Rtf), top middle (Ltm, Rtm) and top rear (Ltr, Rtr); Lw and Rw are the wides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Layout {
    /// M
    Mono,
    /// L R
    Stereo,
    /// L R C
    Lcr,
    /// L R Ls Rs
    Quad,
    /// 5.0: L R C Ls Rs
    Surround50,
    /// 5.1: L R C LFE Ls Rs
    Surround51,
    /// 7.0: L R C Ls Rs Lss Rss
    Surround70,
    /// 7.1: L R C LFE Ls Rs Lss Rss
    Surround71,
    /// 5.1.2: L R C LFE Ls Rs Ltm Rtm
    Surround512,
    /// 5.1.4: L R C LFE Ls Rs Ltf Rtf Ltr Rtr
    Surround514,
    /// 7.1.2: L R C LFE Ls Rs Lss Rss Ltm Rtm
    Surround712,
    /// 7.1.4: L R C LFE Ls Rs Lss Rss Ltf Rtf Ltr Rtr
    Surround714,
    /// 9.1.6: L R C LFE Ls Rs Lss Rss Ltf Rtf Ltr Rtr Ltm Rtm Lw Rw
    Surround916,
}

/// The speaker a channel feeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Speaker {
    /// The one speaker of a mono layout (M).
    Mono,
    /// Front left (L).
    Left,
    /// Front right (R).
    Right,
    /// Front centre (C).
    Center,
    /// Low-frequency effects (LFE).
    Lfe,
    /// Surround left (Ls): the rear left where the layout has side surrounds.
    SurroundLeft,
    /// Surround right (Rs): the rear right where the layout has side surrounds.
    SurroundRight,
    /// Side surround left (Lss).
    SideLeft,
    /// Side surround right (Rss).
    SideRight,
    /// Top front left (Ltf).
    TopFrontLeft,
    /// Top front right (Rtf).
    TopFrontRight,
    /// Top middle left (Ltm).
    TopMiddleLeft,
    /// Top middle right (Rtm).
    TopMiddleRight,
    /// Top rear left (Ltr).
    TopRearLeft,
    /// Top rear right (Rtr).
    TopRearRight,
    /// Wide left (Lw).
    WideLeft,
    /// Wide right (Rw).
    WideRight,
}

use Speaker::{
    Center, Left, Lfe, Right, SideLeft, SideRight, SurroundLeft, SurroundRight, TopFrontLeft,
    TopFrontRight, TopMiddleLeft, TopMiddleRight, TopRearLeft, TopRearRight, WideLeft, WideRight,
};

impl Layout {
    /// The layout's channels.
    pub const fn channels(self) -> usize {
        self.speakers().len()
    }

    /// The speaker each of the layout's channels feeds, in its order.
    pub const fn speakers(self) -> &'static [Speaker] {
        match self {
            Self::Mono => &[Speaker::Mono],
            Self::Stereo => &[Left, Right],
            Self::Lcr => &[Left, Right, Center],
            Self::Quad => &[Left, Right, SurroundLeft, SurroundRight],
            Self::Surround50 => &[Left, Right, Center, SurroundLeft, SurroundRight],
            Self::Surround51 => &[Left, Right, Center, Lfe, SurroundLeft, SurroundRight],
            Self::Surround70 => &[
                Left,
                Right,
                Center,
                SurroundLeft,
                SurroundRight,
                SideLeft,
                SideRight,
            ],
            Self::Surround71 => &[
                Left,
                Right,
                Center,
                Lfe,
                SurroundLeft,
                SurroundRight,
                SideLeft,
                SideRight,
            ],
            Self::Surround512 => &[
                Left,
                Right,
                Center,
                Lfe,
                SurroundLeft,
                SurroundRight,
                TopMiddleLeft,
                TopMiddleRight,
            ],
            Self::Surround514 => &[
                Left,
                Right,
                Center,
                Lfe,
                SurroundLeft,
                SurroundRight,
                TopFrontLeft,
                TopFrontRight,
                TopRearLeft,
                TopRearRight,
            ],
            Self::Surround712 => &[
                Left,
                Right,
                Center,
                Lfe,
                SurroundLeft,
                SurroundRight,
                SideLeft,
                SideRight,
                TopMiddleLeft,
                TopMiddleRight,
            ],
            Self::Surround714 => &[
                Left,
                Right,
                Center,
                Lfe,
                SurroundLeft,
                SurroundRight,
                SideLeft,
                SideRight,
                TopFrontLeft,
                TopFrontRight,
                TopRearLeft,
                TopRearRight,
            ],
            Self::Surround916 => &[
                Left,
                Right,
                Center,
                Lfe,
                SurroundLeft,
                SurroundRight,
                SideLeft,
                SideRight,
                TopFrontLeft,
                TopFrontRight,
                TopRearLeft,
                TopRearRight,
                TopMiddleLeft,
                TopMiddleRight,
                WideLeft,
                WideRight,
            ],
        }
    }

    /// The channel that feeds `speaker`; `None` where the layout has no such speaker.
    pub fn index(self, speaker: Speaker) -> Option<usize> {
        self.speakers().iter().position(|&each| each == speaker)
    }
}

/// The most channels a layout has: 9.1.6's.
pub(crate) const MAX_CHANNELS: usize = Layout::Surround916.channels();

/// Checks a plugin's layouts as it builds: at least one, none twice.
pub(crate) const fn check(layouts: &[Layout]) {
    if layouts.is_empty() {
        panic!("{}", errors::LAYOUTS_NONE);
    }
    let mut each = 0;
    while each < layouts.len() {
        let mut other = each + 1;
        while other < layouts.len() {
            if layouts[each] as u8 == layouts[other] as u8 {
                panic!("{}", errors::LAYOUTS_REPEATED);
            }
            other += 1;
        }
        each += 1;
    }
}

/// The layout of `layouts` a host that does not choose one gets: stereo where they have it, or else the first.
pub(crate) fn default_of(layouts: &[Layout]) -> Layout {
    if layouts.contains(&Layout::Stereo) {
        Layout::Stereo
    } else {
        layouts[0]
    }
}

/// Whether a key input of a plugin whose main layouts are `layouts` takes `key`: mono, stereo, or one of them.
pub(crate) fn takes_key(layouts: &[Layout], key: Layout) -> bool {
    matches!(key, Layout::Mono | Layout::Stereo) || layouts.contains(&key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Layout; 13] = [
        Layout::Mono,
        Layout::Stereo,
        Layout::Lcr,
        Layout::Quad,
        Layout::Surround50,
        Layout::Surround51,
        Layout::Surround70,
        Layout::Surround71,
        Layout::Surround512,
        Layout::Surround514,
        Layout::Surround712,
        Layout::Surround714,
        Layout::Surround916,
    ];

    #[test]
    fn each_layout_has_its_channels_and_each_speaker_once() {
        let channels: Vec<_> = ALL.iter().map(|layout| layout.channels()).collect();
        assert_eq!(channels, [1, 2, 3, 4, 5, 6, 7, 8, 8, 10, 10, 12, 16]);
        for layout in ALL {
            for (channel, &speaker) in layout.speakers().iter().enumerate() {
                assert_eq!(layout.index(speaker), Some(channel), "{layout:?}");
            }
        }
    }

    #[test]
    fn a_speaker_a_layout_lacks_has_no_channel() {
        assert_eq!(Layout::Surround50.index(Speaker::Lfe), None);
        assert_eq!(Layout::Surround51.index(Speaker::Lfe), Some(3));
        assert_eq!(Layout::Surround714.index(Speaker::SideLeft), Some(6));
    }

    #[test]
    fn a_host_that_chooses_none_gets_stereo_or_else_the_first() {
        assert_eq!(default_of(&[Layout::Mono, Layout::Stereo]), Layout::Stereo);
        assert_eq!(
            default_of(&[Layout::Surround51, Layout::Surround714]),
            Layout::Surround51
        );
    }

    #[test]
    fn a_key_takes_mono_stereo_and_the_main_layouts() {
        let layouts = [Layout::Surround51];
        assert!(takes_key(&layouts, Layout::Mono));
        assert!(takes_key(&layouts, Layout::Stereo));
        assert!(takes_key(&layouts, Layout::Surround51));
        assert!(!takes_key(&layouts, Layout::Surround714));
    }
}
