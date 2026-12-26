// What only the AU glue takes from the Rust side, beside plugframe.h: the editor's view for AU v2 hosts, and the
// plugin's edits outside it.

#pragma once

#include <cstddef>
#include <cstdint>

extern "C" {

/// The AU glue's private property that gives a unit's instance: a PfPlugin pointer, in the global scope.
const uint32_t PLUGFRAME_AU_PROPERTY_PLUGIN = 64000;

/// Where an AU v2 host finds the editor's view factory: the bundle (a CFURLRef) and the class name (a CFStringRef),
/// each owned by the caller; both null when they could not be made.
struct PfCocoaView {
	void* bundle;
	void* class_name;
};

PfCocoaView plugframe_au_cocoa_view();

struct PfPlugin;
/// On the main thread: tells the unit's host the edits the plugin made through its ParameterEdits since the last call,
/// as the editor's are, with or without a view open: the unit takes each as a host's, its listeners hearing of it and
/// of each gesture's begin and end. plugin is the live instance of unit as the call begins; a listener may dispose of
/// the unit, so each edit is told only while alive, called with context, says the unit lives.
void plugframe_au_take_edits(const PfPlugin* plugin, void* unit, void* context, bool (*alive)(void* context));
/// On the main thread, after the notices and the edits: calls the plugin's on_main_thread where it asked for that since
/// the last call, its context's edits reaching the unit's host as plugframe_au_take_edits tells the plugin's others.
/// The plugin may have the host dispose of the unit within it, as a modal dialog does.
void plugframe_au_call_main_thread(const PfPlugin* plugin, void* unit);
/// On any thread, as the unit's destructor starts: the contexts the plugin kept from those calls reach the unit no
/// more.
void plugframe_au_unit_gone(const PfPlugin* plugin);
/// On the main thread: whether a gesture of the plugin's edits, its editor's or one outside it, is open, begun and told
/// the unit's host but not ended.
bool plugframe_au_gesture_open(const PfPlugin* plugin);

}

// The Rust side asserts the same layout, so that a field changed on one side only stops the build.
static_assert(sizeof(PfCocoaView) == 16 && offsetof(PfCocoaView, class_name) == 8,
              "PfCocoaView as the Rust side lays it out");
