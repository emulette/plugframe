//! Speaker layouts across the C ABI: each as a number, as an AU names it, by the channel layout tags an AU offers for it
//! and the labels of its channels, and as an AAX stem format. An AU element's channels come in the order its layout's tag
//! gives them, which for most tags of 7.0 and wider layouts is not plugframe's, and a stem's in Pro Tools' film order,
//! centre after left: the glue reorders them as the labels and the stem's speakers say.

use std::slice;

use plugframe::wrapper::MAX_CHANNELS;
use plugframe::{Buses, Layout, Speaker, panics};

/// No layout, where the C ABI takes or gives a layout's number.
pub(super) const PF_LAYOUT_NONE: u32 = u32::MAX;

/// The glue's C++ gives as much room, its `PF_MAX_CHANNELS`, to the orders written there.
const _: () = assert!(MAX_CHANNELS == 64);

/// The number of `layout` across the C ABI; `PF_LAYOUT_NONE` for one it has none for.
pub(crate) fn number(layout: Layout) -> u32 {
    LAYOUTS
        .iter()
        .position(|named| named.layout == layout)
        .map_or(PF_LAYOUT_NONE, |index| index as u32)
}

/// The layout numbered `number` across the C ABI; `None` for `PF_LAYOUT_NONE` or a number of none.
pub(crate) fn layout(number: u32) -> Option<Layout> {
    named(number).map(|named| named.layout)
}

/// The names of the layout numbered `number`; `None` as `layout` gives it.
pub(super) fn named(number: u32) -> Option<&'static Named> {
    LAYOUTS.get(number as usize)
}

/// The names of the layout whose AAX stem format is `stem`; `None` for a stem of no layout.
pub(super) fn of_stem(stem: u32) -> Option<&'static Named> {
    LAYOUTS.iter().find(|named| named.stem == stem)
}

/// Writes the numbers of `layouts`, up to `capacity`, to `numbers`, and gives how many there are.
///
/// # Safety
///
/// `numbers` is null or holds `capacity` writable numbers.
pub(crate) unsafe fn write_numbers(layouts: &[Layout], numbers: *mut u32, capacity: u32) -> u32 {
    if !numbers.is_null() {
        for (index, &layout) in layouts.iter().take(capacity as usize).enumerate() {
            // SAFETY: the caller passes `capacity` numbers, and `index` is below it.
            unsafe { *numbers.add(index) = number(layout) };
        }
    }
    layouts.len() as u32
}

/// Writes the numbers of the inputs and outputs of `buses`, `PF_LAYOUT_NONE` for none, up to `capacity` of each, to
/// `inputs` and `outputs`, and gives how many pairs there are.
///
/// # Safety
///
/// `inputs` and `outputs` are each null or hold `capacity` writable numbers.
pub(crate) unsafe fn write_buses(
    buses: &[Buses],
    inputs: *mut u32,
    outputs: *mut u32,
    capacity: u32,
) -> u32 {
    let side = |layout: Option<Layout>| layout.map_or(PF_LAYOUT_NONE, number);
    for (index, buses) in buses.iter().take(capacity as usize).enumerate() {
        if !inputs.is_null() {
            // SAFETY: the caller passes `capacity` numbers, and `index` is below it.
            unsafe { *inputs.add(index) = side(buses.input()) };
        }
        if !outputs.is_null() {
            // SAFETY: as above.
            unsafe { *outputs.add(index) = side(buses.output()) };
        }
    }
    buses.len() as u32
}

/// The channels of the layout numbered `layout`; 0 for none.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) extern "C" fn plugframe_layout_channels(layout: u32) -> u32 {
    self::layout(layout).map_or(0, |layout| layout.channels() as u32)
}

// AU's channel labels for plugframe's speakers.
const MONO: u32 = 42;
const LEFT: u32 = 1;
const RIGHT: u32 = 2;
const CENTER: u32 = 3;
const LFE: u32 = 4;
const LEFT_SURROUND: u32 = 5;
const RIGHT_SURROUND: u32 = 6;
const REAR_LEFT: u32 = 33;
const REAR_RIGHT: u32 = 34;
const VERTICAL_HEIGHT_LEFT: u32 = 13;
const VERTICAL_HEIGHT_RIGHT: u32 = 15;
const LEFT_TOP_MIDDLE: u32 = 49;
const RIGHT_TOP_MIDDLE: u32 = 51;
const LEFT_TOP_REAR: u32 = 52;
const RIGHT_TOP_REAR: u32 = 54;
const LEFT_WIDE: u32 = 35;
const RIGHT_WIDE: u32 = 36;
const LEFT_CENTER: u32 = 7;
const RIGHT_CENTER: u32 = 8;
const CENTER_SURROUND: u32 = 9;
/// Of a binaural signal's channels, which a stereo element takes as its left and right.
const BINAURAL_LEFT: u32 = 208;
const BINAURAL_RIGHT: u32 = 209;
/// The first of the labels of the ambisonic components in ACN order, SN3D normalized: each next one's is one more.
const HOA_SN3D: u32 = 2 << 16;

/// The labels of the first `N` ambisonic components, in ACN order.
const fn hoa<const N: usize>() -> [u32; N] {
    let mut labels = [0; N];
    let mut each = 0;
    while each < N {
        labels[each] = HOA_SN3D | each as u32;
        each += 1;
    }
    labels
}

/// AU's channel layout tag numbered `number`, of `channels` channels.
const fn tag(number: u32, channels: u32) -> u32 {
    (number << 16) | channels
}

/// The SDK's `AAX_STEM_FORMAT(index, channels)`.
pub(super) const fn stem_format(index: u32, channels: u32) -> u32 {
    index << 16 | channels
}

use Speaker::{
    Center as C, Left as L, LeftCenter as Lc, Lfe, Mono as M, Right as R, RightCenter as Rc,
    SideLeft as Lss, SideRight as Rss, SurroundCenter as Cs, SurroundLeft as Ls,
    SurroundRight as Rs, TopFrontLeft as Ltf, TopFrontRight as Rtf, TopMiddleLeft as Ltm,
    TopMiddleRight as Rtm, TopRearLeft as Ltr, TopRearRight as Rtr, WideLeft as Lw,
    WideRight as Rw,
};

/// The ambisonic components of the seventh order, in ACN order, a stem's order; a lower order's are the first of them.
const ACN: &[Speaker] = Layout::Ambisonics7.speakers();

/// A layout as the formats whose glue is C++ name it.
pub(super) struct Named {
    pub(super) layout: Layout,
    /// AU's label of each of its channels, in plugframe's order. A layout with side surrounds has plugframe's Ls Rs, the
    /// rears, as AU's rear surrounds, and its Lss Rss, the sides, as AU's left and right surrounds.
    au_labels: &'static [u32],
    /// The tags an AU offers for it: those Logic and plughost set. None where AU has none for it.
    au_tags: &'static [u32],
    /// Its AAX stem format, the SDK's `AAX_EStemFormat`.
    pub(super) stem: u32,
    /// Its speakers in the stem's order, which the format's comment in the SDK gives. The 7.x stems' Lsr and Rsr are
    /// plugframe's Ls and Rs, and their Lss and Rss its sides; 7.1.2's and 7.0.2's Lts and Rts are its Ltm and Rtm, and
    /// LCRS's S its Cs.
    pub(super) stem_speakers: &'static [Speaker],
}

/// Each layout, by its number across the C ABI, as an AU and as AAX name it.
const LAYOUTS: [Named; 34] = [
    Named {
        layout: Layout::Mono,
        au_labels: &[MONO],
        au_tags: &[tag(100, 1)],
        stem: stem_format(0, 1),
        stem_speakers: &[M],
    },
    Named {
        layout: Layout::Stereo,
        au_labels: &[LEFT, RIGHT],
        au_tags: &[tag(101, 2)],
        stem: stem_format(1, 2),
        stem_speakers: &[L, R],
    },
    Named {
        layout: Layout::Lcr,
        au_labels: &[LEFT, RIGHT, CENTER],
        // MPEG_3_0_A
        au_tags: &[tag(113, 3)],
        // LCR
        stem: stem_format(2, 3),
        stem_speakers: &[L, C, R],
    },
    Named {
        layout: Layout::Quad,
        au_labels: &[LEFT, RIGHT, LEFT_SURROUND, RIGHT_SURROUND],
        // Quadraphonic
        au_tags: &[tag(108, 4)],
        // Quad
        stem: stem_format(4, 4),
        stem_speakers: &[L, R, Ls, Rs],
    },
    Named {
        layout: Layout::Surround50,
        au_labels: &[LEFT, RIGHT, CENTER, LEFT_SURROUND, RIGHT_SURROUND],
        // MPEG_5_0_A
        au_tags: &[tag(117, 5)],
        // 5_0
        stem: stem_format(5, 5),
        stem_speakers: &[L, C, R, Ls, Rs],
    },
    Named {
        layout: Layout::Surround51,
        au_labels: &[LEFT, RIGHT, CENTER, LFE, LEFT_SURROUND, RIGHT_SURROUND],
        // MPEG_5_1_A, which is WAVE_5_1_A too
        au_tags: &[tag(121, 6)],
        // 5_1
        stem: stem_format(6, 6),
        stem_speakers: &[L, C, R, Ls, Rs, Lfe],
    },
    Named {
        layout: Layout::Surround70,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
        ],
        // AudioUnit_7_0
        au_tags: &[tag(140, 7)],
        // 7_0_DTS
        stem: stem_format(11, 7),
        stem_speakers: &[L, C, R, Lss, Rss, Ls, Rs],
    },
    Named {
        layout: Layout::Surround71,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
        ],
        // MPEG_7_1_C, as Logic sets it, and WAVE_7_1, as plughost does
        au_tags: &[tag(128, 8), tag(189, 8)],
        // 7_1_DTS
        stem: stem_format(12, 8),
        stem_speakers: &[L, C, R, Lss, Rss, Ls, Rs, Lfe],
    },
    Named {
        layout: Layout::Surround512,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            LEFT_TOP_MIDDLE,
            RIGHT_TOP_MIDDLE,
        ],
        // Atmos_5_1_2
        au_tags: &[tag(194, 8)],
        // 5_1_2
        stem: stem_format(22, 8),
        stem_speakers: &[L, C, R, Ls, Rs, Lfe, Ltm, Rtm],
    },
    Named {
        layout: Layout::Surround514,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
        ],
        // Atmos_5_1_4
        au_tags: &[tag(195, 10)],
        // 5_1_4
        stem: stem_format(24, 10),
        stem_speakers: &[L, C, R, Ls, Rs, Lfe, Ltf, Rtf, Ltr, Rtr],
    },
    Named {
        layout: Layout::Surround712,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            LEFT_TOP_MIDDLE,
            RIGHT_TOP_MIDDLE,
        ],
        // Atmos_7_1_2
        au_tags: &[tag(196, 10)],
        // 7_1_2
        stem: stem_format(13, 10),
        stem_speakers: &[L, C, R, Lss, Rss, Ls, Rs, Lfe, Ltm, Rtm],
    },
    Named {
        layout: Layout::Surround714,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
        ],
        // Atmos_7_1_4
        au_tags: &[tag(192, 12)],
        // 7_1_4
        stem: stem_format(26, 12),
        stem_speakers: &[L, C, R, Lss, Rss, Ls, Rs, Lfe, Ltf, Rtf, Ltr, Rtr],
    },
    Named {
        layout: Layout::Surround916,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
            LEFT_TOP_MIDDLE,
            RIGHT_TOP_MIDDLE,
            LEFT_WIDE,
            RIGHT_WIDE,
        ],
        // Atmos_9_1_6
        au_tags: &[tag(193, 16)],
        // 9_1_6
        stem: stem_format(30, 16),
        stem_speakers: &[
            L, C, R, Lw, Rw, Lss, Rss, Ls, Rs, Lfe, Ltf, Rtf, Ltm, Rtm, Ltr, Rtr,
        ],
    },
    Named {
        layout: Layout::Surround702,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            LEFT_TOP_MIDDLE,
            RIGHT_TOP_MIDDLE,
        ],
        au_tags: &[],
        // 7_0_2
        stem: stem_format(20, 9),
        stem_speakers: &[L, C, R, Lss, Rss, Ls, Rs, Ltm, Rtm],
    },
    Named {
        layout: Layout::Surround716,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
            LEFT_TOP_MIDDLE,
            RIGHT_TOP_MIDDLE,
        ],
        // Logic_Atmos_7_1_6
        au_tags: &[tag(203, 14)],
        // 7_1_6
        stem: stem_format(36, 14),
        stem_speakers: &[L, C, R, Lss, Rss, Ls, Rs, Lfe, Ltf, Rtf, Ltm, Rtm, Ltr, Rtr],
    },
    Named {
        layout: Layout::Ambisonics1,
        au_labels: &hoa::<4>(),
        // HOA_ACN_SN3D
        au_tags: &[tag(190, 4)],
        // Ambi_1_ACN
        stem: stem_format(14, 4),
        stem_speakers: ACN.split_at(4).0,
    },
    Named {
        layout: Layout::Ambisonics2,
        au_labels: &hoa::<9>(),
        // HOA_ACN_SN3D
        au_tags: &[tag(190, 9)],
        // Ambi_2_ACN
        stem: stem_format(18, 9),
        stem_speakers: ACN.split_at(9).0,
    },
    Named {
        layout: Layout::Ambisonics3,
        au_labels: &hoa::<16>(),
        // HOA_ACN_SN3D
        au_tags: &[tag(190, 16)],
        // Ambi_3_ACN
        stem: stem_format(19, 16),
        stem_speakers: ACN.split_at(16).0,
    },
    Named {
        layout: Layout::Ambisonics4,
        au_labels: &hoa::<25>(),
        // HOA_ACN_SN3D
        au_tags: &[tag(190, 25)],
        // Ambi_4_ACN
        stem: stem_format(31, 25),
        stem_speakers: ACN.split_at(25).0,
    },
    Named {
        layout: Layout::Ambisonics5,
        au_labels: &hoa::<36>(),
        // HOA_ACN_SN3D
        au_tags: &[tag(190, 36)],
        // Ambi_5_ACN
        stem: stem_format(32, 36),
        stem_speakers: ACN.split_at(36).0,
    },
    Named {
        layout: Layout::Ambisonics6,
        au_labels: &hoa::<49>(),
        // HOA_ACN_SN3D
        au_tags: &[tag(190, 49)],
        // Ambi_6_ACN
        stem: stem_format(33, 49),
        stem_speakers: ACN.split_at(49).0,
    },
    Named {
        layout: Layout::Ambisonics7,
        au_labels: &hoa::<64>(),
        // HOA_ACN_SN3D
        au_tags: &[tag(190, 64)],
        // Ambi_7_ACN
        stem: stem_format(34, 64),
        stem_speakers: ACN,
    },
    Named {
        layout: Layout::Lcrs,
        au_labels: &[LEFT, RIGHT, CENTER, CENTER_SURROUND],
        // MPEG_4_0_A
        au_tags: &[tag(115, 4)],
        // LCRS
        stem: stem_format(3, 4),
        stem_speakers: &[L, C, R, Cs],
    },
    Named {
        layout: Layout::Surround60,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            CENTER_SURROUND,
        ],
        // AudioUnit_6_0
        au_tags: &[tag(139, 6)],
        // 6_0
        stem: stem_format(7, 6),
        stem_speakers: &[L, C, R, Ls, Cs, Rs],
    },
    Named {
        layout: Layout::Surround61,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            CENTER_SURROUND,
        ],
        // MPEG_6_1_A
        au_tags: &[tag(125, 7)],
        // 6_1
        stem: stem_format(8, 7),
        stem_speakers: &[L, C, R, Ls, Cs, Rs, Lfe],
    },
    Named {
        layout: Layout::Surround70Sdds,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            LEFT_CENTER,
            RIGHT_CENTER,
        ],
        // AudioUnit_7_0_Front
        au_tags: &[tag(148, 7)],
        // 7_0_SDDS
        stem: stem_format(9, 7),
        stem_speakers: &[L, Lc, C, Rc, R, Ls, Rs],
    },
    Named {
        layout: Layout::Surround71Sdds,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            LEFT_CENTER,
            RIGHT_CENTER,
        ],
        // MPEG_7_1_A
        au_tags: &[tag(126, 8)],
        // 7_1_SDDS
        stem: stem_format(10, 8),
        stem_speakers: &[L, Lc, C, Rc, R, Ls, Rs, Lfe],
    },
    Named {
        layout: Layout::Surround502,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            LEFT_TOP_MIDDLE,
            RIGHT_TOP_MIDDLE,
        ],
        au_tags: &[],
        // 5_0_2
        stem: stem_format(21, 7),
        stem_speakers: &[L, C, R, Ls, Rs, Ltm, Rtm],
    },
    Named {
        layout: Layout::Surround504,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
        ],
        au_tags: &[],
        // 5_0_4
        stem: stem_format(23, 9),
        stem_speakers: &[L, C, R, Ls, Rs, Ltf, Rtf, Ltr, Rtr],
    },
    Named {
        layout: Layout::Surround704,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
        ],
        au_tags: &[],
        // 7_0_4
        stem: stem_format(25, 11),
        stem_speakers: &[L, C, R, Lss, Rss, Ls, Rs, Ltf, Rtf, Ltr, Rtr],
    },
    Named {
        layout: Layout::Surround706,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
            LEFT_TOP_MIDDLE,
            RIGHT_TOP_MIDDLE,
        ],
        au_tags: &[],
        // 7_0_6
        stem: stem_format(35, 13),
        stem_speakers: &[L, C, R, Lss, Rss, Ls, Rs, Ltf, Rtf, Ltm, Rtm, Ltr, Rtr],
    },
    Named {
        layout: Layout::Surround904,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
            LEFT_WIDE,
            RIGHT_WIDE,
        ],
        au_tags: &[],
        // 9_0_4
        stem: stem_format(27, 13),
        stem_speakers: &[L, C, R, Lw, Rw, Lss, Rss, Ls, Rs, Ltf, Rtf, Ltr, Rtr],
    },
    Named {
        layout: Layout::Surround914,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
            LEFT_WIDE,
            RIGHT_WIDE,
        ],
        au_tags: &[],
        // 9_1_4
        stem: stem_format(28, 14),
        stem_speakers: &[L, C, R, Lw, Rw, Lss, Rss, Ls, Rs, Lfe, Ltf, Rtf, Ltr, Rtr],
    },
    Named {
        layout: Layout::Surround906,
        au_labels: &[
            LEFT,
            RIGHT,
            CENTER,
            REAR_LEFT,
            REAR_RIGHT,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            VERTICAL_HEIGHT_LEFT,
            VERTICAL_HEIGHT_RIGHT,
            LEFT_TOP_REAR,
            RIGHT_TOP_REAR,
            LEFT_TOP_MIDDLE,
            RIGHT_TOP_MIDDLE,
            LEFT_WIDE,
            RIGHT_WIDE,
        ],
        au_tags: &[],
        // 9_0_6
        stem: stem_format(29, 15),
        stem_speakers: &[
            L, C, R, Lw, Rw, Lss, Rss, Ls, Rs, Ltf, Rtf, Ltm, Rtm, Ltr, Rtr,
        ],
    },
];

/// The layout whose channels have `labels`, in any order, and for each of its channels in plugframe's order, the index
/// of its label in `labels`; `None` for labels no layout has.
fn au_layout(labels: &[u32]) -> Option<(Layout, [usize; MAX_CHANNELS])> {
    let channel_of = |ours: u32| {
        labels.iter().position(|&label| {
            ours == match label {
                BINAURAL_LEFT => LEFT,
                BINAURAL_RIGHT => RIGHT,
                label => label,
            }
        })
    };
    let named = LAYOUTS.iter().find(|named| {
        let ours = named.au_labels;
        ours.len() == labels.len() && ours.iter().all(|&label| channel_of(label).is_some())
    })?;
    let mut order = [0; MAX_CHANNELS];
    for (channel, &label) in named.au_labels.iter().enumerate() {
        order[channel] = channel_of(label)?;
    }
    Some((named.layout, order))
}

/// Writes the channel layout tags an AU offers for the layout numbered `layout`, up to `capacity`, to `tags`, and gives
/// how many there are: none for no layout.
///
/// # Safety
///
/// `tags` is null or holds `capacity` writable tags.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_au_tags(
    layout: u32,
    tags: *mut u32,
    capacity: u32,
) -> u32 {
    panics::caught(0, || {
        let Some(named) = named(layout) else {
            return 0;
        };
        if !tags.is_null() {
            for (index, &tag) in named.au_tags.iter().take(capacity as usize).enumerate() {
                // SAFETY: the caller passes `capacity` tags, and `index` is below it.
                unsafe { *tags.add(index) = tag };
            }
        }
        named.au_tags.len() as u32
    })
}

/// The number of the layout whose channels have the AU channel labels `labels`, `count` of them, in an element's order,
/// and in `order`, for each of the layout's channels in plugframe's order, the element's channel it is;
/// `PF_LAYOUT_NONE` for labels no layout has, `order` left as it is.
///
/// # Safety
///
/// `labels` holds `count` labels; `order` holds `PF_MAX_CHANNELS` writable indices.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_au_layout(
    labels: *const u32,
    count: u32,
    order: *mut u32,
) -> u32 {
    panics::caught(PF_LAYOUT_NONE, || {
        if labels.is_null() || order.is_null() || count as usize > MAX_CHANNELS {
            return PF_LAYOUT_NONE;
        }
        // SAFETY: the caller passes `count` labels.
        let labels = unsafe { slice::from_raw_parts(labels, count as usize) };
        let Some((layout, channels)) = au_layout(labels) else {
            return PF_LAYOUT_NONE;
        };
        for (index, &channel) in channels.iter().take(layout.channels()).enumerate() {
            // SAFETY: the caller passes `PF_MAX_CHANNELS` indices, and a layout has no more channels.
            unsafe { *order.add(index) = channel as u32 };
        }
        number(layout)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_layout_has_a_number_and_tags_and_a_stem_of_its_channels() {
        for (index, named) in LAYOUTS.iter().enumerate() {
            let layout = named.layout;
            assert_eq!(number(layout), index as u32);
            assert_eq!(self::layout(index as u32), Some(layout));
            assert!(
                named
                    .au_tags
                    .iter()
                    .chain([&named.stem])
                    .all(|name| name & 0xFFFF == layout.channels() as u32),
                "{layout:?}"
            );
            let mut speakers = named.stem_speakers.to_vec();
            let mut theirs = layout.speakers().to_vec();
            speakers.sort_by_key(|speaker| *speaker as usize);
            theirs.sort_by_key(|speaker| *speaker as usize);
            assert_eq!(speakers, theirs, "{layout:?}");
        }
        assert_eq!(self::layout(PF_LAYOUT_NONE), None);
        assert_eq!(plugframe_layout_channels(PF_LAYOUT_NONE), 0);
    }

    /// AU's label for `speaker` in a layout with sides or without: the sides are AU's left and right surrounds, and
    /// plugframe's surrounds AU's rear surrounds where there are sides.
    fn label(speaker: Speaker, sides: bool) -> u32 {
        match speaker {
            Speaker::Mono => MONO,
            Speaker::Left => LEFT,
            Speaker::Right => RIGHT,
            Speaker::Center => CENTER,
            Speaker::Lfe => LFE,
            Speaker::SurroundLeft if sides => REAR_LEFT,
            Speaker::SurroundRight if sides => REAR_RIGHT,
            Speaker::SurroundLeft | Speaker::SideLeft => LEFT_SURROUND,
            Speaker::SurroundRight | Speaker::SideRight => RIGHT_SURROUND,
            Speaker::TopFrontLeft => VERTICAL_HEIGHT_LEFT,
            Speaker::TopFrontRight => VERTICAL_HEIGHT_RIGHT,
            Speaker::TopMiddleLeft => LEFT_TOP_MIDDLE,
            Speaker::TopMiddleRight => RIGHT_TOP_MIDDLE,
            Speaker::TopRearLeft => LEFT_TOP_REAR,
            Speaker::TopRearRight => RIGHT_TOP_REAR,
            Speaker::WideLeft => LEFT_WIDE,
            Speaker::WideRight => RIGHT_WIDE,
            Speaker::LeftCenter => LEFT_CENTER,
            Speaker::RightCenter => RIGHT_CENTER,
            Speaker::SurroundCenter => CENTER_SURROUND,
            speaker => match Layout::Ambisonics7.index(speaker) {
                Some(component) => HOA_SN3D | component as u32,
                None => unreachable!("{speaker:?} is in no layout"),
            },
        }
    }

    #[test]
    fn each_layout_s_labels_are_its_speakers() {
        for named in &LAYOUTS {
            let sides = named.layout.speakers().contains(&Speaker::SideLeft);
            let labels: Vec<_> = named
                .layout
                .speakers()
                .iter()
                .map(|&speaker| label(speaker, sides))
                .collect();
            assert_eq!(named.au_labels, labels, "{:?}", named.layout);
        }
    }

    #[test]
    fn the_tags_whose_order_is_not_plugframe_s_are_taken_in_it() {
        // For each channel of the tag, in its order, the channel of plugframe's it is.
        let tags: [(Layout, &[usize]); 7] = [
            // L R Ls Rs C Rls Rrs
            (Layout::Surround70, &[0, 1, 5, 6, 2, 3, 4]),
            // L R Ls Rs C Cs
            (Layout::Surround60, &[0, 1, 3, 4, 2, 5]),
            // L R Ls Rs C Lc Rc
            (Layout::Surround70Sdds, &[0, 1, 3, 4, 2, 5, 6]),
            // L R C LFE Ls Rs Rls Rrs Ltm Rtm
            (Layout::Surround712, &[0, 1, 2, 3, 6, 7, 4, 5, 8, 9]),
            // L R C LFE Ls Rs Rls Rrs Vhl Vhr Ltr Rtr
            (Layout::Surround714, &[0, 1, 2, 3, 6, 7, 4, 5, 8, 9, 10, 11]),
            // L R C LFE Ls Rs Rls Rrs Lw Rw Vhl Vhr Ltm Rtm Ltr Rtr
            (
                Layout::Surround916,
                &[0, 1, 2, 3, 6, 7, 4, 5, 14, 15, 8, 9, 12, 13, 10, 11],
            ),
            // L R Rls Rrs Ls Rs C LFE Vhl Vhr Ltm Rtm Ltr Rtr
            (
                Layout::Surround716,
                &[0, 1, 4, 5, 6, 7, 2, 3, 8, 9, 12, 13, 10, 11],
            ),
        ];
        for (layout, native) in tags {
            let ours = LAYOUTS[number(layout) as usize].au_labels;
            let labels: Vec<_> = native.iter().map(|&channel| ours[channel]).collect();
            let (found, order) = au_layout(&labels).expect("the labels name a layout");
            assert_eq!(found, layout);
            for (channel, &theirs) in native.iter().enumerate() {
                assert_eq!(order[theirs], channel, "{layout:?}");
            }
        }
    }

    #[test]
    fn logic_s_7_1_has_its_sides_before_its_rears_and_takes_them_in_plugframe_s_order() {
        // MPEG_7_1_C, as Logic sets it: L R C LFE Ls Rs Rls Rrs, its Ls Rs the sides.
        let labels = [
            LEFT,
            RIGHT,
            CENTER,
            LFE,
            LEFT_SURROUND,
            RIGHT_SURROUND,
            REAR_LEFT,
            REAR_RIGHT,
        ];
        let mut order = [u32::MAX; MAX_CHANNELS];
        // SAFETY: the labels are 8, and the order holds `MAX_CHANNELS`.
        let layout = unsafe { plugframe_au_layout(labels.as_ptr(), 8, order.as_mut_ptr()) };
        assert_eq!(layout, number(Layout::Surround71));
        // plugframe's L R C LFE Ls Rs (the rears) Lss Rss (the sides).
        assert_eq!(order[..8], [0, 1, 2, 3, 6, 7, 4, 5]);
    }

    #[test]
    fn labels_in_plugframe_s_order_keep_it_and_others_name_no_layout() {
        let mut order = [u32::MAX; MAX_CHANNELS];
        let fifth = [LEFT, RIGHT, CENTER, LFE, LEFT_SURROUND, RIGHT_SURROUND];
        // SAFETY: each array holds as many labels as given, and the order `MAX_CHANNELS`.
        unsafe {
            assert_eq!(
                plugframe_au_layout(fifth.as_ptr(), 6, order.as_mut_ptr()),
                number(Layout::Surround51)
            );
            assert_eq!(order[..6], [0, 1, 2, 3, 4, 5]);
            // A label twice, and labels of a layout that is not plugframe's, 3.1.
            let twice = [LEFT, LEFT];
            let three_one = [LEFT, RIGHT, CENTER, LFE];
            assert_eq!(
                plugframe_au_layout(twice.as_ptr(), 2, order.as_mut_ptr()),
                PF_LAYOUT_NONE
            );
            assert_eq!(
                plugframe_au_layout(three_one.as_ptr(), 4, order.as_mut_ptr()),
                PF_LAYOUT_NONE
            );
        }
    }

    #[test]
    fn each_layout_offers_its_tags() {
        let mut tags = [0; 4];
        // SAFETY: the tags hold 4.
        unsafe {
            assert_eq!(
                plugframe_au_tags(number(Layout::Surround71), tags.as_mut_ptr(), 4),
                2
            );
            assert_eq!(tags[..2], [tag(128, 8), tag(189, 8)]);
            assert_eq!(plugframe_au_tags(PF_LAYOUT_NONE, tags.as_mut_ptr(), 4), 0);
        }
    }
}
