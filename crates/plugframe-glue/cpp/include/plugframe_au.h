// What only the AU glue takes from the Rust side, beside plugframe.h: the editor's view for AU v2 hosts.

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

}

// The Rust side asserts the same layout, so that a field changed on one side only stops the build.
static_assert(sizeof(PfCocoaView) == 16 && offsetof(PfCocoaView, class_name) == 8,
              "PfCocoaView as the Rust side lays it out");
