// The reload forwarder: links into the AU or AAX glue in place of the Rust library, loads the plugin's Rust library
// (a cdylib built without PLUGFRAME_BUNDLE, which exports plugframe.h) from PF_RELOAD_DYLIB, and loads it again each
// time it changes, swapping every live instance for one of the new image with the old one's state.
//
// The glue holds a handle, never the image's instance, so that what it keeps (parameter delegates, the GUI's
// instance) stays valid across a swap. A swap happens on the main thread, in a call the glue makes from its timer: the
// new instance is made, given what the glue told the old one, the old one's state and its set-up; then it takes the
// old one's place, and the old one is freed once no call uses it. An image is never unloaded: its thread locals keep
// dyld from unloading it, and a host may still hold a pointer into it.
//
// Experimental, for development builds only.

#include "plugframe.h"
#if defined(__APPLE__)
#include "plugframe_au.h"
#endif

#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <dlfcn.h>
#include <mutex>
#include <string>
#include <sys/stat.h>
#include <thread>
#include <unistd.h>
#include <vector>
#if defined(__APPLE__)
#include <copyfile.h>
#include <os/log.h>
#endif

#include "pf_reload.h"

#ifndef PF_RELOAD_DYLIB
#error "PF_RELOAD_DYLIB names the Rust library to load"
#endif

namespace
{

#if defined(__APPLE__)
os_log_t Log()
{
	static os_log_t log = os_log_create("dev.plugframe.reload", "reload");
	return log;
}
#define PF_LOG(...) os_log(Log(), __VA_ARGS__)
#else
#define PF_LOG(...) (std::fprintf(stderr, __VA_ARGS__), std::fputc('\n', stderr))
#endif

} // namespace

void (*gDetachView)(void* view) = nullptr;
void (*gAttachView)(void* view) = nullptr;

#include "pf_reload_generated.inc"

/// An instance of an image.
struct PF_Bound
{
	PfImage* image;
	PfPlugin* inner;
};

struct PF_Handle;

/// An editor the glue opened, which a swap closes and opens again on the new instance.
struct PF_EditorHandle
{
	PF_Handle* handle;
	PfImage* image;
	PfEditor* inner;
	void* parent;
	PfResizer resizer;
};

/// What the glue holds for an instance.
struct PF_Handle
{
	std::atomic<PF_Bound*> bound;
	/// Calls under way that may use the bound instance.
	std::atomic<int> inflight{ 0 };
	std::string format;
	uint32_t kind = 0;

	// What the glue told the instance, which a swap tells the new one.
	std::mutex told;
	bool hasEdits = false;
	PfEdits edits{};
	bool hasHost = false;
	std::string hostName, hostVersion;
	bool hostNameNull = true, hostVersionNull = true;
	bool hasRole = false;
	uint32_t role = 0;
	bool hasTrack = false;
	std::string track;
	bool trackNull = true;
	bool connected = false;
	bool hasBypass = false;
	bool bypassed = false;
	bool offline = false;
	bool prepared = false;
	double sampleRate = 0.0;
	uint32_t input = 0, output = 0, key = 0, maxFrames = 0;

	std::vector<PF_EditorHandle*> editors;
	std::vector<void*> views;
	/// Notices to add to the next plugframe_take_notices, as a swap changes what the host was told.
	std::atomic<uint32_t> notices{ 0 };
};

namespace
{

struct PF_Timer
{
	PfImage* image;
	PfTimer* inner;
};

std::mutex gImagesLock;
std::atomic<PfImage*> gCurrent{ nullptr };
std::vector<PfImage*> gImages;
std::mutex gHandlesLock;
std::vector<PF_Handle*> gHandles;

/// The source library's state as last loaded.
struct timespec gLoadedTime{};
off_t gLoadedSize = 0;
std::chrono::steady_clock::time_point gLastCheck{};

bool SameTime(const struct timespec& a, const struct timespec& b)
{
	return a.tv_sec == b.tv_sec && a.tv_nsec == b.tv_nsec;
}

/// Copies the source library to a path of its own and loads it; null when it cannot.
PfImage* LoadImage(unsigned generation)
{
	struct stat source{};
	if (stat(PF_RELOAD_DYLIB, &source) != 0)
	{
		PF_LOG("plugframe reload: no library at %{public}s", PF_RELOAD_DYLIB);
		return nullptr;
	}
	const char* tmp = getenv("TMPDIR");
	std::string copy = std::string(tmp && *tmp ? tmp : "/tmp/") + "plugframe-reload-" + std::to_string(getpid()) + "-" +
	                   std::to_string(reinterpret_cast<uintptr_t>(&gCurrent)) + "-" + std::to_string(generation) +
	                   ".dylib";
#if defined(__APPLE__)
	if (copyfile(PF_RELOAD_DYLIB, copy.c_str(), nullptr, COPYFILE_ALL) != 0)
	{
		PF_LOG("plugframe reload: could not copy %{public}s to %{public}s", PF_RELOAD_DYLIB, copy.c_str());
		return nullptr;
	}
#endif
	void* library = dlopen(copy.c_str(), RTLD_NOW | RTLD_LOCAL);
	// The image stays mapped; the copy is not needed on disk.
	unlink(copy.c_str());
	if (!library)
	{
		PF_LOG("plugframe reload: %{public}s", dlerror());
		return nullptr;
	}
	auto* image = new PfImage{};
	image->library = library;
	image->generation = generation;
	PF_ResolveImage(*image);
	if (const char* missing = PF_MissingSymbol(*image))
	{
		// Another version of the glue's ABI, or a library built for a VST3 or CLAP bundle, which leaves it out.
		PF_LOG("plugframe reload: %{public}s has no %{public}s", copy.c_str(), missing);
		delete image;
		return nullptr;
	}
	gLoadedTime = source.st_mtimespec;
	gLoadedSize = source.st_size;
	PF_LOG("plugframe reload: loaded generation %u from %{public}s", generation, copy.c_str());
	return image;
}

void Enter(PF_Handle* handle)
{
	handle->inflight.fetch_add(1, std::memory_order_seq_cst);
}

void Leave(PF_Handle* handle)
{
	handle->inflight.fetch_sub(1, std::memory_order_release);
}

/// Whether the parameters of two instances are the same to the host: the glue described them from the first.
bool SameParameters(PfImage* a, PfPlugin* x, PfImage* b, PfPlugin* y)
{
	const uint32_t count = a->plugframe_parameter_count(x);
	if (count != b->plugframe_parameter_count(y))
		return false;
	for (uint32_t index = 0; index < count; ++index)
	{
		const PfParameterInfo p = a->plugframe_parameter_info(x, index);
		const PfParameterInfo q = b->plugframe_parameter_info(y, index);
		if (p.id != q.id || p.steps != q.steps || p.min != q.min || p.max != q.max ||
		    p.default_value != q.default_value || p.automatable != q.automatable || p.toggle != q.toggle ||
		    p.logarithmic != q.logarithmic || p.surface_steps != q.surface_steps || p.in_presets != q.in_presets ||
		    p.choices != q.choices)
			return false;
	}
	return true;
}

/// Swaps the handle's instance for one of image; false, leaving it as it is, when the new one cannot take its place.
bool Swap(PF_Handle* handle, PfImage* image)
{
	PF_Bound* const old = handle->bound.load(std::memory_order_acquire);
	PfPlugin* const inner = image->plugframe_new(handle->format.c_str(), handle->kind);
	if (!inner)
	{
		PF_LOG("plugframe reload: the new image made no instance");
		return false;
	}
	if (!SameParameters(old->image, old->inner, image, inner))
	{
		PF_LOG("plugframe reload: the parameters changed, which the host took from the shell: rebuild it");
		image->plugframe_free(inner);
		return false;
	}
	{
		const std::lock_guard<std::mutex> told(handle->told);
		if (handle->hasEdits)
			image->plugframe_set_edits(inner, handle->edits);
		if (handle->hasHost)
			image->plugframe_set_host(inner, handle->hostNameNull ? nullptr : handle->hostName.c_str(),
			                          handle->hostVersionNull ? nullptr : handle->hostVersion.c_str());
		if (handle->hasRole)
			image->plugframe_set_role(inner, handle->role);
		if (handle->hasTrack)
			image->plugframe_set_track_name(inner, handle->trackNull ? nullptr : handle->track.c_str());
		if (handle->connected)
			image->plugframe_host_connected(inner);
	}
	const PfBytes state = old->image->plugframe_save(old->inner, false);
	if (state.data)
	{
		image->plugframe_restore(inner, state.data, state.len, false);
		old->image->plugframe_bytes_free(state);
	}
	{
		const std::lock_guard<std::mutex> told(handle->told);
		if (handle->hasBypass)
			image->plugframe_set_bypass(inner, handle->bypassed);
		if (handle->offline)
			image->plugframe_set_offline(inner, true);
		if (handle->prepared &&
		    !image->plugframe_prepare(inner, handle->sampleRate, handle->input, handle->output, handle->key,
		                              handle->maxFrames))
		{
			PF_LOG("plugframe reload: the new instance could not be set up as the old one was");
			image->plugframe_free(inner);
			return false;
		}
	}

	// The editors and views close on the old instance before it goes.
	for (PF_EditorHandle* editor : handle->editors)
	{
		editor->image->plugframe_editor_close(editor->inner);
		editor->inner = nullptr;
	}
	for (void* view : handle->views)
		if (gDetachView)
			gDetachView(view);

	handle->bound.store(new PF_Bound{ image, inner }, std::memory_order_seq_cst);
	// The calls that may hold the old instance end; a call that begins now takes the new one. This waits only for
	// calls under way, which a host keeps short: a block, a parameter's text.
	const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(2);
	bool drained = false;
	while (std::chrono::steady_clock::now() < deadline)
	{
		if (handle->inflight.load(std::memory_order_acquire) == 0)
		{
			drained = true;
			break;
		}
		std::this_thread::yield();
	}
	if (drained)
	{
		old->image->plugframe_free(old->inner);
		delete old;
	}
	else
	{
		PF_LOG("plugframe reload: a call kept the old instance; leaving it");
	}

	for (PF_EditorHandle* editor : handle->editors)
	{
		editor->image = image;
		editor->inner = image->plugframe_editor_open(inner, editor->parent, editor->resizer);
		const PfSize size = image->plugframe_editor_size(inner);
		if (editor->inner)
			editor->resizer.resize(editor->resizer.context, size);
	}
	for (void* view : handle->views)
		if (gAttachView)
			gAttachView(view);
	handle->notices.fetch_or(PF_NOTICE_LATENCY | PF_NOTICE_TAIL, std::memory_order_relaxed);
	return true;
}

/// On the main thread: loads the library again where it changed, and swaps every instance.
void CheckReload()
{
	const auto now = std::chrono::steady_clock::now();
	if (now - gLastCheck < std::chrono::milliseconds(300))
		return;
	gLastCheck = now;
	struct stat source{};
	if (stat(PF_RELOAD_DYLIB, &source) != 0)
		return;
	if (SameTime(source.st_mtimespec, gLoadedTime) && source.st_size == gLoadedSize)
		return;
	// A library the linker is still writing: wait until it has not changed for a moment.
	if (time(nullptr) - source.st_mtimespec.tv_sec < 1)
		return;

	PfImage* image = nullptr;
	{
		const std::lock_guard<std::mutex> lock(gImagesLock);
		image = LoadImage(static_cast<unsigned>(gImages.size()));
		if (!image)
		{
			// Not again until the library changes.
			gLoadedTime = source.st_mtimespec;
			gLoadedSize = source.st_size;
			return;
		}
		gImages.push_back(image);
	}
	const auto began = std::chrono::steady_clock::now();
	unsigned swapped = 0, kept = 0;
	{
		const std::lock_guard<std::mutex> lock(gHandlesLock);
		for (PF_Handle* handle : gHandles)
			(Swap(handle, image) ? swapped : kept)++;
	}
	// New instances come from the new image, unless an instance kept the old one: the old shell's parameters.
	if (kept == 0)
		gCurrent.store(image, std::memory_order_release);
	const auto took =
	    std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - began).count();
	PF_LOG("plugframe reload: generation %u: %u instances swapped, %u kept, in %lld us", image->generation, swapped,
	       kept, static_cast<long long>(took));
}

} // namespace

PfImage* PF_CurrentImage()
{
	static std::once_flag once;
	std::call_once(once, [] {
		const std::lock_guard<std::mutex> lock(gImagesLock);
		PfImage* image = LoadImage(0);
		if (image)
			gImages.push_back(image);
		gCurrent.store(image, std::memory_order_release);
	});
	return gCurrent.load(std::memory_order_acquire);
}

PF_Guard::PF_Guard(const PfPlugin* plugin)
	: handle(reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin)))
{
	Enter(handle);
	PF_Bound* const bound = handle->bound.load(std::memory_order_seq_cst);
	image = bound->image;
	inner = bound->inner;
}

PF_Guard::~PF_Guard()
{
	Leave(handle);
}

const PfPlugin* PF_ReloadInner(const PfPlugin* plugin)
{
	if (!plugin)
		return nullptr;
	return reinterpret_cast<const PF_Handle*>(plugin)->bound.load(std::memory_order_acquire)->inner;
}

PfImage* PF_ReloadImage(const PfPlugin* plugin)
{
	return reinterpret_cast<const PF_Handle*>(plugin)->bound.load(std::memory_order_acquire)->image;
}

const PfPlugin* PF_ReloadHandleOf(const PfPlugin* inner)
{
	const std::lock_guard<std::mutex> lock(gHandlesLock);
	for (PF_Handle* handle : gHandles)
		if (handle->bound.load(std::memory_order_acquire)->inner == inner)
			return reinterpret_cast<const PfPlugin*>(handle);
	return nullptr;
}

void PF_ReloadAddView(const PfPlugin* plugin, void* view)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	const std::lock_guard<std::mutex> lock(gHandlesLock);
	handle->views.push_back(view);
}

void PF_ReloadRemoveView(const PfPlugin* plugin, void* view)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	const std::lock_guard<std::mutex> lock(gHandlesLock);
	std::erase(handle->views, view);
}

#if defined(__APPLE__)
PfCocoaView PF_ReloadImageCocoaView(const PfPlugin* plugin)
{
	return PF_ReloadImage(plugin)->plugframe_au_cocoa_view();
}
#endif

extern "C" {

PfPlugin* plugframe_new(const char* format, uint32_t kind)
{
	PfImage* const image = PF_CurrentImage();
	if (!image)
		return nullptr;
	PfPlugin* const inner = image->plugframe_new(format, kind);
	if (!inner)
		return nullptr;
	auto* handle = new PF_Handle{};
	handle->bound.store(new PF_Bound{ image, inner });
	handle->format = format ? format : "";
	handle->kind = kind;
	const std::lock_guard<std::mutex> lock(gHandlesLock);
	gHandles.push_back(handle);
	return reinterpret_cast<PfPlugin*>(handle);
}

void plugframe_free(PfPlugin* plugin)
{
	if (!plugin)
		return;
	auto* handle = reinterpret_cast<PF_Handle*>(plugin);
	{
		const std::lock_guard<std::mutex> lock(gHandlesLock);
		std::erase(gHandles, handle);
	}
	PF_Bound* const bound = handle->bound.load();
	bound->image->plugframe_free(bound->inner);
	delete bound;
	delete handle;
}

PfBytes plugframe_save(const PfPlugin* plugin, bool preset)
{
	const PF_Guard guard(plugin);
	const PfBytes inner = guard.image->plugframe_save(guard.inner, preset);
	if (!inner.data)
		return inner;
	// A copy of the forwarder's own, which plugframe_bytes_free frees whatever image is current then.
	auto* data = new uint8_t[inner.len];
	std::memcpy(data, inner.data, inner.len);
	guard.image->plugframe_bytes_free(inner);
	return PfBytes{ data, inner.len };
}

void plugframe_bytes_free(PfBytes bytes)
{
	delete[] bytes.data;
}

uint32_t plugframe_restore(const PfPlugin* plugin, const uint8_t* data, size_t len, bool preset)
{
	const PF_Guard guard(plugin);
	return guard.image->plugframe_restore(guard.inner, data, len, preset);
}

PfTimer* plugframe_timer_start(void* context, void (*tick)(void* context))
{
	PfImage* const image = PF_CurrentImage();
	PfTimer* const inner = image->plugframe_timer_start(context, tick);
	if (!inner)
		return nullptr;
	return reinterpret_cast<PfTimer*>(new PF_Timer{ image, inner });
}

void plugframe_timer_stop(PfTimer* timer)
{
	if (!timer)
		return;
	auto* own = reinterpret_cast<PF_Timer*>(timer);
	own->image->plugframe_timer_stop(own->inner);
	delete own;
}

PfEditor* plugframe_editor_open(const PfPlugin* plugin, void* parent, PfResizer resizer)
{
	PfEditor* inner = nullptr;
	PfImage* image = nullptr;
	{
		const PF_Guard guard(plugin);
		image = guard.image;
		inner = guard.image->plugframe_editor_open(guard.inner, parent, resizer);
	}
	if (!inner)
		return nullptr;
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	auto* editor = new PF_EditorHandle{ handle, image, inner, parent, resizer };
	const std::lock_guard<std::mutex> lock(gHandlesLock);
	handle->editors.push_back(editor);
	return reinterpret_cast<PfEditor*>(editor);
}

void plugframe_editor_close(PfEditor* editor)
{
	if (!editor)
		return;
	auto* own = reinterpret_cast<PF_EditorHandle*>(editor);
	{
		const std::lock_guard<std::mutex> lock(gHandlesLock);
		std::erase(own->handle->editors, own);
	}
	if (own->inner)
		own->image->plugframe_editor_close(own->inner);
	delete own;
}

uint32_t plugframe_take_notices(const PfPlugin* plugin)
{
	CheckReload();
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	const uint32_t swapped = handle->notices.exchange(0, std::memory_order_relaxed);
	const PF_Guard guard(plugin);
	return guard.image->plugframe_take_notices(guard.inner) | swapped;
}

void plugframe_take_edits(const PfPlugin* plugin)
{
	CheckReload();
	const PF_Guard guard(plugin);
	guard.image->plugframe_take_edits(guard.inner);
}

#if defined(__APPLE__)
void plugframe_au_take_edits(const PfPlugin* plugin, void* unit, void* context, bool (*alive)(void* context))
{
	CheckReload();
	const PF_Guard guard(plugin);
	guard.image->plugframe_au_take_edits(guard.inner, unit, context, alive);
}
#endif

void plugframe_set_bypass(const PfPlugin* plugin, bool bypassed)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->hasBypass = true;
		handle->bypassed = bypassed;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_bypass(guard.inner, bypassed);
}

void plugframe_set_edits(const PfPlugin* plugin, PfEdits edits)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->hasEdits = true;
		handle->edits = edits;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_edits(guard.inner, edits);
}

void plugframe_host_connected(const PfPlugin* plugin)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->connected = true;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_host_connected(guard.inner);
}

void plugframe_set_offline(const PfPlugin* plugin, bool offline)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->offline = offline;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_offline(guard.inner, offline);
}

bool plugframe_switch_offline(const PfPlugin* plugin, bool offline, bool deferred)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	const PF_Guard guard(plugin);
	const bool switched = guard.image->plugframe_switch_offline(guard.inner, offline, deferred);
	if (switched)
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->offline = offline;
	}
	return switched;
}

void plugframe_set_track_name(const PfPlugin* plugin, const char* name)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->hasTrack = true;
		handle->trackNull = !name;
		handle->track = name ? name : "";
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_track_name(guard.inner, name);
}

void plugframe_set_host(const PfPlugin* plugin, const char* name, const char* version)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->hasHost = true;
		handle->hostNameNull = !name;
		handle->hostName = name ? name : "";
		handle->hostVersionNull = !version;
		handle->hostVersion = version ? version : "";
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_host(guard.inner, name, version);
}

void plugframe_set_role(const PfPlugin* plugin, uint32_t role)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->hasRole = true;
		handle->role = role;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_role(guard.inner, role);
}

bool plugframe_prepare(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output, uint32_t key,
                       uint32_t max_frames)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	const PF_Guard guard(plugin);
	const bool prepared = guard.image->plugframe_prepare(guard.inner, sample_rate, input, output, key, max_frames);
	const std::lock_guard<std::mutex> told(handle->told);
	handle->prepared = prepared;
	if (prepared)
	{
		handle->sampleRate = sample_rate;
		handle->input = input;
		handle->output = output;
		handle->key = key;
		handle->maxFrames = max_frames;
	}
	return prepared;
}

void plugframe_stop(const PfPlugin* plugin)
{
	auto* handle = reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->prepared = false;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_stop(guard.inner);
}

} // extern "C"
