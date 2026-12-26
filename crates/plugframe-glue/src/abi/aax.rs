//! Speaker layouts as AAX stem formats, and the parameters on a control surface's pages.

use plugframe::wrapper::MAX_CHANNELS;
use plugframe::{Layout, Parameter, panics};

use super::layout::{self, PF_LAYOUT_NONE};
use super::plugin::{PfPlugin, glued};

/// `plugframe_aax_pages`' slot of a parameter an AAX host does not have.
const PF_NO_SLOT: u32 = u32::MAX;

/// The AAX stem format of the layout numbered `layout`; 0 for none.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) extern "C" fn plugframe_aax_stem(layout: u32) -> u32 {
    layout::named(layout).map_or(0, |named| named.stem)
}

/// The number of the layout whose AAX stem format is `stem`, and in `order`, for each of its channels in plugframe's
/// order, the stem's channel it is; `PF_LAYOUT_NONE` for a stem of no layout, `order` left as it is.
///
/// # Safety
///
/// `order` holds `PF_MAX_CHANNELS` writable indices.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_aax_layout(stem: u32, order: *mut u32) -> u32 {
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
    let named = layout::of_stem(format)?;
    let mut order = [0; MAX_CHANNELS];
    for (index, speaker) in named.layout.speakers().iter().enumerate() {
        order[index] = named
            .stem_speakers
            .iter()
            .position(|each| each == speaker)?;
    }
    Some((named.layout, order))
}

/// Lays the plugin's parameters out on a control surface's pages of `size` controls by their groups, related controls
/// together: each group from a page of its own, the groups in the order of their first parameter and the parameters of
/// none as one more, a group longer than a page going on over the next; then the host bypass on a page of its own.
/// Writes in `slots`, for each parameter by index and then the bypass, the slot it takes, counted from 0 over the
/// pages, its page `slot / size`, `PF_NO_SLOT` for one an AAX host does not have; returns how many pages there are. 0,
/// `slots` left as it is, where `size` is 0 or `capacity` is below the parameters and the bypass.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`, and `slots` holds `capacity` writable slots.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_aax_pages(
    plugin: *const PfPlugin,
    size: u32,
    slots: *mut u32,
    capacity: u32,
) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        let count = parameters.bypass_index();
        if size == 0 || slots.is_null() || (capacity as usize) <= count {
            return 0;
        }
        let (listed, groups): (Vec<usize>, Vec<u32>) = (0..count)
            .filter(|&index| parameters.info(index).is_some_and(has))
            .map(|index| (index, parameters.group(index)))
            .unzip();
        let laid = page_slots(&groups, size);
        let mut all = vec![PF_NO_SLOT; count + 1];
        for (&index, &slot) in listed.iter().chain(&[count]).zip(&laid) {
            all[index] = slot;
        }
        // SAFETY: the caller passes `capacity` slots, which is more than the parameters.
        unsafe { slots.copy_from_nonoverlapping(all.as_ptr(), all.len()) };
        laid[groups.len()] / size + 1
    })
}

/// Whether an AAX host has `parameter`, as `PF_AAX_HasParameter` says of its flags.
fn has(parameter: &Parameter) -> bool {
    !parameter.is_read_only() && !parameter.is_hidden()
}

/// Each parameter's slot on pages of `size`, from each one's group as `Parameters::group` numbers it, then the
/// bypass's, as `plugframe_aax_pages` lays them out.
fn page_slots(groups: &[u32], size: u32) -> Vec<u32> {
    let most = groups.iter().copied().max().unwrap_or_default() as usize;
    let mut members = vec![Vec::new(); most + 1];
    for (index, &group) in groups.iter().enumerate() {
        members[group as usize].push(index);
    }
    let mut runs: Vec<&Vec<usize>> = members.iter().filter(|run| !run.is_empty()).collect();
    runs.sort_by_key(|run| run[0]);
    let mut slots = vec![0; groups.len() + 1];
    let mut next: u32 = 0;
    for run in runs {
        for &index in run {
            slots[index] = next;
            next += 1;
        }
        next = next.next_multiple_of(size);
    }
    slots[groups.len()] = next;
    slots
}

#[cfg(test)]
mod tests {
    use plugframe::{Parameters, Plugin, PluginError, Range, Setup};

    use super::*;
    use crate::abi::layout::stem_format;
    use crate::abi::plugin::tests::Passing;
    use crate::abi::plugin::{PF_KIND_EFFECT, new, plugframe_free};

    /// Checks that `slots` lays out `groups` on pages of `size` as `plugframe_aax_pages` says: every parameter once,
    /// each group's in its order from a page's start on, and the bypass alone on the last page.
    fn assert_laid_out(groups: &[u32], size: u32, slots: &[u32]) {
        let bypass = slots[groups.len()];
        assert_eq!(bypass % size, 0, "the bypass starts a page");
        let mut taken: Vec<u32> = slots.to_vec();
        taken.sort_unstable();
        taken.dedup();
        assert_eq!(taken.len(), slots.len(), "a slot taken twice");
        assert!(slots[..groups.len()].iter().all(|&slot| slot < bypass));
        let mut seen = Vec::new();
        for &group in groups {
            if seen.contains(&group) {
                continue;
            }
            seen.push(group);
            let run: Vec<u32> = (0..groups.len())
                .filter(|&index| groups[index] == group)
                .map(|index| slots[index])
                .collect();
            assert_eq!(run[0] % size, 0, "group {group} starts a page");
            assert!(run.windows(2).all(|pair| pair[1] == pair[0] + 1));
        }
        assert!(
            seen.windows(2).all(|pair| {
                let first = |group| groups.iter().position(|&each| each == group);
                slots[first(pair[0]).unwrap()] < slots[first(pair[1]).unwrap()]
            }),
            "the groups in the order of their first parameter"
        );
    }

    #[test]
    fn a_plugin_without_parameters_has_the_bypass_s_page_alone() {
        for size in [1, 5, 16] {
            assert_eq!(page_slots(&[], size), [0]);
        }
    }

    #[test]
    fn parameters_of_no_group_fill_pages_in_their_order_then_the_bypass_takes_the_next() {
        assert_eq!(page_slots(&[0; 7], 5), [0, 1, 2, 3, 4, 5, 6, 10]);
        assert_eq!(page_slots(&[0; 7], 1), [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn each_group_starts_a_page_and_one_longer_than_a_page_goes_on_over_the_next() {
        // Two ungrouped, a group of 3, a group of 7 across two pages of 5, and the second ungrouped among them.
        let groups = [0, 1, 1, 1, 2, 2, 2, 0, 2, 2, 2, 2];
        assert_eq!(
            page_slots(&groups, 5),
            [0, 5, 6, 7, 10, 11, 12, 1, 13, 14, 15, 16, 20]
        );
        assert_laid_out(&groups, 5, &page_slots(&groups, 5));
    }

    #[test]
    fn thousands_of_parameters_in_hundreds_of_interleaved_groups_each_take_one_slot() {
        // 6,000 parameters in 300 groups and none, each group's spread over the whole list.
        let groups: Vec<u32> = (0..6_000).map(|index| index * 7 % 301).collect();
        for size in [1, 5, 6, 8, 16, 24, 1_000] {
            assert_laid_out(&groups, size, &page_slots(&groups, size));
        }
    }

    /// A plugin of which an AAX host does not have the second parameter, alone in its group, and the third.
    struct Showing;

    const fn level(id: &'static str) -> Parameter {
        let range = Range::Linear {
            min: -60.0,
            max: 0.0,
        };
        Parameter::new(id, "Level", range, 0.0)
    }

    impl Plugin for Showing {
        const NAME: &'static str = "Showing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[
            level("input"),
            level("shown").read_only().with_group("Shown"),
            level("own").hidden(),
            level("output").with_group("Output"),
        ];
        type Processor = Passing;

        fn new() -> Self {
            Showing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    #[test]
    fn a_parameter_the_host_does_not_have_takes_no_slot_and_leaves_no_page_empty() {
        // SAFETY: the format is a nul-terminated string.
        let plugin = unsafe { new::<Showing>(c"test".as_ptr(), PF_KIND_EFFECT) };
        let mut slots = [0; 5];
        // SAFETY: the instance is live, and `slots` holds as many slots as passed.
        let pages = unsafe { plugframe_aax_pages(plugin, 5, slots.as_mut_ptr(), 5) };
        assert_eq!((pages, slots), (3, [0, PF_NO_SLOT, PF_NO_SLOT, 5, 10]));
        // SAFETY: the instance is live, freed once.
        unsafe { plugframe_free(plugin) };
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
        assert_eq!(read(stem_format(0, 1)), (number(Layout::Mono), vec![0]));
        assert_eq!(
            read(stem_format(1, 2)),
            (number(Layout::Stereo), vec![0, 1])
        );
        // L C R Ls Rs LFE, read as L R C LFE Ls Rs.
        assert_eq!(
            read(stem_format(6, 6)),
            (number(Layout::Surround51), vec![0, 2, 1, 5, 3, 4])
        );
        // L C R Lss Rss Lsr Rsr LFE, read as L R C LFE Ls(r) Rs(r) Lss Rss.
        assert_eq!(
            read(stem_format(12, 8)),
            (number(Layout::Surround71), vec![0, 2, 1, 7, 5, 6, 3, 4])
        );
        // L C R Lw Rw Lss Rss Lsr Rsr LFE Ltf Rtf Ltm Rtm Ltr Rtr, read as plugframe's L R C LFE Ls Rs Lss Rss Ltf Rtf
        // Ltr Rtr Ltm Rtm Lw Rw.
        assert_eq!(
            read(stem_format(30, 16)),
            (
                number(Layout::Surround916),
                vec![0, 2, 1, 9, 7, 8, 5, 6, 10, 11, 14, 15, 12, 13, 3, 4]
            )
        );
    }

    #[test]
    fn a_stem_of_no_layout_is_none() {
        let mut order = [7; MAX_CHANNELS];
        // An index past the SDK's, and the SDK's Any.
        for stem in [stem_format(37, 4), 0xFFFF_0000] {
            // SAFETY: `order` holds `MAX_CHANNELS` indices.
            let number = unsafe { plugframe_aax_layout(stem, order.as_mut_ptr()) };
            assert_eq!(number, PF_LAYOUT_NONE);
        }
        assert_eq!(order, [7; MAX_CHANNELS]);
    }
}
