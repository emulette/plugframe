//! CLAP's draft extension `mini-curve-display`, through which a plugin's curves (`Plugin::CURVES`) reach its host, to
//! draw them small, as in its mixer. clack and clap-sys have it not: its tables are declared here, by CLAP's names.
//!
//! The host renders the curves of the plugin on its main thread, for the parameters as they are then. A curve is static
//! to the host, which keeps it as drawn until the plugin tells it of a change: the audio thread, or whichever takes a
//! change of the parameters, asks for the main thread's call, which tells the host once for each time it rendered.
//!
//! `hot_reload/gen_extensions.py` reads the declarations here.

use std::ffi::{CStr, c_char};
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};

use clack_plugin::extensions::prelude::*;
use clap_sys::host::clap_host;
use plugframe::wrapper::{Instance, curve_axes};
use plugframe::{Curve, CurveKind, Parameters};

use crate::ClapPlugin;
use crate::plugin::{Clap, MainThread, Shared};

/// The extension's id.
pub(crate) const CLAP_EXT_MINI_CURVE_DISPLAY: &CStr = c"clap.mini-curve-display/3";

/// A curve of none of the kinds CLAP names.
const CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_UNSPECIFIED: i32 = 0;
/// A gain in decibels by the frequency in hertz, spaced logarithmically.
const CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_GAIN_RESPONSE: i32 = 1;
/// A level out by the level in, both in decibels.
const CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_TRANSFER_CURVE: i32 = 3;

/// The curves' content changed.
pub(crate) const CLAP_MINI_CURVE_DISPLAY_CURVE_CHANGED: u32 = 1 << 0;
/// The axes' names changed.
pub(crate) const CLAP_MINI_CURVE_DISPLAY_AXIS_NAME_CHANGED: u32 = 1 << 1;

/// The ends of the axes a host draws a kind of curve between.
#[derive(Default)]
#[repr(C)]
pub(crate) struct clap_mini_curve_display_curve_hints {
    pub(crate) x_min: f64,
    pub(crate) x_max: f64,
    pub(crate) y_min: f64,
    pub(crate) y_max: f64,
}

/// A curve to render: the host's room for its points, from the left to the right, and the curve's kind, which the
/// plugin writes.
#[repr(C)]
pub(crate) struct clap_mini_curve_display_curve_data {
    pub(crate) curve_kind: i32,
    /// 1 at the bottom and `u16::MAX - 1` at the top; 0 and `u16::MAX` are not painted.
    pub(crate) values: *mut u16,
    pub(crate) values_count: u32,
}

/// The plugin's table.
#[repr(C)]
pub(crate) struct clap_plugin_mini_curve_display {
    /// How many curves the plugin has.
    pub(crate) get_curve_count: Option<unsafe extern "C" fn(plugin: *const clap_plugin) -> u32>,
    /// On the main thread, while observed: renders the curves, in their order, into as many as the host has room for;
    /// how many it rendered.
    pub(crate) render: Option<
        unsafe extern "C" fn(
            plugin: *const clap_plugin,
            curves: *mut clap_mini_curve_display_curve_data,
            curves_size: u32,
        ) -> u32,
    >,
    /// On the main thread: whether the host shows the curves. As it begins to, it renders them without being told.
    pub(crate) set_observed:
        Option<unsafe extern "C" fn(plugin: *const clap_plugin, is_observed: bool)>,
    /// On the main thread: writes the names of a curve's axes, each into `name_capacity` bytes; whether they fit.
    pub(crate) get_axis_name: Option<
        unsafe extern "C" fn(
            plugin: *const clap_plugin,
            curve_index: u32,
            x_name: *mut c_char,
            y_name: *mut c_char,
            name_capacity: u32,
        ) -> bool,
    >,
}

/// The host's table; each function is for the main thread.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct clap_host_mini_curve_display {
    /// Writes the axes the host draws curves of `kind` between; whether it has them.
    pub(crate) get_hints: Option<
        unsafe extern "C" fn(
            host: *const clap_host,
            kind: u32,
            hints: *mut clap_mini_curve_display_curve_hints,
        ) -> bool,
    >,
    /// Whether the curves change all the time, and the host renders them again by itself, or it is told of each change.
    pub(crate) set_dynamic: Option<unsafe extern "C" fn(host: *const clap_host, is_dynamic: bool)>,
    /// What of the curves changed, for static ones while observed.
    pub(crate) changed: Option<unsafe extern "C" fn(host: *const clap_host, flags: u32)>,
}

/// The plugin's side of the extension, as clack registers it.
#[derive(Clone, Copy)]
pub(crate) struct PluginMiniCurveDisplay;

// SAFETY: the extension's table is `clap_plugin_mini_curve_display`, as CLAP's header has it.
unsafe impl Extension for PluginMiniCurveDisplay {
    const IDENTIFIERS: &[&CStr] = &[CLAP_EXT_MINI_CURVE_DISPLAY];
    type ExtensionSide = PluginExtensionSide;

    unsafe fn from_raw(_raw: RawExtension<Self::ExtensionSide>) -> Self {
        Self
    }
}

// SAFETY: the table is the extension's, with functions of the types it names.
unsafe impl<P: ClapPlugin> ExtensionImplementation<Clap<P>> for PluginMiniCurveDisplay {
    const IMPLEMENTATION: RawExtensionImplementation =
        RawExtensionImplementation::new(&clap_plugin_mini_curve_display {
            get_curve_count: Some(get_curve_count::<P>),
            render: Some(render::<P>),
            set_observed: Some(set_observed::<P>),
            get_axis_name: Some(get_axis_name::<P>),
        });
}

/// The host's side of the extension, as clack finds it in a host.
#[derive(Clone, Copy)]
pub(crate) struct HostMiniCurveDisplay(
    RawExtension<HostExtensionSide, clap_host_mini_curve_display>,
);

// SAFETY: the extension's table is `clap_host_mini_curve_display`, as CLAP's header has it.
unsafe impl Extension for HostMiniCurveDisplay {
    const IDENTIFIERS: &[&CStr] = &[CLAP_EXT_MINI_CURVE_DISPLAY];
    type ExtensionSide = HostExtensionSide;

    unsafe fn from_raw(raw: RawExtension<Self::ExtensionSide>) -> Self {
        // SAFETY: the caller passes the extension of the identifier above.
        Self(unsafe { raw.cast() })
    }
}

impl HostMiniCurveDisplay {
    /// Tells `host` that it is told of each change of the curves.
    pub(crate) fn set_static(&self, host: &HostMainThreadHandle<'_>) {
        let host = host.shared();
        if let Some(set_dynamic) = host.use_extension(&self.0).set_dynamic {
            // SAFETY: the host's own function, with the host, on the main thread, which the handle is for.
            unsafe { set_dynamic(host.as_raw(), false) };
        }
    }

    /// Tells `host` that the curves changed.
    fn changed(&self, host: &HostMainThreadHandle<'_>) {
        let host = host.shared();
        if let Some(changed) = host.use_extension(&self.0).changed {
            // SAFETY: as above.
            unsafe { changed(host.as_raw(), CLAP_MINI_CURVE_DISPLAY_CURVE_CHANGED) };
        }
    }

    /// The axes `host` draws curves of `kind` between, across and up, as it gives them.
    fn hints(&self, host: &HostMainThreadHandle<'_>, kind: i32) -> Option<(Ends, Ends)> {
        let host = host.shared();
        let get_hints = host.use_extension(&self.0).get_hints?;
        let mut hints = clap_mini_curve_display_curve_hints::default();
        // SAFETY: as above; the hints are written during the call.
        unsafe { get_hints(host.as_raw(), kind.cast_unsigned(), &mut hints) }.then_some((
            (hints.x_min as f32, hints.x_max as f32),
            (hints.y_min as f32, hints.y_max as f32),
        ))
    }
}

/// The ends of an axis, its least and its most.
type Ends = (f32, f32);

/// Whether an axis goes from a finite end to a greater finite one.
fn rises((least, most): Ends) -> bool {
    least.is_finite() && most.is_finite() && least < most
}

/// What the host has of the plugin's curves; nothing of a plugin without one.
#[derive(Default)]
pub(crate) struct Drawn {
    /// The parameters as the host last rendered the curves for them.
    parameters: Option<Parameters>,
    /// The host shows the curves.
    observed: AtomicBool,
    /// The host rendered the curves since it began to show them, and was not told since that they changed.
    current: AtomicBool,
    /// The main thread's call was asked for, to tell the host, and has not come yet.
    asked: AtomicBool,
}

impl Drawn {
    /// Nothing drawn yet of `instance`'s curves.
    pub(crate) fn new<P: ClapPlugin>(instance: &Instance<P>) -> Self {
        Self {
            parameters: (!P::CURVES.is_empty()).then(|| instance.parameters.snapshot()),
            ..Self::default()
        }
    }

    /// Whether the host has the curves drawn for other values than `now`'s. The read-only parameters, which the
    /// processor may set in each block, do not count. Allocates nothing.
    fn differ(&self, now: &Parameters) -> bool {
        self.current.load(Ordering::Acquire)
            && self.parameters.as_ref().is_some_and(|drawn| {
                (0..now.count()).any(|index| {
                    drawn.normalized(index) != now.normalized(index)
                        && !now
                            .info(index)
                            .is_some_and(plugframe::Parameter::is_read_only)
                })
            })
    }
}

impl<P: ClapPlugin> Shared<'_, P> {
    /// After a change of the parameters may have come, on any thread: asks for the main thread's call where the host has
    /// the curves drawn for others, once until it comes. Allocates nothing.
    pub(crate) fn ask_to_tell_curves(&self) {
        if self.drawn.differ(&self.instance.parameters)
            && !self.drawn.asked.swap(true, Ordering::AcqRel)
        {
            self.host.request_callback();
        }
    }
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// Tells the host that the curves changed, where it has them drawn for other parameters, or for another state than
    /// the plugin's if `state_changed`; once, until it renders them again.
    pub(crate) fn tell_curves(&self, state_changed: bool) {
        let drawn = &self.shared.drawn;
        // Cleared before the values are compared, so that a change that comes meanwhile asks again.
        drawn.asked.swap(false, Ordering::AcqRel);
        if (drawn.differ(&self.shared.instance.parameters)
            || state_changed && drawn.current.load(Ordering::Acquire))
            && let Some(display) = &self.curve_display
        {
            drawn.current.store(false, Ordering::Release);
            display.changed(&self.host);
        }
    }

    /// The axes `curve` is drawn between: the host's for its kind, each where it goes up and, for frequencies, from
    /// above 0, and the curve's own otherwise.
    fn axes(&self, curve: &Curve) -> (Ends, Ends) {
        let hints = self
            .curve_display
            .and_then(|display| display.hints(&self.host, clap_kind(curve.kind())));
        let logarithmic = curve_axes(curve.kind()).logarithmic;
        let across = hints
            .map(|(across, _)| across)
            .filter(|&across| rises(across) && (!logarithmic || across.0 > 0.0));
        let up = hints.map(|(_, up)| up).filter(|&up| rises(up));
        (across.unwrap_or(curve.across()), up.unwrap_or(curve.up()))
    }

    /// Renders `curve` for `parameters` into `marks`, from the left end of its axis to the right.
    fn render(&self, curve: &Curve, parameters: &Parameters, marks: &mut [u16]) {
        let (across, up) = self.axes(curve);
        // A plugin's own axis may start at 0 Hz, which has no logarithm: its points are spaced evenly then.
        let logarithmic = curve_axes(curve.kind()).logarithmic && across.0 > 0.0;
        let steps = marks.len().saturating_sub(1).max(1) as f64;
        let mut first = 0;
        for marks in marks.chunks_mut(POINTS_AT_A_TIME) {
            let (mut inputs, mut values) = ([0.0; POINTS_AT_A_TIME], [0.0; POINTS_AT_A_TIME]);
            let (inputs, values) = (&mut inputs[..marks.len()], &mut values[..marks.len()]);
            for (point, input) in inputs.iter_mut().enumerate() {
                *input = input_at(across, logarithmic, (first + point) as f64 / steps);
            }
            self.shared
                .instance
                .curve_values(curve.kind(), parameters, inputs, values);
            for (mark, &value) in marks.iter_mut().zip(&*values) {
                *mark = mark_of(value, up);
            }
            first += marks.len();
        }
    }
}

/// How many points of a curve the plugin is asked for at a time: `Plugin::curve_values` is promised a few hundred.
const POINTS_AT_A_TIME: usize = 256;

/// The input `at`, from 0 to 1, of the way along the axis `across`.
fn input_at((least, most): Ends, logarithmic: bool, at: f64) -> f32 {
    // The ends as they are, which rounding on the way would miss.
    if at <= 0.0 {
        return least;
    }
    if at >= 1.0 {
        return most;
    }
    let (least, most) = (f64::from(least), f64::from(most));
    if logarithmic {
        (least * (most / least).powf(at)) as f32
    } else {
        (least + (most - least) * at) as f32
    }
}

/// CLAP's mark of `value`, a finite one, on the axis `up`: from 1 at its least to `u16::MAX - 1` at its most, and past
/// them 0 and `u16::MAX`, which are not painted.
fn mark_of(value: f32, up: Ends) -> u16 {
    let (least, most) = up;
    if value < least {
        return 0;
    }
    if value > most {
        return u16::MAX;
    }
    let (value, least, most) = (f64::from(value), f64::from(least), f64::from(most));
    1 + ((value - least) / (most - least) * f64::from(u16::MAX - 2)).round() as u16
}

/// CLAP's kind of a curve of `kind`. How far a gain is lowered by the level in is none of CLAP's kinds, whose gain
/// reduction is one over time.
fn clap_kind(kind: CurveKind) -> i32 {
    match kind {
        CurveKind::Equalizer => CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_GAIN_RESPONSE,
        CurveKind::Dynamics => CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_TRANSFER_CURVE,
        _ => CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_UNSPECIFIED,
    }
}

extern "C" fn get_curve_count<P: ClapPlugin>(_plugin: *const clap_plugin) -> u32 {
    P::CURVES.len() as u32
}

/// # Safety
///
/// `plugin` is null or a plugin of `P` clack made, not destroyed, and the thread its main thread; `curves` is null or
/// holds `curves_size` curves, each one's `values` null or `values_count` writable values, which nothing else refers to
/// during the call.
unsafe extern "C" fn render<P: ClapPlugin>(
    plugin: *const clap_plugin,
    curves: *mut clap_mini_curve_display_curve_data,
    curves_size: u32,
) -> u32 {
    if curves.is_null() {
        return 0;
    }
    let render = |plugin: &PluginWrapper<'_, Clap<P>>| {
        // SAFETY: the caller is on the main thread.
        let main_thread = unsafe { plugin.main_thread() };
        let drawn = &plugin.shared().drawn;
        let Some(parameters) = &drawn.parameters else {
            return Ok(0);
        };
        parameters.copy_from(&plugin.shared().instance.parameters);
        let mut rendered = 0;
        for (index, curve) in P::CURVES.iter().take(curves_size as usize).enumerate() {
            // SAFETY: `index` is within the host's `curves_size` curves.
            let room = unsafe { &mut *curves.add(index) };
            if room.values.is_null() {
                continue;
            }
            // SAFETY: the host's room for `values_count` values, not null.
            let marks =
                unsafe { slice::from_raw_parts_mut(room.values, room.values_count as usize) };
            room.curve_kind = clap_kind(curve.kind());
            main_thread.render(curve, parameters, marks);
            rendered += 1;
        }
        // Only once the values are those the host has it drawn for, so that another thread compares with them.
        let observed = drawn.observed.load(Ordering::Relaxed);
        drawn.current.store(observed, Ordering::Release);
        Ok(rendered)
    };
    // SAFETY: as the caller says of the plugin.
    unsafe { PluginWrapper::<Clap<P>>::handle(plugin, render) }.unwrap_or(0)
}

/// # Safety
///
/// `plugin` is null or a plugin of `P` clack made, not destroyed, and the thread its main thread.
unsafe extern "C" fn set_observed<P: ClapPlugin>(plugin: *const clap_plugin, is_observed: bool) {
    // SAFETY: as the caller says.
    unsafe {
        PluginWrapper::<Clap<P>>::handle(plugin, |plugin| {
            let drawn = &plugin.shared().drawn;
            drawn.observed.store(is_observed, Ordering::Relaxed);
            // The host renders the curves as it begins to show them, and may not be told of a change before.
            drawn.current.store(false, Ordering::Release);
            Ok(())
        });
    }
}

/// # Safety
///
/// `x_name` and `y_name` are each null or hold `name_capacity` writable bytes.
unsafe extern "C" fn get_axis_name<P: ClapPlugin>(
    _plugin: *const clap_plugin,
    curve_index: u32,
    x_name: *mut c_char,
    y_name: *mut c_char,
    name_capacity: u32,
) -> bool {
    let Some(curve) = P::CURVES.get(curve_index as usize) else {
        return false;
    };
    let axes = curve_axes(curve.kind());
    let names = [(axes.across, x_name), (axes.up, y_name)];
    if names
        .iter()
        .any(|(name, room)| room.is_null() || name.len() >= name_capacity as usize)
    {
        return false;
    }
    for (name, room) in names {
        // SAFETY: the room is not null and holds the name and its nul, by the caller and the check above.
        unsafe {
            room.copy_from_nonoverlapping(name.as_ptr().cast(), name.len());
            room.add(name.len()).write(0);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::ptr;

    use clack_plugin::events::Pckn;
    use clack_plugin::events::event_types::ParamValueEvent;
    use clack_plugin::events::io::EventBuffer;
    use clack_plugin::utils::ClapId;
    use clap_sys::ext::params::{CLAP_EXT_PARAMS, clap_plugin_params};
    use plugframe::{
        Block, HostNotifier, Layout, Notice, Param, Parameter, Plugin, PluginError, Processor,
        Range, Setup,
    };

    use super::*;
    use crate::testing::{BARE_HOST, Effect, offers, process_mono, with_initialized};

    const PARAMETERS: [Parameter; 2] = [
        Parameter::new(
            "gain",
            "Gain",
            Range::Linear {
                min: -24.0,
                max: 24.0,
            },
            0.0,
        ),
        Parameter::new("peak", "Peak", Range::Linear { min: 0.0, max: 1.0 }, 0.0).read_only(),
    ];
    const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);
    const PEAK: Param<f64> = Param::new(&PARAMETERS, 1);

    thread_local! {
        /// The host's hints for each kind it is asked for; none where it gives false.
        static HINTS: Cell<Option<[f64; 4]>> = const { Cell::new(None) };
        /// What the host was told: whether the curves are dynamic, and the flags of each change.
        static TOLD: RefCell<(Vec<bool>, Vec<u32>)> = const { RefCell::new((Vec::new(), Vec::new())) };
        /// How often the host was asked for the main thread's call.
        static CALLBACKS: Cell<usize> = const { Cell::new(0) };
        /// The notifier of the last `Drawing` made, and the most points it was asked for at a time.
        static NOTIFIER: RefCell<Option<HostNotifier>> = const { RefCell::new(None) };
        static MOST_POINTS: Cell<usize> = const { Cell::new(0) };
    }

    /// An equalizer that gives the gain at each frequency, a compressor that gives each level as it is, and how far it
    /// lowers it, the level itself.
    struct Drawing;

    /// Shows another peak in each block.
    struct Showing(f64);

    impl Processor for Showing {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0 = 1.0 - self.0;
            block.show(PEAK, self.0);
        }

        fn reset(&mut self) {}
    }

    impl Plugin for Drawing {
        const NAME: &'static str = "Drawing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const LAYOUTS: &'static [Layout] = &[Layout::Mono];
        const CURVES: &'static [Curve] = &[
            Curve::new(CurveKind::Dynamics, (-60.0, 0.0), (-40.0, -20.0)),
            Curve::new(CurveKind::Equalizer, (20.0, 20_000.0), (-24.0, 24.0)),
            Curve::new(CurveKind::Reduction, (0.0, 60.0), (0.0, 60.0)),
        ];
        type Processor = Showing;

        fn new() -> Self {
            Drawing
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            NOTIFIER.set(Some(notifier));
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Showing, PluginError> {
            Ok(Showing(0.0))
        }

        fn curve_values(
            &self,
            kind: CurveKind,
            parameters: &Parameters,
            inputs: &[f32],
            values: &mut [f32],
        ) {
            MOST_POINTS.set(MOST_POINTS.get().max(inputs.len()));
            for (value, &input) in values.iter_mut().zip(inputs) {
                *value = match kind {
                    CurveKind::Equalizer => parameters.value(GAIN) as f32,
                    _ => input,
                };
            }
        }
    }

    impl ClapPlugin for Drawing {
        const ID: &'static str = "dev.plugframe.test.drawing";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    /// # Safety
    ///
    /// `hints` is writable.
    unsafe extern "C" fn get_hints(
        _host: *const clap_host,
        _kind: u32,
        hints: *mut clap_mini_curve_display_curve_hints,
    ) -> bool {
        let Some([x_min, x_max, y_min, y_max]) = HINTS.get() else {
            return false;
        };
        // SAFETY: the caller passes writable hints.
        unsafe {
            *hints = clap_mini_curve_display_curve_hints {
                x_min,
                x_max,
                y_min,
                y_max,
            };
        }
        true
    }

    unsafe extern "C" fn set_dynamic(_host: *const clap_host, is_dynamic: bool) {
        TOLD.with_borrow_mut(|told| told.0.push(is_dynamic));
    }

    unsafe extern "C" fn changed(_host: *const clap_host, flags: u32) {
        TOLD.with_borrow_mut(|told| told.1.push(flags));
    }

    extern "C" fn request_callback(_host: *const clap_host) {
        CALLBACKS.set(CALLBACKS.get() + 1);
    }

    static DISPLAY: clap_host_mini_curve_display = clap_host_mini_curve_display {
        get_hints: Some(get_hints),
        set_dynamic: Some(set_dynamic),
        changed: Some(changed),
    };

    /// The host's curve display, and no other extension.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: clack passes an extension's nul-terminated id.
        if unsafe { CStr::from_ptr(id) } == CLAP_EXT_MINI_CURVE_DISPLAY {
            ptr::from_ref(&DISPLAY).cast()
        } else {
            ptr::null()
        }
    }

    static HOST: clap_host = clap_host {
        get_extension: Some(extension),
        request_callback: Some(request_callback),
        ..BARE_HOST
    };

    /// A plugin's extension, as the host calls it on its main thread, the test's.
    struct Display<'a> {
        plugin: *const clap_plugin,
        table: &'a clap_plugin_mini_curve_display,
    }

    impl Display<'_> {
        /// Renders into `rooms` of as many points each, `None` one of a null buffer: how many the plugin rendered, and
        /// each one's kind and marks.
        fn render(&self, rooms: &[Option<usize>]) -> (u32, Vec<(i32, Vec<u16>)>) {
            let mut marks: Vec<_> = rooms
                .iter()
                .map(|room| vec![7u16; room.unwrap_or(0)])
                .collect();
            let mut curves: Vec<_> = marks
                .iter_mut()
                .zip(rooms)
                .map(|(marks, room)| clap_mini_curve_display_curve_data {
                    curve_kind: -1,
                    values: room.map_or(ptr::null_mut(), |_| marks.as_mut_ptr()),
                    values_count: room.unwrap_or(9) as u32,
                })
                .collect();
            // SAFETY: the plugin is live, on its main thread; each curve holds as many values as it says or is null.
            let rendered = unsafe {
                self.table.render.expect("the test panics")(
                    self.plugin,
                    curves.as_mut_ptr(),
                    curves.len() as u32,
                )
            };
            let kinds: Vec<_> = curves.iter().map(|curve| curve.curve_kind).collect();
            (rendered, kinds.into_iter().zip(marks).collect())
        }

        fn observe(&self, observed: bool) {
            // SAFETY: the plugin is live, on its main thread.
            unsafe { self.table.set_observed.expect("the test panics")(self.plugin, observed) };
        }

        /// The names of the axes of the curve at `index`, in room for `capacity` bytes each.
        fn axis_names(&self, index: u32, capacity: u32) -> Option<(String, String)> {
            let (mut across, mut up) = ([1u8; 32], [1u8; 32]);
            // SAFETY: the plugin is live, on its main thread, and each name's room at least `capacity` bytes.
            unsafe {
                self.table.get_axis_name.expect("the test panics")(
                    self.plugin,
                    index,
                    across.as_mut_ptr().cast(),
                    up.as_mut_ptr().cast(),
                    capacity,
                )
            }
            .then(|| {
                [across, up].map(|name| {
                    CStr::from_bytes_until_nul(&name)
                        .expect("the test panics")
                        .to_str()
                        .expect("the test panics")
                        .to_owned()
                })
            })
            .map(|[across, up]| (across, up))
        }

        /// Sets the gain to `decibels` as a host does without a block.
        fn flush(&self, decibels: f64) {
            let (taken, mut sent) = (set_gain(decibels), EventBuffer::new());
            let (taken, mut sent) = (taken.as_input(), sent.as_output());
            // SAFETY: the plugin is live, on its main thread or, active, its audio thread, both the test's; the
            // extension of the id is a `clap_plugin_params`, and the events outlast the call.
            unsafe {
                let params = (*self.plugin).get_extension.expect("the test panics")(
                    self.plugin,
                    CLAP_EXT_PARAMS.as_ptr(),
                )
                .cast::<clap_plugin_params>();
                (*params).flush.expect("the test panics")(
                    self.plugin,
                    taken.as_raw(),
                    sent.as_raw_mut(),
                );
            }
        }

        /// The host's call on its main thread.
        fn on_main_thread(&self) {
            // SAFETY: the plugin is live, on its main thread.
            unsafe { (*self.plugin).on_main_thread.expect("the test panics")(self.plugin) };
        }
    }

    /// A change of the gain to `decibels`.
    fn set_gain(decibels: f64) -> EventBuffer {
        let mut events = EventBuffer::new();
        events.push(&ParamValueEvent::new(
            0,
            ClapId::new(PARAMETERS[0].numeric_id()),
            Pckn::match_all(),
            decibels,
        ));
        events
    }

    /// Runs `test` with a new `Drawing`'s extension.
    fn with_display(test: impl FnOnce(Display<'_>)) {
        with_initialized::<Drawing, _>(&HOST, |plugin| {
            // SAFETY: clack's function of the plugin it made, with a nul-terminated id; the extension it gives for the
            // id is the table.
            let table = unsafe {
                (*plugin).get_extension.expect("the test panics")(
                    plugin,
                    CLAP_EXT_MINI_CURVE_DISPLAY.as_ptr(),
                )
                .cast::<clap_plugin_mini_curve_display>()
                .as_ref()
            };
            test(Display {
                plugin,
                table: table.expect("a plugin with curves offers the extension"),
            });
        });
    }

    /// How many changes of the curves the host was told since the last call.
    fn told() -> usize {
        TOLD.with_borrow_mut(|told| {
            let flags = std::mem::take(&mut told.1);
            assert!(
                flags
                    .iter()
                    .all(|&flags| flags == CLAP_MINI_CURVE_DISPLAY_CURVE_CHANGED)
            );
            flags.len()
        })
    }

    #[test]
    fn a_plugin_without_a_curve_does_not_offer_the_extension() {
        assert!(!offers::<Effect>(CLAP_EXT_MINI_CURVE_DISPLAY));
    }

    #[test]
    fn a_host_reads_the_curves_in_their_order_with_their_kinds_and_axes() {
        with_display(|display| {
            // SAFETY: the plugin is live.
            let count =
                unsafe { display.table.get_curve_count.expect("the test panics")(display.plugin) };
            assert_eq!(count, 3);
            assert_eq!(
                TOLD.with_borrow(|told| told.0.clone()),
                [false],
                "static, told once"
            );
            let (rendered, curves) = display.render(&[Some(2); 5]);
            assert_eq!(rendered, 3);
            let kinds: Vec<_> = curves.iter().map(|&(kind, _)| kind).collect();
            assert_eq!(
                kinds,
                [
                    CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_TRANSFER_CURVE,
                    CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_GAIN_RESPONSE,
                    CLAP_MINI_CURVE_DISPLAY_CURVE_KIND_UNSPECIFIED,
                    -1,
                    -1
                ]
            );
            let names = |index, capacity| display.axis_names(index, capacity);
            let named = |across: &str, up: &str| Some((across.to_owned(), up.to_owned()));
            assert_eq!(names(0, 32), named("Input (dB)", "Output (dB)"));
            assert_eq!(names(1, 32), named("Frequency (Hz)", "Gain (dB)"));
            assert_eq!(names(2, 32), named("Input (dB)", "Reduction (dB)"));
            assert_eq!(names(0, 12), named("Input (dB)", "Output (dB)"));
            assert_eq!(names(0, 11), None, "no room for the nul");
            assert_eq!(names(3, 32), None);
        });
    }

    #[test]
    fn a_curve_s_marks_span_its_axes_and_those_past_them_are_not_painted() {
        with_display(|display| {
            // Levels from -60 to 0 as they are, up from -40 to -20.
            let (_, curves) = display.render(&[Some(7)]);
            assert_eq!(curves[0].1, [0, 0, 1, 32_768, 65_534, 65_535, 65_535]);
            // Of one point the left end's, and of none nothing; a null buffer is left out.
            let (rendered, curves) = display.render(&[None, Some(0), Some(1)]);
            assert_eq!(rendered, 2);
            assert_eq!(curves[0].0, -1);
            assert_eq!(curves[2].1, [1]);
        });
    }

    #[test]
    fn a_long_curve_is_asked_of_the_plugin_a_few_hundred_points_at_a_time() {
        with_display(|display| {
            let (_, curves) = display.render(&[None, None, Some(1_000)]);
            assert!(MOST_POINTS.get() <= 512, "{}", MOST_POINTS.get());
            let marks = &curves[2].1;
            assert!(marks.is_sorted_by(|one, next| one < next));
            assert_eq!((marks[0], marks[999]), (1, 65_534));
        });
    }

    #[test]
    fn the_host_s_hints_are_the_axes_where_they_rise() {
        with_display(|display| {
            let rendered = |hints: [f64; 4]| {
                HINTS.set(Some(hints));
                display.render(&[Some(3)]).1.remove(0).1
            };
            assert_eq!(rendered([-10.0, 10.0, -10.0, 10.0]), [1, 32_768, 65_534]);
            let own = [0, 32_768, 65_535];
            assert_eq!(rendered([-60.0, 0.0, 10.0, 10.0]), own);
            assert_eq!(rendered([0.0, -60.0, f64::NAN, 0.0]), own);
            assert_eq!(rendered([f64::NEG_INFINITY, 0.0, -1e300, 1e300]), own);
        });
    }

    #[test]
    fn frequencies_are_spaced_logarithmically() {
        let at = |across, at| input_at(across, true, at);
        assert_eq!(at((20.0, 20_000.0), 0.0), 20.0);
        assert!((at((20.0, 20_000.0), 1.0 / 3.0) - 200.0).abs() < 0.01);
        assert_eq!(at((20.0, 20_000.0), 1.0), 20_000.0);
        with_display(|display| {
            // From 0 Hz the host's axis is none of a logarithm's.
            HINTS.set(Some([0.0, 20_000.0, -24.0, 24.0]));
            let curve = &Drawing::CURVES[1];
            // SAFETY: the plugin is live, on its main thread.
            let axes = unsafe {
                PluginWrapper::<Clap<Drawing>>::handle(display.plugin, |plugin| {
                    Ok(plugin.main_thread().axes(curve))
                })
            };
            assert_eq!(axes, Some((curve.across(), curve.up())));
        });
    }

    #[test]
    fn the_host_is_told_once_for_each_render_that_the_curves_changed() {
        with_display(|display| {
            let change = |decibels| {
                display.flush(decibels);
                display.on_main_thread();
                told()
            };
            assert_eq!(change(1.0), 0, "not observed");
            display.observe(true);
            assert_eq!(change(2.0), 0, "not rendered yet");
            let (_, curves) = display.render(&[None, Some(1)]);
            assert_eq!(curves[1].1, [mark_of(2.0, (-24.0, 24.0))]);
            assert_eq!(change(2.0), 0, "the same value");
            let callbacks = CALLBACKS.get();
            display.flush(3.0);
            display.flush(4.0);
            assert_eq!(CALLBACKS.get(), callbacks + 1, "asked once while pending");
            assert_eq!(told(), 0, "not from the thread of the change");
            display.on_main_thread();
            assert_eq!(told(), 1);
            assert_eq!(change(5.0), 0, "not rendered since");
            display.render(&[Some(1)]);
            assert_eq!(change(6.0), 1);

            // A state of the plugin's own, without a parameter's change.
            display.render(&[Some(1)]);
            NOTIFIER.with_borrow(|notifier| {
                notifier
                    .as_ref()
                    .expect("the test panics")
                    .notify(Notice::State);
            });
            display.on_main_thread();
            assert_eq!(told(), 1);
            display.render(&[Some(1)]);
            display.observe(false);
            assert_eq!(change(7.0), 0, "no longer observed");
        });
    }

    #[test]
    fn a_change_in_a_block_asks_for_the_main_thread_and_a_value_the_processor_shows_does_not() {
        with_display(|display| {
            display.observe(true);
            display.render(&[Some(1)]);
            let plugin = display.plugin;
            // SAFETY: clack's functions of the plugin it made, in the order CLAP has, on the test's thread, which is
            // its main thread and its audio thread; the plugin is processing for the blocks.
            unsafe {
                let raw = &*plugin;
                assert!(raw.activate.expect("the test panics")(
                    plugin, 48_000.0, 1, 64
                ));
                assert!(raw.start_processing.expect("the test panics")(plugin));
                let callbacks = CALLBACKS.get();
                process_mono(plugin, &EventBuffer::new());
                assert_eq!(CALLBACKS.get(), callbacks, "the peak it shows");
                process_mono(plugin, &set_gain(3.0));
                assert_eq!(CALLBACKS.get(), callbacks + 1);
                display.on_main_thread();
                assert_eq!(told(), 1);
                raw.stop_processing.expect("the test panics")(plugin);
                raw.deactivate.expect("the test panics")(plugin);
            }
        });
    }
}
