//! The speaker layouts a plugin's main input and output take, and the speaker each of a layout's channels feeds.
//!
//! A layout's channels come in one order, plugframe's, whatever the format: for speakers the order of the WAVE channel
//! mask, which VST3 and CLAP keep, and for ambisonics the Ambisonic Channel Number's (ACN). The AU and AAX adapters
//! reorder their hosts' channels into it.

/// A speaker layout of a bus: its channels, each feeding one speaker, in the order its variant lists, or an ambisonic
/// order's, each a component of the sound field.
///
/// Ls and Rs are the surrounds of a layout without side surrounds, and the rear surrounds of one with them, Lss and
/// Rss. The heights are top front (Ltf, Rtf), top middle (Ltm, Rtm) and top rear (Ltr, Rtr); Lw and Rw are the wides,
/// Lc and Rc left and right of centre, behind the screen, and Cs the centre surround. A VST3 host may give a layout
/// with wides as ITU's of the same name, whose pair is left and right of centre: its channels are the wides here.
/// The ambisonic layouts are of the first to the seventh order, their components in ACN order and SN3D normalized
/// (AmbiX), as `Speaker::Acn0` and on.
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
    /// 7.0.2: L R C Ls Rs Lss Rss Ltm Rtm
    Surround702,
    /// 7.1.6: L R C LFE Ls Rs Lss Rss Ltf Rtf Ltr Rtr Ltm Rtm
    Surround716,
    /// L R C Cs
    Lcrs,
    /// 6.0: L R C Ls Rs Cs
    Surround60,
    /// 6.1: L R C LFE Ls Rs Cs
    Surround61,
    /// 7.0 SDDS: L R C Ls Rs Lc Rc
    Surround70Sdds,
    /// 7.1 SDDS: L R C LFE Ls Rs Lc Rc
    Surround71Sdds,
    /// 5.0.2: L R C Ls Rs Ltm Rtm
    Surround502,
    /// 5.0.4: L R C Ls Rs Ltf Rtf Ltr Rtr
    Surround504,
    /// 7.0.4: L R C Ls Rs Lss Rss Ltf Rtf Ltr Rtr
    Surround704,
    /// 7.0.6: L R C Ls Rs Lss Rss Ltf Rtf Ltr Rtr Ltm Rtm
    Surround706,
    /// 9.0.4: L R C Ls Rs Lss Rss Ltf Rtf Ltr Rtr Lw Rw
    Surround904,
    /// 9.1.4: L R C LFE Ls Rs Lss Rss Ltf Rtf Ltr Rtr Lw Rw
    Surround914,
    /// 9.0.6: L R C Ls Rs Lss Rss Ltf Rtf Ltr Rtr Ltm Rtm Lw Rw
    Surround906,
    /// First-order ambisonics: ACN 0 to 3, four channels.
    Ambisonics1,
    /// Second-order ambisonics: ACN 0 to 8, nine channels.
    Ambisonics2,
    /// Third-order ambisonics: ACN 0 to 15, sixteen channels.
    Ambisonics3,
    /// Fourth-order ambisonics: ACN 0 to 24, twenty-five channels.
    Ambisonics4,
    /// Fifth-order ambisonics: ACN 0 to 35, thirty-six channels.
    Ambisonics5,
    /// Sixth-order ambisonics: ACN 0 to 48, forty-nine channels.
    Ambisonics6,
    /// Seventh-order ambisonics: ACN 0 to 63, sixty-four channels.
    Ambisonics7,
}

/// The speaker a channel feeds, or the ambisonic component it is.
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
    /// Left of centre (Lc), between L and C.
    LeftCenter,
    /// Right of centre (Rc), between C and R.
    RightCenter,
    /// Centre surround (Cs), behind the listener.
    SurroundCenter,
    /// Ambisonic component 0, by its Ambisonic Channel Number (W, the omnidirectional one).
    Acn0,
    /// Ambisonic component 1, by its Ambisonic Channel Number.
    Acn1,
    /// Ambisonic component 2, by its Ambisonic Channel Number.
    Acn2,
    /// Ambisonic component 3, by its Ambisonic Channel Number.
    Acn3,
    /// Ambisonic component 4, by its Ambisonic Channel Number.
    Acn4,
    /// Ambisonic component 5, by its Ambisonic Channel Number.
    Acn5,
    /// Ambisonic component 6, by its Ambisonic Channel Number.
    Acn6,
    /// Ambisonic component 7, by its Ambisonic Channel Number.
    Acn7,
    /// Ambisonic component 8, by its Ambisonic Channel Number.
    Acn8,
    /// Ambisonic component 9, by its Ambisonic Channel Number.
    Acn9,
    /// Ambisonic component 10, by its Ambisonic Channel Number.
    Acn10,
    /// Ambisonic component 11, by its Ambisonic Channel Number.
    Acn11,
    /// Ambisonic component 12, by its Ambisonic Channel Number.
    Acn12,
    /// Ambisonic component 13, by its Ambisonic Channel Number.
    Acn13,
    /// Ambisonic component 14, by its Ambisonic Channel Number.
    Acn14,
    /// Ambisonic component 15, by its Ambisonic Channel Number.
    Acn15,
    /// Ambisonic component 16, by its Ambisonic Channel Number.
    Acn16,
    /// Ambisonic component 17, by its Ambisonic Channel Number.
    Acn17,
    /// Ambisonic component 18, by its Ambisonic Channel Number.
    Acn18,
    /// Ambisonic component 19, by its Ambisonic Channel Number.
    Acn19,
    /// Ambisonic component 20, by its Ambisonic Channel Number.
    Acn20,
    /// Ambisonic component 21, by its Ambisonic Channel Number.
    Acn21,
    /// Ambisonic component 22, by its Ambisonic Channel Number.
    Acn22,
    /// Ambisonic component 23, by its Ambisonic Channel Number.
    Acn23,
    /// Ambisonic component 24, by its Ambisonic Channel Number.
    Acn24,
    /// Ambisonic component 25, by its Ambisonic Channel Number.
    Acn25,
    /// Ambisonic component 26, by its Ambisonic Channel Number.
    Acn26,
    /// Ambisonic component 27, by its Ambisonic Channel Number.
    Acn27,
    /// Ambisonic component 28, by its Ambisonic Channel Number.
    Acn28,
    /// Ambisonic component 29, by its Ambisonic Channel Number.
    Acn29,
    /// Ambisonic component 30, by its Ambisonic Channel Number.
    Acn30,
    /// Ambisonic component 31, by its Ambisonic Channel Number.
    Acn31,
    /// Ambisonic component 32, by its Ambisonic Channel Number.
    Acn32,
    /// Ambisonic component 33, by its Ambisonic Channel Number.
    Acn33,
    /// Ambisonic component 34, by its Ambisonic Channel Number.
    Acn34,
    /// Ambisonic component 35, by its Ambisonic Channel Number.
    Acn35,
    /// Ambisonic component 36, by its Ambisonic Channel Number.
    Acn36,
    /// Ambisonic component 37, by its Ambisonic Channel Number.
    Acn37,
    /// Ambisonic component 38, by its Ambisonic Channel Number.
    Acn38,
    /// Ambisonic component 39, by its Ambisonic Channel Number.
    Acn39,
    /// Ambisonic component 40, by its Ambisonic Channel Number.
    Acn40,
    /// Ambisonic component 41, by its Ambisonic Channel Number.
    Acn41,
    /// Ambisonic component 42, by its Ambisonic Channel Number.
    Acn42,
    /// Ambisonic component 43, by its Ambisonic Channel Number.
    Acn43,
    /// Ambisonic component 44, by its Ambisonic Channel Number.
    Acn44,
    /// Ambisonic component 45, by its Ambisonic Channel Number.
    Acn45,
    /// Ambisonic component 46, by its Ambisonic Channel Number.
    Acn46,
    /// Ambisonic component 47, by its Ambisonic Channel Number.
    Acn47,
    /// Ambisonic component 48, by its Ambisonic Channel Number.
    Acn48,
    /// Ambisonic component 49, by its Ambisonic Channel Number.
    Acn49,
    /// Ambisonic component 50, by its Ambisonic Channel Number.
    Acn50,
    /// Ambisonic component 51, by its Ambisonic Channel Number.
    Acn51,
    /// Ambisonic component 52, by its Ambisonic Channel Number.
    Acn52,
    /// Ambisonic component 53, by its Ambisonic Channel Number.
    Acn53,
    /// Ambisonic component 54, by its Ambisonic Channel Number.
    Acn54,
    /// Ambisonic component 55, by its Ambisonic Channel Number.
    Acn55,
    /// Ambisonic component 56, by its Ambisonic Channel Number.
    Acn56,
    /// Ambisonic component 57, by its Ambisonic Channel Number.
    Acn57,
    /// Ambisonic component 58, by its Ambisonic Channel Number.
    Acn58,
    /// Ambisonic component 59, by its Ambisonic Channel Number.
    Acn59,
    /// Ambisonic component 60, by its Ambisonic Channel Number.
    Acn60,
    /// Ambisonic component 61, by its Ambisonic Channel Number.
    Acn61,
    /// Ambisonic component 62, by its Ambisonic Channel Number.
    Acn62,
    /// Ambisonic component 63, by its Ambisonic Channel Number.
    Acn63,
}

use Speaker::{
    Center, Left, LeftCenter, Lfe, Right, RightCenter, SideLeft, SideRight, SurroundCenter,
    SurroundLeft, SurroundRight, TopFrontLeft, TopFrontRight, TopMiddleLeft, TopMiddleRight,
    TopRearLeft, TopRearRight, WideLeft, WideRight,
};

/// The ambisonic components of the seventh order, in ACN order; a lower order's are the first of them.
const ACN: &[Speaker] = {
    use Speaker::*;
    &[
        Acn0, Acn1, Acn2, Acn3, Acn4, Acn5, Acn6, Acn7, Acn8, Acn9, Acn10, Acn11, Acn12, Acn13,
        Acn14, Acn15, Acn16, Acn17, Acn18, Acn19, Acn20, Acn21, Acn22, Acn23, Acn24, Acn25, Acn26,
        Acn27, Acn28, Acn29, Acn30, Acn31, Acn32, Acn33, Acn34, Acn35, Acn36, Acn37, Acn38, Acn39,
        Acn40, Acn41, Acn42, Acn43, Acn44, Acn45, Acn46, Acn47, Acn48, Acn49, Acn50, Acn51, Acn52,
        Acn53, Acn54, Acn55, Acn56, Acn57, Acn58, Acn59, Acn60, Acn61, Acn62, Acn63,
    ]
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
            Self::Surround702 => &[
                Left,
                Right,
                Center,
                SurroundLeft,
                SurroundRight,
                SideLeft,
                SideRight,
                TopMiddleLeft,
                TopMiddleRight,
            ],
            Self::Surround716 => &[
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
            ],
            Self::Lcrs => &[Left, Right, Center, SurroundCenter],
            Self::Surround60 => &[
                Left,
                Right,
                Center,
                SurroundLeft,
                SurroundRight,
                SurroundCenter,
            ],
            Self::Surround61 => &[
                Left,
                Right,
                Center,
                Lfe,
                SurroundLeft,
                SurroundRight,
                SurroundCenter,
            ],
            Self::Surround70Sdds => &[
                Left,
                Right,
                Center,
                SurroundLeft,
                SurroundRight,
                LeftCenter,
                RightCenter,
            ],
            Self::Surround71Sdds => &[
                Left,
                Right,
                Center,
                Lfe,
                SurroundLeft,
                SurroundRight,
                LeftCenter,
                RightCenter,
            ],
            Self::Surround502 => &[
                Left,
                Right,
                Center,
                SurroundLeft,
                SurroundRight,
                TopMiddleLeft,
                TopMiddleRight,
            ],
            Self::Surround504 => &[
                Left,
                Right,
                Center,
                SurroundLeft,
                SurroundRight,
                TopFrontLeft,
                TopFrontRight,
                TopRearLeft,
                TopRearRight,
            ],
            Self::Surround704 => &[
                Left,
                Right,
                Center,
                SurroundLeft,
                SurroundRight,
                SideLeft,
                SideRight,
                TopFrontLeft,
                TopFrontRight,
                TopRearLeft,
                TopRearRight,
            ],
            Self::Surround706 => &[
                Left,
                Right,
                Center,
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
            ],
            Self::Surround904 => &[
                Left,
                Right,
                Center,
                SurroundLeft,
                SurroundRight,
                SideLeft,
                SideRight,
                TopFrontLeft,
                TopFrontRight,
                TopRearLeft,
                TopRearRight,
                WideLeft,
                WideRight,
            ],
            Self::Surround914 => &[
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
                WideLeft,
                WideRight,
            ],
            Self::Surround906 => &[
                Left,
                Right,
                Center,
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
            Self::Ambisonics1 => ACN.split_at(4).0,
            Self::Ambisonics2 => ACN.split_at(9).0,
            Self::Ambisonics3 => ACN.split_at(16).0,
            Self::Ambisonics4 => ACN.split_at(25).0,
            Self::Ambisonics5 => ACN.split_at(36).0,
            Self::Ambisonics6 => ACN.split_at(49).0,
            Self::Ambisonics7 => ACN,
        }
    }

    /// The channel that feeds `speaker`; `None` where the layout has no such speaker.
    pub fn index(self, speaker: Speaker) -> Option<usize> {
        self.speakers().iter().position(|&each| each == speaker)
    }

    /// The layout's name, as hosts show it to the user: "Stereo", "5.1", "3rd Order Ambisonics".
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mono => "Mono",
            Self::Stereo => "Stereo",
            Self::Lcr => "LCR",
            Self::Quad => "Quad",
            Self::Surround50 => "5.0",
            Self::Surround51 => "5.1",
            Self::Surround70 => "7.0",
            Self::Surround71 => "7.1",
            Self::Surround512 => "5.1.2",
            Self::Surround514 => "5.1.4",
            Self::Surround712 => "7.1.2",
            Self::Surround714 => "7.1.4",
            Self::Surround916 => "9.1.6",
            Self::Surround702 => "7.0.2",
            Self::Surround716 => "7.1.6",
            Self::Lcrs => "LCRS",
            Self::Surround60 => "6.0",
            Self::Surround61 => "6.1",
            Self::Surround70Sdds => "7.0 SDDS",
            Self::Surround71Sdds => "7.1 SDDS",
            Self::Surround502 => "5.0.2",
            Self::Surround504 => "5.0.4",
            Self::Surround704 => "7.0.4",
            Self::Surround706 => "7.0.6",
            Self::Surround904 => "9.0.4",
            Self::Surround914 => "9.1.4",
            Self::Surround906 => "9.0.6",
            Self::Ambisonics1 => "1st Order Ambisonics",
            Self::Ambisonics2 => "2nd Order Ambisonics",
            Self::Ambisonics3 => "3rd Order Ambisonics",
            Self::Ambisonics4 => "4th Order Ambisonics",
            Self::Ambisonics5 => "5th Order Ambisonics",
            Self::Ambisonics6 => "6th Order Ambisonics",
            Self::Ambisonics7 => "7th Order Ambisonics",
        }
    }
}

/// What a speaker is to a plugin that does not treat every channel alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SpeakerKind {
    /// At the height of the listener's ears, the one of a mono layout among them: the channels most plugins process,
    /// and link, together.
    Ear,
    /// Above the listener: a plugin may treat the heights apart, as a reverb that sends them later reflections.
    Height,
    /// Low-frequency effects, a band of its own and no direction: a plugin may leave it as it is, or out of what it
    /// measures, as a loudness meter does.
    Lfe,
    /// No speaker but a component of a sound field: a plugin that treats one component otherwise than the rest, as each
    /// with a compressor of its own, moves or blurs the sources in the field.
    Ambisonic,
}

/// The names of the ambisonic components, in ACN order.
const ACN_NAMES: [&str; ACN.len()] = [
    "ACN 0", "ACN 1", "ACN 2", "ACN 3", "ACN 4", "ACN 5", "ACN 6", "ACN 7", "ACN 8", "ACN 9",
    "ACN 10", "ACN 11", "ACN 12", "ACN 13", "ACN 14", "ACN 15", "ACN 16", "ACN 17", "ACN 18",
    "ACN 19", "ACN 20", "ACN 21", "ACN 22", "ACN 23", "ACN 24", "ACN 25", "ACN 26", "ACN 27",
    "ACN 28", "ACN 29", "ACN 30", "ACN 31", "ACN 32", "ACN 33", "ACN 34", "ACN 35", "ACN 36",
    "ACN 37", "ACN 38", "ACN 39", "ACN 40", "ACN 41", "ACN 42", "ACN 43", "ACN 44", "ACN 45",
    "ACN 46", "ACN 47", "ACN 48", "ACN 49", "ACN 50", "ACN 51", "ACN 52", "ACN 53", "ACN 54",
    "ACN 55", "ACN 56", "ACN 57", "ACN 58", "ACN 59", "ACN 60", "ACN 61", "ACN 62", "ACN 63",
];

impl Speaker {
    /// The speaker's name, as a channel's to the user: "Left", "Left Side Surround", "LFE"; "ACN 5" for an ambisonic
    /// component. It is the speaker's own, whatever the layout: `Speaker::SurroundLeft` is "Left Surround" where it is
    /// the rear left too.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Mono => "Mono",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Center => "Center",
            Self::Lfe => "LFE",
            Self::SurroundLeft => "Left Surround",
            Self::SurroundRight => "Right Surround",
            Self::SideLeft => "Left Side Surround",
            Self::SideRight => "Right Side Surround",
            Self::TopFrontLeft => "Left Top Front",
            Self::TopFrontRight => "Right Top Front",
            Self::TopMiddleLeft => "Left Top Middle",
            Self::TopMiddleRight => "Right Top Middle",
            Self::TopRearLeft => "Left Top Rear",
            Self::TopRearRight => "Right Top Rear",
            Self::WideLeft => "Left Wide",
            Self::WideRight => "Right Wide",
            Self::LeftCenter => "Left Center",
            Self::RightCenter => "Right Center",
            Self::SurroundCenter => "Center Surround",
            component => ACN_NAMES[component.acn()],
        }
    }

    /// The speaker's abbreviation, as in `Layout`'s documentation, for a meter's label: "L", "Lss", "LFE"; an ambisonic
    /// component's number, "5".
    pub const fn short_name(self) -> &'static str {
        match self {
            Self::Mono => "M",
            Self::Left => "L",
            Self::Right => "R",
            Self::Center => "C",
            Self::Lfe => "LFE",
            Self::SurroundLeft => "Ls",
            Self::SurroundRight => "Rs",
            Self::SideLeft => "Lss",
            Self::SideRight => "Rss",
            Self::TopFrontLeft => "Ltf",
            Self::TopFrontRight => "Rtf",
            Self::TopMiddleLeft => "Ltm",
            Self::TopMiddleRight => "Rtm",
            Self::TopRearLeft => "Ltr",
            Self::TopRearRight => "Rtr",
            Self::WideLeft => "Lw",
            Self::WideRight => "Rw",
            Self::LeftCenter => "Lc",
            Self::RightCenter => "Rc",
            Self::SurroundCenter => "Cs",
            component => component.name().split_at("ACN ".len()).1,
        }
    }

    /// Whether the speaker is at the listener's height, above it or the low-frequency effects', or is none but an
    /// ambisonic component.
    pub const fn kind(self) -> SpeakerKind {
        match self {
            Self::Mono
            | Self::Left
            | Self::Right
            | Self::Center
            | Self::SurroundLeft
            | Self::SurroundRight
            | Self::SideLeft
            | Self::SideRight
            | Self::WideLeft
            | Self::WideRight
            | Self::LeftCenter
            | Self::RightCenter
            | Self::SurroundCenter => SpeakerKind::Ear,
            Self::TopFrontLeft
            | Self::TopFrontRight
            | Self::TopMiddleLeft
            | Self::TopMiddleRight
            | Self::TopRearLeft
            | Self::TopRearRight => SpeakerKind::Height,
            Self::Lfe => SpeakerKind::Lfe,
            _ => SpeakerKind::Ambisonic,
        }
    }

    /// The Ambisonic Channel Number of an ambisonic component.
    const fn acn(self) -> usize {
        debug_assert!(matches!(self.kind(), SpeakerKind::Ambisonic));
        self as usize - Self::Acn0 as usize
    }
}

/// The layouts of a plugin's main input and output, as a pair it takes: an effect's input and output, an instrument's
/// output without an input, or no audio at all, a MIDI effect's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Buses {
    input: Option<Layout>,
    output: Option<Layout>,
}

impl Buses {
    /// No audio, in or out: a MIDI effect's.
    pub const NONE: Buses = Buses {
        input: None,
        output: None,
    };

    /// An input and an output both of `layout`.
    pub const fn effect(layout: Layout) -> Buses {
        Buses {
            input: Some(layout),
            output: Some(layout),
        }
    }

    /// An input of `input` and an output of `output`, as mono in and stereo out.
    pub const fn new(input: Layout, output: Layout) -> Buses {
        Buses {
            input: Some(input),
            output: Some(output),
        }
    }

    /// An output of `output` without an input: an instrument's.
    pub const fn instrument(output: Layout) -> Buses {
        Buses {
            input: None,
            output: Some(output),
        }
    }

    /// The main input's layout; `None` without an input.
    pub const fn input(self) -> Option<Layout> {
        self.input
    }

    /// The main output's layout; `None` without audio.
    pub const fn output(self) -> Option<Layout> {
        self.output
    }
}

/// An auxiliary input or output of a plugin, beside its main input and output and its key: a band an effect sends out
/// on an output of its own, or a signal a plugin takes beside its main input. Its layout is fixed: VST3 and CLAP hosts
/// get that layout alone for it, and the processor gets its channels in it. An AU input of mono or stereo also takes the
/// other, as Logic sets every input to its track's channels: a mono signal on a stereo input reaches the processor on
/// both channels, and a stereo signal on a mono input as the two channels' mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AuxBus {
    name: &'static str,
    layout: Layout,
    on_from_start: bool,
    control_voltage: bool,
}

impl AuxBus {
    /// A bus named `name`, as hosts show it to the user, of `layout`.
    pub const fn new(name: &'static str, layout: Layout) -> Self {
        Self {
            name,
            layout,
            on_from_start: false,
            control_voltage: false,
        }
    }

    /// The host has the bus on from the start, where it lets a user turn it off: a VST3 host, which otherwise has it
    /// off until the user routes it. The other formats have every one on.
    pub const fn on_from_start(self) -> Self {
        Self {
            on_from_start: true,
            ..self
        }
    }

    /// The bus carries control voltages rather than sound: a VST3 host is told so (`kIsControlVoltage`); the others
    /// have it as audio.
    pub const fn control_voltage(self) -> Self {
        Self {
            control_voltage: true,
            ..self
        }
    }

    /// The bus's name, as hosts show it to the user unless `Plugin::aux_name` gives another.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The bus's layout, the only one hosts get for it.
    pub const fn layout(&self) -> Layout {
        self.layout
    }

    /// Whether the host has the bus on from the start (`AuxBus::on_from_start`).
    pub const fn is_on_from_start(&self) -> bool {
        self.on_from_start
    }

    /// Whether the bus carries control voltages (`AuxBus::control_voltage`).
    pub const fn is_control_voltage(&self) -> bool {
        self.control_voltage
    }
}

/// Which of a plugin's auxiliary buses one is among, for `Plugin::aux_name` and `EditorContext::request_aux`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AuxDirection {
    /// `Plugin::AUX_INPUTS`.
    Input,
    /// `Plugin::AUX_OUTPUTS`.
    Output,
}

/// The most channels a layout has: seventh-order ambisonics'.
pub(crate) const MAX_CHANNELS: usize = Layout::Ambisonics7.channels();

/// The most auxiliary inputs a plugin has, and the most auxiliary outputs. A choice of room: each block has the slices
/// of all their channels on the audio thread's stack, 8 KiB each way for eight buses of `MAX_CHANNELS`.
pub(crate) const MAX_AUX: usize = 8;

/// Checks a plugin's layouts as it builds: at least one, none twice.
pub(crate) const fn check(layouts: &[Layout]) {
    if layouts.is_empty() {
        panic!("a plugin takes no layout: its LAYOUTS lists at least one");
    }
    let mut each = 0;
    while each < layouts.len() {
        let mut other = each + 1;
        while other < layouts.len() {
            if layouts[each] as u8 == layouts[other] as u8 {
                panic!("a plugin's LAYOUTS lists a layout twice: list each once");
            }
            other += 1;
        }
        each += 1;
    }
}

/// Whether `a` and `b` are the same, or both none, as a `const fn` compares them.
const fn same(a: Option<Layout>, b: Option<Layout>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a as u8 == b as u8,
        (None, None) => true,
        _ => false,
    }
}

/// Checks a plugin's pairs of buses as it builds, none listed passing: they agree on whether there is an input and on
/// whether there is an output, none is listed twice, and no audio at all is listed alone, for a plugin that takes and
/// sends notes and MIDI, without a key input.
pub(crate) const fn check_buses(
    buses: &[Buses],
    midi_input: bool,
    midi_output: bool,
    sidechain: bool,
) {
    let mut each = 0;
    while each < buses.len() {
        if buses[each].input.is_some() != buses[0].input.is_some()
            || buses[each].output.is_some() != buses[0].output.is_some()
        {
            panic!(
                "a plugin's BUSES lists pairs with and without an input, or with and without an output: an effect lists inputs and outputs, an instrument outputs alone, a MIDI effect Buses::NONE"
            );
        }
        let mut other = each + 1;
        while other < buses.len() {
            if same(buses[each].input, buses[other].input)
                && same(buses[each].output, buses[other].output)
            {
                panic!("a plugin's BUSES lists a pair twice: list each once");
            }
            other += 1;
        }
        each += 1;
    }
    if let [first, ..] = buses
        && first.output.is_none()
    {
        if buses.len() > 1 || !midi_input || !midi_output {
            panic!(
                "a plugin's BUSES lists no audio (Buses::NONE) beside other pairs, or for a plugin that does not both take and send MIDI: a MIDI effect lists it alone, with MIDI_INPUT and MIDI_OUTPUT"
            );
        }
        if sidechain {
            panic!(
                "a plugin without audio (Buses::NONE) has a key input (SIDECHAIN): it has no audio to key"
            );
        }
    }
}

/// Whether a plugin takes `pair`, as a `const fn` finds it: one of `buses`, or where it lists none, one of `layouts`
/// the same in and out.
const fn takes(pair: Buses, buses: &[Buses], layouts: &[Layout]) -> bool {
    let mut taken = false;
    let mut each = 0;
    if buses.is_empty() {
        while each < layouts.len() {
            let layout = Some(layouts[each]);
            taken |= same(pair.input, layout) && same(pair.output, layout);
            each += 1;
        }
    } else {
        while each < buses.len() {
            taken |= same(pair.input, buses[each].input) && same(pair.output, buses[each].output);
            each += 1;
        }
    }
    taken
}

/// Checks a plugin's default pair as it builds, none passing: one of `buses`, or where it lists none, one of `layouts`
/// the same in and out.
pub(crate) const fn check_default(default: Option<Buses>, buses: &[Buses], layouts: &[Layout]) {
    let Some(default) = default else {
        return;
    };
    if !takes(default, buses, layouts) {
        panic!(
            "a plugin's DEFAULT_BUSES is not a pair it takes: name one of its BUSES, or where it lists none, one of its LAYOUTS the same in and out"
        );
    }
}

/// Checks a plugin's auxiliary inputs and outputs as it builds, none passing: a plugin without audio, a MIDI effect,
/// has none, a plugin has at most `MAX_AUX` of each, and each has a name.
pub(crate) const fn check_aux(inputs: &[AuxBus], outputs: &[AuxBus], buses: &[Buses]) {
    let output = match buses {
        [first, ..] => first.output.is_some(),
        [] => true,
    };
    if !output && !(inputs.is_empty() && outputs.is_empty()) {
        panic!(
            "a plugin without audio (Buses::NONE) has auxiliary buses (AUX_INPUTS, AUX_OUTPUTS): it has no audio for them"
        );
    }
    if inputs.len() > MAX_AUX || outputs.len() > MAX_AUX {
        panic!(
            "a plugin lists more than 8 auxiliary inputs or outputs (AUX_INPUTS, AUX_OUTPUTS): list at most 8 of each"
        );
    }
    let mut each = 0;
    while each < inputs.len() + outputs.len() {
        let bus = if each < inputs.len() {
            inputs[each]
        } else {
            outputs[each - inputs.len()]
        };
        if bus.name.is_empty() {
            panic!(
                "an auxiliary bus's name is empty (AUX_INPUTS, AUX_OUTPUTS): hosts show the user each bus by its name"
            );
        }
        each += 1;
    }
}

/// Checks, as it builds, a plugin that asks for a processor for each channel (`Plugin::PROCESSOR_PER_CHANNEL`), any
/// other passing: it takes mono in and out, and has no output but the main one, which the processors do not share.
pub(crate) const fn check_per_channel(
    per_channel: bool,
    buses: &[Buses],
    layouts: &[Layout],
    midi_output: bool,
    aux_outputs: &[AuxBus],
) {
    if !per_channel {
        return;
    }
    if !takes(Buses::effect(Layout::Mono), buses, layouts) {
        panic!(
            "a plugin with PROCESSOR_PER_CHANNEL does not take mono in and out, which each channel's processor is made for: list it in its BUSES, or in its LAYOUTS where it lists none"
        );
    }
    if midi_output || !aux_outputs.is_empty() {
        panic!(
            "a plugin with PROCESSOR_PER_CHANNEL sends MIDI (MIDI_OUTPUT) or has auxiliary outputs (AUX_OUTPUTS): its channels' processors would each write the same one"
        );
    }
}

/// The pair of `buses` a host that does not choose one gets: the first whose output is stereo, or else the first.
pub(crate) fn default_buses(buses: &[Buses]) -> Buses {
    buses
        .iter()
        .copied()
        .find(|buses| buses.output == Some(Layout::Stereo))
        .unwrap_or(buses[0])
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

    const ALL: [Layout; 34] = [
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
        Layout::Surround702,
        Layout::Surround716,
        Layout::Ambisonics1,
        Layout::Ambisonics2,
        Layout::Ambisonics3,
        Layout::Ambisonics4,
        Layout::Ambisonics5,
        Layout::Ambisonics6,
        Layout::Ambisonics7,
        Layout::Lcrs,
        Layout::Surround60,
        Layout::Surround61,
        Layout::Surround70Sdds,
        Layout::Surround71Sdds,
        Layout::Surround502,
        Layout::Surround504,
        Layout::Surround704,
        Layout::Surround706,
        Layout::Surround904,
        Layout::Surround914,
        Layout::Surround906,
    ];

    #[test]
    fn a_layout_named_by_its_numbers_has_as_many_ear_lfe_and_height_speakers() {
        for layout in ALL {
            let count = |kind| {
                let speakers = layout.speakers().iter();
                speakers.filter(|speaker| speaker.kind() == kind).count()
            };
            let (name, ambisonic) = (layout.name(), count(SpeakerKind::Ambisonic));
            if name.ends_with(" Order Ambisonics") {
                assert_eq!(ambisonic, layout.channels(), "{name}");
                continue;
            }
            assert_eq!(ambisonic, 0, "{name}");
            // "7.1 SDDS" is 7 ears' and 1 LFE; a third number is the heights'.
            let mut numbers = name.trim_end_matches(" SDDS").split('.');
            let Some(ears) = numbers.next().and_then(|ears| ears.parse().ok()) else {
                assert_eq!(count(SpeakerKind::Ear), layout.channels(), "{name}");
                continue;
            };
            let mut next = || {
                numbers
                    .next()
                    .map_or(0, |n| n.parse().unwrap_or(usize::MAX))
            };
            assert_eq!(
                (
                    count(SpeakerKind::Ear),
                    count(SpeakerKind::Lfe),
                    count(SpeakerKind::Height)
                ),
                (ears, next(), next()),
                "{name}"
            );
        }
    }

    #[test]
    fn no_two_layouts_or_speakers_share_a_name() {
        let mut layouts: Vec<_> = ALL.iter().map(|layout| layout.name()).collect();
        layouts.sort_unstable();
        layouts.dedup();
        assert_eq!(layouts.len(), ALL.len());
        let mut speakers: Vec<Speaker> = Vec::new();
        for speaker in ALL.iter().flat_map(|layout| layout.speakers()) {
            if !speakers.contains(speaker) {
                speakers.push(*speaker);
            }
        }
        for name in [Speaker::name, Speaker::short_name] {
            let mut names: Vec<_> = speakers.iter().map(|&speaker| name(speaker)).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), speakers.len());
        }
    }

    #[test]
    fn each_layout_has_its_channels_and_each_speaker_once() {
        let channels: Vec<_> = ALL.iter().map(|layout| layout.channels()).collect();
        assert_eq!(
            channels,
            [
                1, 2, 3, 4, 5, 6, 7, 8, 8, 10, 10, 12, 16, 9, 14, 4, 9, 16, 25, 36, 49, 64, 4, 6,
                7, 7, 8, 7, 9, 11, 13, 13, 14, 15
            ]
        );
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
        assert_eq!(Layout::Ambisonics1.index(Speaker::Acn4), None);
        assert_eq!(Layout::Ambisonics4.index(Speaker::Acn24), Some(24));
        assert_eq!(Layout::Ambisonics7.index(Speaker::Acn63), Some(63));
        // Each component's number is its place in the order.
        for (acn, component) in Layout::Ambisonics7.speakers().iter().enumerate() {
            assert_eq!(component.short_name(), acn.to_string());
            assert_eq!(component.name(), format!("ACN {acn}"));
        }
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

    #[test]
    fn a_default_pair_the_plugin_takes_passes_the_check() {
        let layouts = [Layout::Stereo, Layout::Surround51];
        check_default(None, &[], &layouts);
        check_default(Some(Buses::effect(Layout::Surround51)), &[], &layouts);
        let instrument = [
            Buses::instrument(Layout::Stereo),
            Buses::instrument(Layout::Surround714),
        ];
        check_default(Some(instrument[1]), &instrument, &layouts);
        check_default(Some(Buses::NONE), &[Buses::NONE], &layouts);
    }

    #[test]
    #[should_panic(expected = "DEFAULT_BUSES is not a pair it takes")]
    fn a_default_layout_the_plugin_lacks_fails_the_check() {
        check_default(
            Some(Buses::effect(Layout::Surround714)),
            &[],
            &[Layout::Stereo, Layout::Surround51],
        );
    }

    #[test]
    #[should_panic(expected = "DEFAULT_BUSES is not a pair it takes")]
    fn a_default_of_different_layouts_in_and_out_fails_the_check_of_layouts() {
        check_default(
            Some(Buses::new(Layout::Mono, Layout::Stereo)),
            &[],
            &[Layout::Mono, Layout::Stereo],
        );
    }

    #[test]
    #[should_panic(expected = "DEFAULT_BUSES is not a pair it takes")]
    fn a_default_pair_the_plugin_does_not_list_fails_the_check() {
        check_default(
            Some(Buses::new(Layout::Stereo, Layout::Mono)),
            &[
                Buses::effect(Layout::Mono),
                Buses::new(Layout::Mono, Layout::Stereo),
            ],
            &[Layout::Stereo],
        );
    }

    #[test]
    fn a_host_that_chooses_no_pair_gets_the_first_with_a_stereo_output_or_else_the_first() {
        let mono_in = [
            Buses::new(Layout::Mono, Layout::Mono),
            Buses::new(Layout::Mono, Layout::Stereo),
        ];
        assert_eq!(default_buses(&mono_in), mono_in[1]);
        let instrument = [
            Buses::instrument(Layout::Surround51),
            Buses::instrument(Layout::Quad),
        ];
        assert_eq!(default_buses(&instrument), instrument[0]);
    }

    #[test]
    fn pairs_that_agree_pass_the_check() {
        check_buses(&[], false, false, true);
        check_buses(
            &[
                Buses::effect(Layout::Stereo),
                Buses::new(Layout::Mono, Layout::Stereo),
            ],
            false,
            false,
            true,
        );
        check_buses(
            &[
                Buses::instrument(Layout::Stereo),
                Buses::instrument(Layout::Mono),
            ],
            false,
            true,
            true,
        );
        check_buses(&[Buses::NONE], true, true, false);
    }

    #[test]
    #[should_panic(expected = "with and without an input")]
    fn pairs_with_and_without_an_input_fail_the_check() {
        check_buses(
            &[
                Buses::effect(Layout::Stereo),
                Buses::instrument(Layout::Stereo),
            ],
            true,
            false,
            false,
        );
    }

    #[test]
    #[should_panic(expected = "lists a pair twice")]
    fn a_pair_listed_twice_fails_the_check() {
        check_buses(
            &[
                Buses::new(Layout::Mono, Layout::Stereo),
                Buses::new(Layout::Mono, Layout::Stereo),
            ],
            false,
            false,
            false,
        );
    }

    #[test]
    #[should_panic(expected = "no audio")]
    fn no_audio_without_midi_in_and_out_fails_the_check() {
        check_buses(&[Buses::NONE], true, false, false);
    }

    #[test]
    #[should_panic(expected = "key input")]
    fn a_key_input_without_audio_fails_the_check() {
        check_buses(&[Buses::NONE], true, true, true);
    }

    const BANDS: [AuxBus; 2] = [
        AuxBus::new("Low", Layout::Stereo),
        AuxBus::new("High", Layout::Stereo),
    ];

    #[test]
    fn auxiliary_buses_beside_audio_pass_the_check() {
        check_aux(&BANDS, &BANDS, &[]);
        check_aux(&[], &BANDS, &[Buses::instrument(Layout::Stereo)]);
        check_aux(&[], &[], &[Buses::NONE]);
        check_aux(&[BANDS[0]; MAX_AUX], &[BANDS[1]; MAX_AUX], &[]);
    }

    #[test]
    #[should_panic(expected = "has auxiliary buses")]
    fn an_auxiliary_output_without_audio_fails_the_check() {
        check_aux(&[], &BANDS, &[Buses::NONE]);
    }

    #[test]
    #[should_panic(expected = "has auxiliary buses")]
    fn an_auxiliary_input_without_audio_fails_the_check() {
        check_aux(&BANDS, &[], &[Buses::NONE]);
    }

    #[test]
    #[should_panic(expected = "more than 8")]
    fn more_than_8_auxiliary_inputs_fail_the_check() {
        check_aux(&[BANDS[0]; MAX_AUX + 1], &[], &[]);
    }

    #[test]
    #[should_panic(expected = "more than 8")]
    fn more_than_8_auxiliary_outputs_fail_the_check() {
        check_aux(&[], &[BANDS[0]; MAX_AUX + 1], &[]);
    }

    #[test]
    #[should_panic(expected = "name is empty")]
    fn an_auxiliary_bus_without_a_name_fails_the_check() {
        check_aux(&[], &[BANDS[0], AuxBus::new("", Layout::Mono)], &[]);
    }

    #[test]
    fn a_processor_for_each_channel_of_a_plugin_that_takes_mono_passes_the_check() {
        let mono = Buses::effect(Layout::Mono);
        check_per_channel(true, &[], &[Layout::Stereo, Layout::Mono], false, &[]);
        check_per_channel(true, &[mono], &[Layout::Stereo], false, &[]);
        check_per_channel(false, &[], &[Layout::Stereo], true, &BANDS);
    }

    #[test]
    #[should_panic(expected = "does not take mono in and out")]
    fn a_processor_for_each_channel_of_a_plugin_without_mono_in_and_out_fails_the_check() {
        let widening = Buses::new(Layout::Mono, Layout::Stereo);
        check_per_channel(true, &[widening], &[Layout::Mono], false, &[]);
    }

    #[test]
    #[should_panic(expected = "sends MIDI")]
    fn a_processor_for_each_channel_with_a_midi_output_fails_the_check() {
        check_per_channel(true, &[], &[Layout::Mono], true, &[]);
    }

    #[test]
    #[should_panic(expected = "auxiliary outputs")]
    fn a_processor_for_each_channel_with_an_auxiliary_output_fails_the_check() {
        check_per_channel(true, &[], &[Layout::Mono], false, &BANDS);
    }
}
