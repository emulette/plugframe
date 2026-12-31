// The hot reload forwarder, of a development build cargo plugframe makes with --hot-reload: links into the AU or AAX
// glue in place of the Rust library, loads the plugin's Rust library (a cdylib built without PLUGFRAME_BUNDLE, which
// exports plugframe.h) from PF_RELOAD_DYLIB, and loads it again each time it changes, swapping every live instance for
// one of the new image, which takes the old one's state.
//
// The glue holds a handle, never the image's instance, so that what it keeps (parameter delegates, the GUI's instance)
// stays valid across a swap. A swap happens on the main thread, in a call the glue makes from its timer: the new
// instance is made, given what the glue told the old one, the old one's state and its set-up; then it takes the old
// one's place, and the old one is freed on a later tick, once no call holds it. An image is never unloaded: its thread
// locals keep dyld from unloading it, and a host may still hold a pointer into it. A swap that would change what the
// bundle described to the host, or what the host keeps of an instance, is refused: building the bundle again takes it.
// A swap is not seamless: the old instance's output stops at a block and the new one's starts.

#include "plugframe.h"
#if defined(__APPLE__)
#include "plugframe_au.h"
#endif

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <mutex>
#include <optional>
#include <string>
#include <system_error>
#include <tuple>
#include <utility>
#include <vector>
#if defined(_WIN32)
#define NOMINMAX
#include <process.h>
#include <windows.h>
#else
#include <dlfcn.h>
#include <unistd.h>
#endif
#if defined(__APPLE__)
#include <os/log.h>
#endif

#include "pf_reload.h"

#ifndef PF_RELOAD_DYLIB
#error "PF_RELOAD_DYLIB names the Rust library to load"
#endif

/// What cargo plugframe's validate-au knows a hot reload shell's binary by, as bytes the binary carries: kept by the
/// linker as used, or on Windows exported, whatever the bundle exports otherwise.
#if defined(_WIN32)
extern "C" __declspec(dllexport) const char plugframe_hot_reload_shell[] = "plugframe_hot_reload_shell";
#else
extern "C" __attribute__((used)) const char plugframe_hot_reload_shell[] = "plugframe_hot_reload_shell";
#endif

namespace
{

// PF_S is a string argument's conversion: public in the unified log, which hides one otherwise.
#if defined(__APPLE__)
os_log_t Log()
{
	static os_log_t log = os_log_create("dev.plugframe.reload", "reload");
	return log;
}
#define PF_S "%{public}s"
#define PF_LOG(...) os_log(Log(), __VA_ARGS__)
#elif defined(_WIN32)
/// The longest line logged: a longer one is cut.
constexpr size_t cLogLineCapacity = 1024;
#define PF_S "%s"
#define PF_LOG(...)                                                                                                    \
	do                                                                                                                 \
	{                                                                                                                  \
		char line[cLogLineCapacity];                                                                                   \
		std::snprintf(line, sizeof line, __VA_ARGS__);                                                                 \
		OutputDebugStringA(line);                                                                                      \
		OutputDebugStringA("\n");                                                                                      \
	} while (false)
#endif

/// A symbol of a loaded library; null for none.
void* PF_Symbol(void* library, const char* name)
{
#if defined(_WIN32)
	return reinterpret_cast<void*>(GetProcAddress(static_cast<HMODULE>(library), name));
#else
	return dlsym(library, name);
#endif
}

/// How often the library is looked at, at most, as the glue's timers tick faster: as the Rust shells' HOT_RELOAD_PERIOD,
/// often enough that a build is in the host by the time the developer looks.
constexpr auto cLookPeriod = std::chrono::milliseconds(300);
/// How long the library must not have changed before it is loaded, as the Rust shells' SETTLED_AFTER: the linker, and
/// the ad hoc signature on macOS, write it in more than one step, and a second without a change is past the last.
constexpr auto cSettled = std::chrono::seconds(1);
/// How old a copy another process left must be before it is removed: older than a load takes.
constexpr auto cStaleCopyAge = std::chrono::seconds(60);
/// What every copy of the library is named from, as the Rust shells name theirs.
constexpr const char* cCopyPrefix = "plugframe-hot-reload-";
/// The room given a label, group name, bus name, meter name or choice's text compared, nul included: far past any a
/// host shows. One that does not fit compares by what was written of it and that it did not fit.
constexpr size_t cLabelCapacity = 4096;
/// The most layouts, bus pairs and auxiliary buses compared: more than any plugin has.
constexpr uint32_t cLayoutCapacity = 64;

} // namespace

void (*gDetachView)(void* view) = nullptr;
void (*gAttachView)(void* view) = nullptr;
void (*gOrphanView)(void* view) = nullptr;

#include "pf_reload_generated.inc"

/// An instance of an image, and the calls that hold it. Never freed while a guard may still reach it: see PF_Guard.
struct PF_Bound
{
	PfImage* image;
	PfPlugin* inner;
	std::atomic<size_t> holders{ 0 };
};

struct PF_Handle;

/// What the glue told an instance, which a swap tells the new one.
struct PF_Told
{
	bool hasEdits = false;
	PfEdits edits{};
	bool hasHost = false;
	std::string hostName, hostVersion;
	bool hostNameNull = true, hostVersionNull = true;
	/// The host's language and the project's path, as the glue gave them; none where it gave none, and empty for null,
	/// which tells the same.
	std::optional<std::string> language, projectPath;
	bool hasRole = false;
	uint32_t role = 0;
	/// A preview is under way, and the analysis is told of it.
	bool previews = false, previewsAnalysis = false;
	bool refusesBypass = false;
	bool hasTrack = false;
	std::string track;
	bool trackNull = true;
	/// The name the host gave the instance, as the glue gave it; none for null.
	std::optional<std::string> instanceName;
	uint64_t instanceGroup = 0;
	bool connected = false;
	bool offline = false;
	bool prepared = false;
	double sampleRate = 0.0;
	uint32_t input = 0, output = 0, key = 0, maxFrames = 0;
	/// The channels with a processor each (plugframe_prepare_per_channel); 0 where it is set up in input and output.
	uint32_t channels = 0;
};

/// An editor the glue opened, which a swap closes and opens again on the new instance.
struct PF_EditorHandle
{
	PF_Handle* handle;
	PfImage* image;
	PfEditor* inner;
	void* parent;
	PfEditorHost host;
	/// The scale the glue gave last; none where it gave none.
	std::optional<double> scale;
};

/// What the glue holds for an instance.
struct PF_Handle
{
	std::atomic<PF_Bound*> bound;
	std::string format;
	uint32_t kind = 0;

	// What the glue told the instance, which a swap tells the new one, under told.
	std::mutex told;
	PF_Told said;
	/// Held as the glue sets processing up or ends it, and as a swap puts the new instance in place, set up as the old
	/// one then is: the glue may do so off the main thread. Not told, which an edit within the call takes.
	std::mutex settingUp;
	/// The bypass the glue gave last, from its audio thread: -1 for none, 0 or 1.
	std::atomic<int> bypass{ -1 };

	/// The parameters, by index, in a gesture the host was told of: on the main thread.
	std::vector<uint32_t> gestures;
	/// Whether a swap changed the latency from the one the host was told, which the glue's next check of it says.
	std::atomic<bool> latencyChanged{ false };
#if defined(__APPLE__)
	/// Whether the AU glue takes the instance's edits, on the main thread: a swapped-out instance then gives the host
	/// the edits it still holds, a gesture's end among them, at the glue's next take, with what that take passes, which
	/// holds only for that call.
	bool auTakes = false;
#endif

	std::vector<PF_EditorHandle*> editors;
	std::vector<void*> views;
	/// Instances swapped out, which the main thread frees once no call holds them.
	std::vector<PF_Bound*> retiring;
	/// Notices to add to the next plugframe_take_notices, as a swap changes what the host was told.
	std::atomic<uint32_t> notices{ 0 };

	/// Whether a swap of the instance is under way, and whether the glue freed the handle within it, which the look
	/// then does once the swap ends: under gHandlesLock.
	bool swapping = false;
	bool freed = false;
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
/// Every image loaded, the first the one the bundle described the plugin by.
std::vector<PfImage*> gImages;
/// Recursive, as a swap holds it while the plugin and the host, which it calls, may make and free instances and open and
/// close editors on the main thread, as a nested event loop does.
std::recursive_mutex gHandlesLock;
std::vector<PF_Handle*> gHandles;

/// The source library as last loaded: when it was written and how long it was.
std::filesystem::file_time_type gLoadedTime{};
uintmax_t gLoadedSize = 0;
std::chrono::steady_clock::time_point gLastLook{};
/// Whether a look at the library is under way, on the main thread.
bool gLooking = false;

/// The source library's path, from PF_RELOAD_DYLIB's UTF-8.
std::filesystem::path Source()
{
	const std::string utf8 = PF_RELOAD_DYLIB;
	return std::filesystem::path(std::u8string(utf8.begin(), utf8.end()));
}

PF_Handle* HandleOf(const PfPlugin* plugin)
{
	return reinterpret_cast<PF_Handle*>(const_cast<PfPlugin*>(plugin));
}

/// Removes the copies of a library that processes no longer running left in folder, older than cStaleCopyAge: one
/// still loaded, as Windows keeps, is not removed.
void RemoveStaleCopies(const std::filesystem::path& folder)
{
	std::error_code ended;
	const auto now = std::filesystem::file_time_type::clock::now();
	// In the system's own characters: a name on Windows may have none in the code page a std::string is in, and throws.
	const std::filesystem::path prefix(cCopyPrefix);
	for (std::filesystem::directory_iterator entry(folder, ended), end; !ended && entry != end; entry.increment(ended))
	{
		std::error_code error;
		const auto written = entry->last_write_time(error);
		if (error || !entry->path().filename().native().starts_with(prefix.native()) || now - written < cStaleCopyAge)
			continue;
		std::filesystem::remove(entry->path(), error);
	}
}

/// Tells image's library its status: with no refusal, its generation; with one, why generation was not swapped in for
/// it, which its editor shows.
void Tell(const PfImage* image, unsigned generation, const char* refusal)
{
	image->notice(generation, refusal);
}

/// Copies the source library to a path of its own and loads it; null when it cannot.
PfImage* LoadLibraryImage(unsigned generation)
{
	std::error_code error;
	const std::filesystem::path source = Source();
	const auto written = std::filesystem::last_write_time(source, error);
	const uintmax_t size = error ? 0 : std::filesystem::file_size(source, error);
	if (error)
	{
		PF_LOG("plugframe hot reload: no library at " PF_S, PF_RELOAD_DYLIB);
		return nullptr;
	}
	gLoadedTime = written;
	gLoadedSize = size;
	const std::filesystem::path folder = std::filesystem::temp_directory_path(error);
	if (error)
		return nullptr;
	if (generation == 0)
		RemoveStaleCopies(folder);
#if defined(_WIN32)
	const unsigned long process = static_cast<unsigned long>(_getpid());
	const char* extension = ".dll";
#else
	const unsigned long process = static_cast<unsigned long>(getpid());
	const char* extension = ".dylib";
#endif
	// Of this process and this bundle: another bundle's forwarder in the process has another gCurrent. And of the time,
	// as a path the process loaded before is not to come again: Windows keeps its copy from being written over, and
	// macOS gives the image loaded from it. A count would start again in a bundle the host let go and loaded again.
	const auto now = std::chrono::system_clock::now().time_since_epoch().count();
	const std::filesystem::path copy =
	    folder / (std::string(cCopyPrefix) + std::to_string(process) + "-" +
	              std::to_string(reinterpret_cast<uintptr_t>(&gCurrent)) + "-" + std::to_string(now) + extension);
	if (!std::filesystem::copy_file(source, copy, error))
	{
		PF_LOG("plugframe hot reload: could not copy " PF_S, PF_RELOAD_DYLIB);
		return nullptr;
	}
	// Dated now, not as the build it copies, which copy_file keeps: another process's sweep takes a copy by its age as
	// one no process is about to load.
	std::filesystem::last_write_time(copy, std::filesystem::file_time_type::clock::now(), error);
#if defined(_WIN32)
	void* library = LoadLibraryW(copy.c_str());
	if (!library)
		PF_LOG("plugframe hot reload: could not load " PF_S ": error %lu", PF_RELOAD_DYLIB, GetLastError());
#else
	void* library = dlopen(copy.c_str(), RTLD_NOW | RTLD_LOCAL);
	if (!library)
		PF_LOG("plugframe hot reload: " PF_S, dlerror());
#endif
	// The image stays mapped; the copy is not needed on disk. Windows keeps a loaded one, which a later process removes.
	std::filesystem::remove(copy, error);
	if (!library)
		return nullptr;
	auto* image = new PfImage{};
	image->library = library;
	image->generation = generation;
	PF_ResolveImage(*image);
	if (const char* missing = PF_MissingSymbol(*image))
	{
		// Another version of the glue's ABI, or a library built for a VST3 or CLAP bundle, which leaves it out.
		PF_LOG("plugframe hot reload: " PF_S " has no " PF_S, PF_RELOAD_DYLIB, missing);
		delete image;
#if defined(_WIN32)
		// Nothing of it was called: let go of, its copy can be removed.
		FreeLibrary(static_cast<HMODULE>(library));
		std::filesystem::remove(copy, error);
#endif
		return nullptr;
	}
	Tell(image, generation, nullptr);
	PF_LOG("plugframe hot reload: loaded generation %u of " PF_S, generation, PF_RELOAD_DYLIB);
	return image;
}

/// A list a function of the ABI writes, up to cLayoutCapacity, with how many there are.
template <typename Write>
std::vector<uint32_t> Listed(Write write)
{
	std::array<uint32_t, cLayoutCapacity> items{};
	const uint32_t count = write(items.data(), cLayoutCapacity);
	std::vector<uint32_t> listed(items.begin(), items.begin() + std::min(count, cLayoutCapacity));
	listed.push_back(count);
	return listed;
}

/// A text a function of the ABI writes, with whether it fit: what it wrote of one that did not, empty for none.
template <typename Write>
std::pair<bool, std::string> Written(Write write)
{
	std::vector<char> text(cLabelCapacity, '\0');
	const bool fit = write(text.data(), text.size());
	text.back() = '\0';
	return { fit, std::string(text.data()) };
}

/// What the bundle described of the plugin from its image without an instance: why b's differs from a's, or null.
const char* DescriptionChange(PfImage* a, PfImage* b)
{
	if (a->plugframe_shape() != b->plugframe_shape() || a->plugframe_sidechain() != b->plugframe_sidechain() ||
	    a->plugframe_gain_reduction_meter() != b->plugframe_gain_reduction_meter())
		return "the buses, MIDI or gain reduction meter changed";
	if (a->plugframe_requests_transport() != b->plugframe_requests_transport())
		return "whether the plugin asks the host to play and stop changed";
	if (Listed([a](uint32_t* items, uint32_t capacity) { return a->plugframe_layouts(items, capacity); }) !=
	    Listed([b](uint32_t* items, uint32_t capacity) { return b->plugframe_layouts(items, capacity); }))
		return "the layouts changed";
	const auto buses = [](PfImage* image) {
		std::array<uint32_t, cLayoutCapacity> outputs{};
		auto inputs = Listed([image, &outputs](uint32_t* items, uint32_t capacity) {
			return image->plugframe_buses(items, outputs.data(), capacity);
		});
		inputs.insert(inputs.end(), outputs.begin(), outputs.end());
		return inputs;
	};
	if (buses(a) != buses(b))
		return "the buses changed";
	for (const bool input : { true, false })
	{
		const auto aux = [input](PfImage* image) {
			return Listed([image, input](uint32_t* items, uint32_t capacity) {
				return image->plugframe_aux_buses(input, items, capacity);
			});
		};
		const std::vector<uint32_t> layouts = aux(a);
		if (layouts != aux(b))
			return "the auxiliary buses changed";
		for (uint32_t index = 0; index + 1 < layouts.size(); ++index)
		{
			const auto name = [input, index](PfImage* image) {
				return Written([image, input, index](char* text, size_t capacity) {
					return image->plugframe_aux_name(input, index, text, capacity);
				});
			};
			if (name(a) != name(b))
				return "an auxiliary bus's name changed";
		}
	}
	const uint32_t outputs = a->plugframe_midi_outputs();
	if (outputs != b->plugframe_midi_outputs())
		return "the MIDI outputs changed";
	for (uint32_t index = 0; index < outputs; ++index)
	{
		const auto name = [index](PfImage* image) {
			return Written([image, index](char* text, size_t capacity) {
				return image->plugframe_midi_output_name(index, text, capacity);
			});
		};
		if (name(a) != name(b))
			return "a MIDI output's name changed";
	}
	const uint32_t meters = a->plugframe_meter_count();
	if (meters != b->plugframe_meter_count())
		return "the meters changed";
	for (uint32_t index = 0; index < meters; ++index)
	{
		PfMeter shownA{}, shownB{};
		const auto nameA = Written([a, index, &shownA](char* text, size_t capacity) {
			return a->plugframe_meter(index, &shownA, text, capacity);
		});
		const auto nameB = Written([b, index, &shownB](char* text, size_t capacity) {
			return b->plugframe_meter(index, &shownB, text, capacity);
		});
		if (shownA.kind != shownB.kind || shownA.orientation != shownB.orientation ||
		    shownA.ballistics != shownB.ballistics || nameA != nameB)
			return "the meters changed";
	}
	return nullptr;
}

/// How the parameters of y differ from x's: why the host cannot take them, or null, with names set where only what it
/// shows of them changed.
const char* ParameterChange(PfImage* a, PfPlugin* x, PfImage* b, PfPlugin* y, bool& names)
{
	const uint32_t count = a->plugframe_parameter_count(x);
	if (count != b->plugframe_parameter_count(y))
		return "the number of parameters changed";
	const auto label = [](PfImage* image, PfPlugin* plugin, uint32_t index, uint32_t kind) {
		return Written([image, plugin, index, kind](char* text, size_t capacity) {
			return image->plugframe_parameter_label(plugin, index, kind, text, capacity);
		});
	};
	for (uint32_t index = 0; index < count; ++index)
	{
		const PfParameterInfo p = a->plugframe_parameter_info(x, index);
		const PfParameterInfo q = b->plugframe_parameter_info(y, index);
		if (p.id != q.id || p.steps != q.steps || p.min != q.min || p.max != q.max ||
		    p.default_value != q.default_value || p.automatable != q.automatable || p.toggle != q.toggle ||
		    p.au_display != q.au_display || p.surface_steps != q.surface_steps || p.in_presets != q.in_presets ||
		    p.choices != q.choices || p.flags != q.flags || p.ring != q.ring || p.unit != q.unit ||
		    label(a, x, index, PF_LABEL_ID) != label(b, y, index, PF_LABEL_ID))
			return "a parameter's id, range, steps, default, flags, ring or unit changed";
		const uint32_t group = a->plugframe_parameter_group(x, index);
		if (group != b->plugframe_parameter_group(y, index))
			return "a parameter's group changed";
		for (const uint32_t kind : { PF_LABEL_NAME, PF_LABEL_UNIT, PF_LABEL_SHORT_NAME })
			names = names || label(a, x, index, kind) != label(b, y, index, kind);
		const auto groupName = [group](PfImage* image, PfPlugin* plugin) {
			return Written([image, plugin, group](char* text, size_t capacity) {
				return image->plugframe_group_name(plugin, group, text, capacity);
			});
		};
		names = names || (group != 0 && groupName(a, x) != groupName(b, y));
		// A choice's text, which an AU host lists as the parameter's values.
		for (uint32_t choice = 0; choice < p.choices && !names; ++choice)
		{
			const double value = p.min + choice;
			const auto text = [index, value](PfImage* image, PfPlugin* plugin) {
				return Written([image, plugin, index, value](char* buffer, size_t capacity) {
					return image->plugframe_parameter_text(plugin, index, value, buffer, capacity);
				});
			};
			names = text(a, x) != text(b, y);
		}
	}
	return nullptr;
}

// The edits the instances report through: the host's, seeing the gestures they begin and end, so that a swap can end
// those its old editor left open. Each on the main thread, as PfEdits has it. None reaches the host once the glue freed
// the handle, which a swap under way then keeps until it ends.

PfEdits HostEdits(PF_Handle* handle)
{
	const std::lock_guard<std::mutex> told(handle->told);
	return handle->said.edits;
}

void EditBegin(void* context, uint32_t index)
{
	auto* handle = static_cast<PF_Handle*>(context);
	if (std::find(handle->gestures.begin(), handle->gestures.end(), index) == handle->gestures.end())
		handle->gestures.push_back(index);
	const PfEdits host = HostEdits(handle);
	if (host.begin)
		host.begin(host.context, index);
}

void EditPerform(void* context, uint32_t index, double normalized)
{
	const PfEdits host = HostEdits(static_cast<PF_Handle*>(context));
	if (host.perform)
		host.perform(host.context, index, normalized);
}

void EditEnd(void* context, uint32_t index)
{
	auto* handle = static_cast<PF_Handle*>(context);
	std::erase(handle->gestures, index);
	const PfEdits host = HostEdits(handle);
	if (host.end)
		host.end(host.context, index);
}

void EditRequestAnalysis(void* context)
{
	const PfEdits host = HostEdits(static_cast<PF_Handle*>(context));
	if (host.request_analysis)
		host.request_analysis(host.context);
}

bool EditRequestTransport(void* context, bool start)
{
	const PfEdits host = HostEdits(static_cast<PF_Handle*>(context));
	return host.request_transport && host.request_transport(host.context, start);
}

void EditRequestRender(void* context)
{
	const PfEdits host = HostEdits(static_cast<PF_Handle*>(context));
	if (host.request_render)
		host.request_render(host.context);
}

/// The edits the handle's instances are given in place of the host's ones.
PfEdits ForwardedEdits(PF_Handle* handle, const PfEdits& host)
{
	return PfEdits{ handle,
	                EditBegin,
	                EditPerform,
	                EditEnd,
	                host.request_analysis ? EditRequestAnalysis : nullptr,
	                host.request_transport ? EditRequestTransport : nullptr,
	                host.request_render ? EditRequestRender : nullptr };
}

/// On the main thread: tells the host the gestures under way ended, as a swap closed the editor they were in.
void EndGestures(PF_Handle* handle)
{
	std::vector<uint32_t> open;
	open.swap(handle->gestures);
	const PfEdits host = HostEdits(handle);
	if (!host.end)
		return;
	for (const uint32_t index : open)
		host.end(host.context, index);
}

/// What one call of the AU glue's take passes, for the swapped-out instances' edits.
struct PF_AuTake
{
	void* unit;
	void* context;
	bool (*alive)(void* context);
};

/// On the main thread: frees the swapped-out instances no call holds; every one where all, as the glue frees the
/// handle, no call being under way then. A PF_Bound stays, as a guard that read it before the swap may still count
/// itself in and out of it; but where all, when none can. Where the AU glue takes the edits, only its take, or the
/// handle's end, frees them, the take after giving the host the edits they still hold.
///
/// Whether the handle still lives: a listener that hears those edits may dispose of the unit, which frees the handle.
/// The instances are off its list by then, so that its end frees none of them; they are all freed here, and nothing of
/// the handle's is reached.
bool EndRetired(PF_Handle* handle, bool all, const PF_AuTake* take = nullptr)
{
#if defined(__APPLE__)
	if (!all && handle->auTakes && !take)
		return true;
#endif
	const auto end = [](PF_Bound* retired, bool last) {
		retired->image->plugframe_free(retired->inner);
		retired->inner = nullptr;
		if (last)
			delete retired;
	};
	std::vector<PF_Bound*> retiring, kept;
	retiring.swap(handle->retiring);
	bool lives = true;
	for (PF_Bound* retired : retiring)
	{
		// Sequentially consistent, against the guard's count and its look at the handle again.
		if (!all && lives && retired->holders.load(std::memory_order_seq_cst) != 0)
		{
			kept.push_back(retired);
			continue;
		}
#if defined(__APPLE__)
		if (take && lives)
		{
			retired->image->plugframe_au_take_edits(retired->inner, take->unit, take->context, take->alive);
			lives = take->alive(take->context);
		}
#endif
		end(retired, all || !lives);
	}
	if (!lives)
	{
		// The glue frees the handle with no call under way: none holds these any more.
		for (PF_Bound* retired : kept)
			end(retired, true);
		return false;
	}
	// Before those a swap within the listeners added.
	handle->retiring.insert(handle->retiring.begin(), kept.begin(), kept.end());
	return true;
}

/// Whether list has item.
template <typename Item>
bool Holds(const std::vector<Item>& list, Item item)
{
	return std::find(list.begin(), list.end(), item) != list.end();
}

/// Frees a handle no list has any more, with its instances.
void Free(PF_Handle* handle)
{
	EndRetired(handle, true);
	PF_Bound* const bound = handle->bound.load();
	bound->image->plugframe_free(bound->inner);
	delete bound;
	delete handle;
}

/// What the glue told the handle's instance. A copy, as what a new instance is told of it may call back into the
/// forwarder, an edit taking the lock.
PF_Told Said(PF_Handle* handle)
{
	const std::lock_guard<std::mutex> told(handle->told);
	return handle->said;
}

/// Tells inner, on the main thread, what the glue said since before, but for its set-up.
void TellSaid(PF_Handle* handle, PfImage* image, PfPlugin* inner, const PF_Told& said, const PF_Told& before)
{
	if (said.hasEdits && !before.hasEdits)
		image->plugframe_set_edits(inner, ForwardedEdits(handle, said.edits));
	const auto host = [](const PF_Told& told) {
		return std::tie(told.hasHost, told.hostNameNull, told.hostName, told.hostVersionNull, told.hostVersion);
	};
	if (host(said) != host(before))
		image->plugframe_set_host(inner, said.hostNameNull ? nullptr : said.hostName.c_str(),
		                          said.hostVersionNull ? nullptr : said.hostVersion.c_str(), true);
	if (said.language && said.language != before.language)
		image->plugframe_set_host_language(inner, said.language->c_str(), true);
	if (said.projectPath && said.projectPath != before.projectPath)
		image->plugframe_set_project_path(inner, said.projectPath->c_str(), true);
	if (std::tie(said.hasRole, said.role) != std::tie(before.hasRole, before.role))
		image->plugframe_set_role(inner, said.role);
	if (std::tie(said.previews, said.previewsAnalysis) != std::tie(before.previews, before.previewsAnalysis))
		image->plugframe_set_preview(inner, said.previews, said.previewsAnalysis);
	if (said.refusesBypass && !before.refusesBypass)
		image->plugframe_refuse_bypass(inner);
	const auto track = [](const PF_Told& told) {
		return std::tie(told.hasTrack, told.trackNull, told.track, told.instanceName, told.instanceGroup);
	};
	if (track(said) != track(before))
		image->plugframe_set_track(inner, said.trackNull ? nullptr : said.track.c_str(),
		                           said.instanceName ? said.instanceName->c_str() : nullptr, said.instanceGroup, true);
	if (said.connected && !before.connected)
		image->plugframe_host_connected(inner);
}

/// Sets inner up as the glue said since before; whether it is.
bool SetUpAsSaid(PfImage* image, PfPlugin* inner, const PF_Told& said, const PF_Told& before)
{
	if (said.offline != before.offline)
		image->plugframe_set_offline(inner, said.offline);
	const auto setUp = [](const PF_Told& told) {
		return std::tie(told.sampleRate, told.input, told.output, told.key, told.maxFrames, told.channels);
	};
	if (!said.prepared)
	{
		if (before.prepared)
			image->plugframe_stop(inner);
		return true;
	}
	if (before.prepared && setUp(said) == setUp(before))
		return true;
	return said.channels > 0
	           ? image->plugframe_prepare_per_channel(inner, said.sampleRate, said.channels, said.key, said.maxFrames)
	           : image->plugframe_prepare(inner, said.sampleRate, said.input, said.output, said.key, said.maxFrames);
}

/// Swaps the handle's instance for one of image; why not, leaving it as it is, where the new one cannot take its place.
/// The plugin and the host, which it calls, may have the glue free the handle or close an editor within it: it reaches
/// neither after, but for the handle itself, which stays until it returns.
const char* Swap(PF_Handle* handle, PfImage* image)
{
	PF_Bound* const old = handle->bound.load(std::memory_order_acquire);
	PfPlugin* const inner = image->plugframe_new(handle->format.c_str(), handle->kind);
	if (!inner)
		return "the new image made no instance";
	bool names = false;
	if (const char* why = ParameterChange(old->image, old->inner, image, inner, names))
	{
		image->plugframe_free(inner);
		return why;
	}
	const PF_Told said = Said(handle);
	TellSaid(handle, image, inner, said, PF_Told{});
	const PfBytes state = old->image->plugframe_save(old->inner, false);
	const bool restored =
	    state.data && image->plugframe_restore(inner, state.data, state.len, false) == PF_RESTORED_ALL;
	old->image->plugframe_bytes_free(state);
	if (!restored)
	{
		image->plugframe_free(inner);
		return "the new instance did not take the old one's state";
	}
	// The host's mappings of MIDI messages are the instance's, and in no state.
	std::vector<PfMidiMapping> mappings(old->image->plugframe_au_midi_mappings(old->inner, nullptr, 0));
	if (!mappings.empty())
	{
		const uint32_t count = old->image->plugframe_au_midi_mappings(old->inner, mappings.data(),
		                                                              static_cast<uint32_t>(mappings.size()));
		mappings.resize(std::min<size_t>(mappings.size(), count));
		image->plugframe_au_change_midi_mappings(inner, PF_MAPPINGS_REPLACE, mappings.data(), mappings.size());
	}
	const int bypass = handle->bypass.load(std::memory_order_relaxed);
	if (bypass >= 0)
		image->plugframe_set_bypass(inner, bypass != 0);
	if (!SetUpAsSaid(image, inner, said, PF_Told{}))
	{
		image->plugframe_free(inner);
		return "the new instance could not be set up as the old one was";
	}
	if (handle->freed)
	{
		image->plugframe_free(inner);
		return nullptr;
	}

	// From here a call that begins takes the new instance; the old one is freed once the calls that hold it end.
	{
		const std::lock_guard<std::mutex> settingUp(handle->settingUp);
		// The glue may have set the old one up otherwise, off the main thread, as the new one was made. The new one took
		// the old one's set-up just before; should it not take this, it is silent until the glue sets it up again.
		const PF_Told now = Said(handle);
		if (!SetUpAsSaid(image, inner, now, said))
			PF_LOG("plugframe hot reload: the new instance could not be set up as the old one was meanwhile");
		if (now.prepared && old->image->plugframe_latency(old->inner) != image->plugframe_latency(inner))
			handle->latencyChanged.store(true, std::memory_order_relaxed);
		handle->bound.store(new PF_Bound{ image, inner }, std::memory_order_seq_cst);
	}
	// A bypass the glue gave as the new instance was made reached the old one; AAX gives it only as it changes, so the
	// new one is told until it has the last.
	for (int told = bypass, now; (now = handle->bypass.load(std::memory_order_seq_cst)) >= 0 && now != told; told = now)
		image->plugframe_set_bypass(inner, now != 0);
	// So did what else the glue told it, off the main thread: each is noted before the instance is told, so that one
	// not noted yet reaches the new one.
	TellSaid(handle, image, inner, Said(handle), said);

	// The editors and views close on the old instance before it goes, their gestures with them. One that opens meanwhile
	// is the new instance's.
	const auto swappedOut = [image](const PF_EditorHandle* editor) { return editor->image != image; };
	for (;;)
	{
		const auto open = std::find_if(handle->editors.begin(), handle->editors.end(), [&](const PF_EditorHandle* editor) {
			return swappedOut(editor) && editor->inner;
		});
		if (open == handle->editors.end())
			break;
		PF_EditorHandle* const editor = *open;
		editor->image->plugframe_editor_close(std::exchange(editor->inner, nullptr));
	}
	const std::vector<void*> views = handle->views;
	for (void* view : views)
		if (gDetachView && Holds(handle->views, view))
			gDetachView(view);

	// Freed on a later tick, after the views let go of its editor as they will, and gave the host what they ended.
	handle->retiring.push_back(old);
	EndGestures(handle);

	while (!handle->freed)
	{
		const auto closed = std::find_if(handle->editors.begin(), handle->editors.end(), swappedOut);
		if (closed == handle->editors.end())
			break;
		PF_EditorHandle* const editor = *closed;
		editor->image = image;
		PfEditor* const opened = image->plugframe_editor_open(inner, editor->parent, editor->host);
		// The glue may have closed it as it opened.
		if (!Holds(handle->editors, editor))
		{
			image->plugframe_editor_close(opened);
			continue;
		}
		editor->inner = opened;
		const PfSize size = image->plugframe_editor_size(inner);
		if (editor->inner && editor->scale)
			image->plugframe_editor_set_scale(editor->inner, *editor->scale);
		if (editor->inner)
			editor->host.resize(editor->host.context, size);
	}
	for (void* view : views)
		if (gAttachView && Holds(handle->views, view))
			gAttachView(view);
	handle->notices.fetch_or(PF_NOTICE_LATENCY | PF_NOTICE_TAIL | PF_NOTICE_AUX_NAMES | PF_NOTICE_NOISE_FLOOR |
	                             (names ? PF_NOTICE_PARAMETER_NAMES : 0),
	                         std::memory_order_relaxed);
	return nullptr;
}

/// On the main thread, from the glue's timers: frees the instances swapped out that are done, and loads the library
/// again where it changed, swapping every instance.
void CheckReload()
{
	const auto now = std::chrono::steady_clock::now();
	// A look within a look, as an editor that runs the event loop while it opens lets another instance's timer tick,
	// leaves the swaps to the one under way.
	if (gLooking || now - gLastLook < cLookPeriod)
		return;
	gLastLook = now;
	struct Looking
	{
		Looking() { gLooking = true; }
		~Looking() { gLooking = false; }
	} const looking;
	{
		const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
		for (PF_Handle* handle : gHandles)
			EndRetired(handle, false);
	}
	std::error_code error;
	const std::filesystem::path source = Source();
	const auto written = std::filesystem::last_write_time(source, error);
	const uintmax_t size = error ? 0 : std::filesystem::file_size(source, error);
	if (error || (written == gLoadedTime && size == gLoadedSize))
		return;
	if (std::filesystem::file_time_type::clock::now() - written < cSettled)
		return;

	PfImage* image = nullptr;
	PfImage* first = nullptr;
	{
		const std::lock_guard<std::mutex> lock(gImagesLock);
		image = LoadLibraryImage(static_cast<unsigned>(gImages.size()));
		if (!image)
			return;
		gImages.push_back(image);
		first = gImages.front();
	}
	if (const char* why = DescriptionChange(first, image))
	{
		PF_LOG("plugframe hot reload: generation %u is not swapped in, as " PF_S ": build the bundle again",
		       image->generation, why);
		const std::string refusal = std::string(why) + ": build the bundle again";
		const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
		for (PF_Handle* handle : gHandles)
			Tell(handle->bound.load(std::memory_order_acquire)->image, image->generation, refusal.c_str());
		return;
	}
	const auto began = std::chrono::steady_clock::now();
	unsigned swapped = 0;
	std::vector<PF_Handle*> kept;
	{
		const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
		// Looked for anew after each swap, within which the host may free instances and make others, of the old image.
		for (;;)
		{
			const auto next = std::find_if(gHandles.begin(), gHandles.end(), [&](PF_Handle* handle) {
				return handle->bound.load(std::memory_order_acquire)->image != image && !Holds(kept, handle);
			});
			if (next == gHandles.end())
				break;
			PF_Handle* const handle = *next;
			handle->swapping = true;
			const char* const why = Swap(handle, image);
			handle->swapping = false;
			if (handle->freed)
			{
				Free(handle);
			}
			else if (why)
			{
				PF_LOG("plugframe hot reload: an instance keeps the library it has, as " PF_S, why);
				// The library the instance runs, whose editor shows it: instances may run different generations, as
				// one that did not take the old one's set-up kept an older one.
				Tell(handle->bound.load(std::memory_order_acquire)->image, image->generation, why);
				kept.push_back(handle);
			}
			else
			{
				swapped++;
			}
		}
	}
	// New instances come from the new image, unless an instance kept the old one: the host's parameters are its.
	if (kept.empty())
		gCurrent.store(image, std::memory_order_release);
	const auto took =
	    std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - began).count();
	PF_LOG("plugframe hot reload: generation %u: %u instances swapped, %zu kept, in %lld ms", image->generation, swapped,
	       kept.size(), static_cast<long long>(took));
}

} // namespace

PfImage* PF_CurrentImage()
{
	static std::once_flag once;
	std::call_once(once, [] {
		const std::lock_guard<std::mutex> lock(gImagesLock);
		PfImage* image = LoadLibraryImage(0);
		if (image)
			gImages.push_back(image);
		gCurrent.store(image, std::memory_order_release);
	});
	return gCurrent.load(std::memory_order_acquire);
}

PF_Guard::PF_Guard(const PfPlugin* plugin)
{
	PF_Handle* const handle = HandleOf(plugin);
	// Counted in, then the handle looked at again: a swap that came between is seen, and the count taken back, so
	// that a swap that sees no count is past every call that could reach its old instance. Sequentially consistent, as
	// the swap's store and its look at the count are.
	for (;;)
	{
		PF_Bound* const current = handle->bound.load(std::memory_order_seq_cst);
		current->holders.fetch_add(1, std::memory_order_seq_cst);
		if (handle->bound.load(std::memory_order_seq_cst) == current)
		{
			bound = current;
			break;
		}
		current->holders.fetch_sub(1, std::memory_order_release);
	}
	image = bound->image;
	inner = bound->inner;
}

PF_Guard::~PF_Guard()
{
	bound->holders.fetch_sub(1, std::memory_order_release);
}

const PfPlugin* PF_ReloadInner(const PfPlugin* plugin)
{
	if (!plugin)
		return nullptr;
	return HandleOf(plugin)->bound.load(std::memory_order_acquire)->inner;
}

const PfPlugin* PF_ReloadHandleOf(const PfPlugin* inner)
{
	const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
	for (PF_Handle* handle : gHandles)
		if (handle->bound.load(std::memory_order_acquire)->inner == inner)
			return reinterpret_cast<const PfPlugin*>(handle);
	return nullptr;
}

void PF_ReloadAddView(const PfPlugin* plugin, void* view)
{
	const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
	HandleOf(plugin)->views.push_back(view);
}

void PF_ReloadRemoveView(const PfPlugin* plugin, void* view)
{
	const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
	std::erase(HandleOf(plugin)->views, view);
}

#if defined(__APPLE__)
PfCocoaView PF_ReloadImageCocoaView(const PfPlugin* plugin)
{
	return HandleOf(plugin)->bound.load(std::memory_order_acquire)->image->plugframe_au_cocoa_view();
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
	const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
	gHandles.push_back(handle);
	return reinterpret_cast<PfPlugin*>(handle);
}

void plugframe_free(PfPlugin* plugin)
{
	if (!plugin)
		return;
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
		std::erase(gHandles, handle);
		// A view the host lets go after the instance, as one in an autorelease pool, is not to reach it.
		for (void* view : std::exchange(handle->views, {}))
			if (gOrphanView)
				gOrphanView(view);
		if (handle->swapping)
		{
			// Within a swap of it, on the main thread: the swap reaches nothing of the host's from here on, and the look
			// frees it after.
			handle->freed = true;
			const std::lock_guard<std::mutex> told(handle->told);
			handle->said.edits = PfEdits{};
			return;
		}
	}
	Free(handle);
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
	if (!image)
		return nullptr;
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

PfEditor* plugframe_editor_open(const PfPlugin* plugin, void* parent, PfEditorHost host)
{
	PfEditor* inner = nullptr;
	PfImage* image = nullptr;
	{
		const PF_Guard guard(plugin);
		image = guard.image;
		inner = guard.image->plugframe_editor_open(guard.inner, parent, host);
	}
	if (!inner)
		return nullptr;
	PF_Handle* const handle = HandleOf(plugin);
	auto* editor = new PF_EditorHandle{ handle, image, inner, parent, host, std::nullopt };
	const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
	handle->editors.push_back(editor);
	return reinterpret_cast<PfEditor*>(editor);
}

void plugframe_editor_set_scale(PfEditor* editor, double scale)
{
	if (!editor)
		return;
	auto* own = reinterpret_cast<PF_EditorHandle*>(editor);
	own->scale = scale;
	if (own->inner)
		own->image->plugframe_editor_set_scale(own->inner, scale);
}

void plugframe_editor_close(PfEditor* editor)
{
	if (!editor)
		return;
	auto* own = reinterpret_cast<PF_EditorHandle*>(editor);
	{
		const std::lock_guard<std::recursive_mutex> lock(gHandlesLock);
		std::erase(own->handle->editors, own);
	}
	if (own->inner)
		own->image->plugframe_editor_close(own->inner);
	delete own;
}

uint32_t plugframe_take_notices(const PfPlugin* plugin)
{
	CheckReload();
	const uint32_t swapped = HandleOf(plugin)->notices.exchange(0, std::memory_order_relaxed);
	const PF_Guard guard(plugin);
	return guard.image->plugframe_take_notices(guard.inner) | swapped;
}

void plugframe_take_edits(const PfPlugin* plugin)
{
	CheckReload();
	const PF_Guard guard(plugin);
	guard.image->plugframe_take_edits(guard.inner);
}

// Neither call on the main thread is held by a guard, nor is the AU's take of the edits: the host may free the handle
// within it, and the instance, which only this thread frees, is not reached once the plugin or a listener is called.
void plugframe_call_main_thread(const PfPlugin* plugin)
{
	const PF_Bound* const bound = HandleOf(plugin)->bound.load(std::memory_order_acquire);
	bound->image->plugframe_call_main_thread(bound->inner);
}

#if defined(__APPLE__)
void plugframe_au_take_edits(const PfPlugin* plugin, void* unit, void* context, bool (*alive)(void* context))
{
	PF_Handle* const handle = HandleOf(plugin);
	handle->auTakes = true;
	CheckReload();
	// A swap may have had the host dispose of the unit, which frees the handle.
	if (!alive(context))
		return;
	// Without the handles' lock: the host may call the unit back as it takes the edits. The retiring are the main
	// thread's alone.
	const PF_AuTake take{ unit, context, alive };
	if (!EndRetired(handle, false, &take))
		return;
	const PF_Bound* const bound = handle->bound.load(std::memory_order_acquire);
	bound->image->plugframe_au_take_edits(bound->inner, unit, context, alive);
}

void plugframe_au_call_main_thread(const PfPlugin* plugin, void* unit)
{
	const PF_Bound* const bound = HandleOf(plugin)->bound.load(std::memory_order_acquire);
	bound->image->plugframe_au_call_main_thread(bound->inner, unit);
}
#endif

void plugframe_set_bypass(const PfPlugin* plugin, bool bypassed)
{
	// From the glue's audio thread too: noted without a lock.
	// Sequentially consistent, against a swap's look at it after the new instance takes the old one's place.
	HandleOf(plugin)->bypass.store(bypassed ? 1 : 0, std::memory_order_seq_cst);
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_bypass(guard.inner, bypassed);
}

void plugframe_refuse_bypass(const PfPlugin* plugin)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.refusesBypass = true;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_refuse_bypass(guard.inner);
}

void plugframe_set_edits(const PfPlugin* plugin, PfEdits edits)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.hasEdits = true;
		handle->said.edits = edits;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_edits(guard.inner, ForwardedEdits(handle, edits));
}

void plugframe_host_connected(const PfPlugin* plugin)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.connected = true;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_host_connected(guard.inner);
}

void plugframe_set_offline(const PfPlugin* plugin, bool offline)
{
	PF_Handle* const handle = HandleOf(plugin);
	const std::lock_guard<std::mutex> settingUp(handle->settingUp);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.offline = offline;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_offline(guard.inner, offline);
}

bool plugframe_switch_offline(const PfPlugin* plugin, bool offline)
{
	PF_Handle* const handle = HandleOf(plugin);
	const PF_Guard guard(plugin);
	const bool switched = guard.image->plugframe_switch_offline(guard.inner, offline);
	if (switched)
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.offline = offline;
	}
	return switched;
}

void plugframe_set_track(const PfPlugin* plugin, const char* name, const char* instance_name, uint64_t instance_group,
                         bool on_main_thread)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.hasTrack = true;
		handle->said.trackNull = !name;
		handle->said.track = name ? name : "";
		handle->said.instanceName = instance_name ? std::optional<std::string>(instance_name) : std::nullopt;
		handle->said.instanceGroup = instance_group;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_track(guard.inner, name, instance_name, instance_group, on_main_thread);
}

void plugframe_set_host(const PfPlugin* plugin, const char* name, const char* version, bool on_main_thread)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.hasHost = true;
		handle->said.hostNameNull = !name;
		handle->said.hostName = name ? name : "";
		handle->said.hostVersionNull = !version;
		handle->said.hostVersion = version ? version : "";
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_host(guard.inner, name, version, on_main_thread);
}

void plugframe_set_host_language(const PfPlugin* plugin, const char* language, bool on_main_thread)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.language = language ? language : "";
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_host_language(guard.inner, language, on_main_thread);
}

void plugframe_set_project_path(const PfPlugin* plugin, const char* path, bool on_main_thread)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.projectPath = path ? path : "";
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_project_path(guard.inner, path, on_main_thread);
}

void plugframe_set_role(const PfPlugin* plugin, uint32_t role)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.hasRole = true;
		handle->said.role = role;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_role(guard.inner, role);
}

void plugframe_set_preview(const PfPlugin* plugin, bool previewing, bool analysis)
{
	PF_Handle* const handle = HandleOf(plugin);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.previews = previewing;
		handle->said.previewsAnalysis = analysis;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_set_preview(guard.inner, previewing, analysis);
}

bool plugframe_prepare(const PfPlugin* plugin, double sample_rate, uint32_t input, uint32_t output, uint32_t key,
                       uint32_t max_frames)
{
	PF_Handle* const handle = HandleOf(plugin);
	const std::lock_guard<std::mutex> settingUp(handle->settingUp);
	const PF_Guard guard(plugin);
	const bool prepared = guard.image->plugframe_prepare(guard.inner, sample_rate, input, output, key, max_frames);
	const std::lock_guard<std::mutex> told(handle->told);
	handle->said.prepared = prepared;
	if (prepared)
	{
		handle->said.sampleRate = sample_rate;
		handle->said.input = input;
		handle->said.output = output;
		handle->said.key = key;
		handle->said.maxFrames = max_frames;
		handle->said.channels = 0;
		// Prepared again, the instance tells the latency it has.
		handle->latencyChanged.store(false, std::memory_order_relaxed);
	}
	return prepared;
}

bool plugframe_prepare_per_channel(const PfPlugin* plugin, double sample_rate, uint32_t channels, uint32_t key,
                                   uint32_t max_frames)
{
	PF_Handle* const handle = HandleOf(plugin);
	const std::lock_guard<std::mutex> settingUp(handle->settingUp);
	const PF_Guard guard(plugin);
	const bool prepared =
	    guard.image->plugframe_prepare_per_channel(guard.inner, sample_rate, channels, key, max_frames);
	const std::lock_guard<std::mutex> told(handle->told);
	handle->said.prepared = prepared;
	if (prepared)
	{
		handle->said.sampleRate = sample_rate;
		handle->said.key = key;
		handle->said.maxFrames = max_frames;
		handle->said.channels = channels;
		// Prepared again, the instance tells the latency it has.
		handle->latencyChanged.store(false, std::memory_order_relaxed);
	}
	return prepared;
}

void plugframe_stop(const PfPlugin* plugin)
{
	PF_Handle* const handle = HandleOf(plugin);
	const std::lock_guard<std::mutex> settingUp(handle->settingUp);
	{
		const std::lock_guard<std::mutex> told(handle->told);
		handle->said.prepared = false;
	}
	const PF_Guard guard(plugin);
	guard.image->plugframe_stop(guard.inner);
}

// A new instance takes the latency it is set up with as the one the host was told, which a swap did not tell it: the
// first check after a swap that changed it says so, for the glue to tell the host.

bool plugframe_update_latency(const PfPlugin* plugin)
{
	const bool swapped = HandleOf(plugin)->latencyChanged.exchange(false, std::memory_order_relaxed);
	const PF_Guard guard(plugin);
	return guard.image->plugframe_update_latency(guard.inner) || swapped;
}

bool plugframe_restart_for_latency(const PfPlugin* plugin)
{
	const bool swapped = HandleOf(plugin)->latencyChanged.exchange(false, std::memory_order_relaxed);
	const PF_Guard guard(plugin);
	return guard.image->plugframe_restart_for_latency(guard.inner) || swapped;
}

} // extern "C"
