//! What a VST3 host shows a plugin's progresses through, its component handler's `IProgress`.

use plugframe::ProgressKind;
use plugframe::wrapper::ProgressHost;
use vst3::ComPtr;
use vst3::Steinberg::Vst::IProgress_::ProgressType_::{AsyncStateRestoration, UIBackgroundTask};
use vst3::Steinberg::Vst::{IProgress, IProgressTrait, TChar};
use vst3::Steinberg::kResultOk;

/// A host's progresses, on its UI thread.
pub(crate) struct HostProgress(pub(crate) ComPtr<IProgress>);

impl ProgressHost for HostProgress {
    fn start(&self, kind: ProgressKind, description: &str) -> Option<u64> {
        let kind = match kind {
            ProgressKind::StateRestoration => AsyncStateRestoration,
            _ => UIBackgroundTask,
        };
        let description: Vec<TChar> = description.encode_utf16().chain([0]).collect();
        let mut id = 0;
        // SAFETY: the host's object is alive while it is held, and is called on the UI thread; the description is
        // nul-terminated and outlives the call, as the id does.
        (unsafe { self.0.start(kind, description.as_ptr(), &mut id) } == kResultOk).then_some(id)
    }

    fn update(&self, id: u64, done: f64) {
        // SAFETY: as above.
        unsafe { self.0.update(id, done) };
    }

    fn finish(&self, id: u64) {
        // SAFETY: as above.
        unsafe { self.0.finish(id) };
    }
}
