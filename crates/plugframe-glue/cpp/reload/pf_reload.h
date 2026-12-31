// What the hot reload forwarder's parts share: the forwarding guard, the current image, and the AU view's hooks.

#pragma once

#include "plugframe.h"
#if defined(__APPLE__)
#include "plugframe_au.h"
#endif

struct PfImage;
struct PF_Bound;

/// Holds the instance a handle is bound to for one call: a swap frees the old instance only once no guard holds it.
struct PF_Guard
{
	explicit PF_Guard(const PfPlugin* plugin);
	~PF_Guard();
	PF_Guard(const PF_Guard&) = delete;
	PF_Guard& operator=(const PF_Guard&) = delete;

	PF_Bound* bound;
	PfImage* image;
	PfPlugin* inner;
};

/// The image new instances come from, loaded on first use; null when the library could not be loaded.
PfImage* PF_CurrentImage();

/// On the main thread: the instance a handle is bound to now.
const PfPlugin* PF_ReloadInner(const PfPlugin* plugin);
/// On the main thread: the handle bound to an instance, for a view the instance's image made; null for none.
const PfPlugin* PF_ReloadHandleOf(const PfPlugin* inner);
/// Keeps a view of the handle's editor, which a swap detaches before and attaches after.
void PF_ReloadAddView(const PfPlugin* plugin, void* view);
void PF_ReloadRemoveView(const PfPlugin* plugin, void* view);
#if defined(__APPLE__)
/// The view factory of the image the handle is bound to.
PfCocoaView PF_ReloadImageCocoaView(const PfPlugin* plugin);
#endif

/// Set by the AU view: closes and opens again a view's editor around a swap.
extern void (*gDetachView)(void* view);
extern void (*gAttachView)(void* view);
/// Set by the AU view: has a view reach its handle no more, which is about to go.
extern void (*gOrphanView)(void* view);
