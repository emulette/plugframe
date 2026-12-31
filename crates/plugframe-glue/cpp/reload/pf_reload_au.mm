// The reload forwarder's AU editor view: a factory in the AU bundle, where a host looks for it, whose view holds the
// view the bound image makes, and puts the new image's in its place as the instance is swapped.

#import <AppKit/AppKit.h>
#import <AudioToolbox/AudioToolbox.h>
#import <AudioUnit/AUCocoaUIView.h>

#include "pf_reload.h"

#ifndef PF_RELOAD_SUFFIX
#error "PF_RELOAD_SUFFIX makes the classes' names the bundle's own"
#endif

#define PF_JOIN2(a, b) a##b
#define PF_JOIN(a, b) PF_JOIN2(a, b)
#define PF_FACTORY PF_JOIN(PFReloadViewFactory_, PF_RELOAD_SUFFIX)
#define PF_CONTAINER PF_JOIN(PFReloadView_, PF_RELOAD_SUFFIX)

@interface PF_CONTAINER : NSView
{
@public
	/// Null once the instance is freed.
	const PfPlugin* handle;
	AudioUnit unit;
	NSSize asked;
	NSView* child;
}
- (void)attach;
- (void)detach;
@end

@implementation PF_CONTAINER

- (BOOL)isFlipped
{
	return YES;
}

- (void)attach
{
	const PfCocoaView view = PF_ReloadImageCocoaView(handle);
	if (!view.bundle || !view.class_name)
		return;
	CFRelease(view.bundle);
	NSString* name = (__bridge_transfer NSString*)view.class_name;
	Class factoryClass = NSClassFromString(name);
	id<AUCocoaUIBase> factory = [[factoryClass alloc] init];
	NSView* made = [factory uiViewForAudioUnit:unit withSize:asked];
	if (!made)
		return;
	child = made;
	[self setFrameSize:child.frame.size];
	[child setFrameOrigin:NSZeroPoint];
	[self addSubview:child];
	child.postsFrameChangedNotifications = YES;
	[[NSNotificationCenter defaultCenter] addObserver:self
	                                         selector:@selector(childResized:)
	                                             name:NSViewFrameDidChangeNotification
	                                           object:child];
}

- (void)detach
{
	if (!child)
		return;
	[[NSNotificationCenter defaultCenter] removeObserver:self name:NSViewFrameDidChangeNotification object:child];
	NSWindow* window = self.window;
	if (window && [window.firstResponder isKindOfClass:[NSView class]] &&
	    [(NSView*)window.firstResponder isDescendantOf:child])
		[window makeFirstResponder:nil];
	[child removeFromSuperview];
	child = nil;
}

- (void)childResized:(NSNotification*)notification
{
	if (child)
		[self setFrameSize:child.frame.size];
}

- (void)dealloc
{
	[self detach];
	if (handle)
		PF_ReloadRemoveView(handle, (__bridge void*)self);
}

@end

@interface PF_FACTORY : NSObject <AUCocoaUIBase>
@end

@implementation PF_FACTORY

- (unsigned)interfaceVersion
{
	return 0;
}

- (NSView*)uiViewForAudioUnit:(AudioUnit)unit withSize:(NSSize)size
{
	// The glue gives the Rust view the bound instance; the handle is the one bound to it.
	const PfPlugin* inner = nullptr;
	UInt32 length = sizeof(inner);
	if (AudioUnitGetProperty(unit, PLUGFRAME_AU_PROPERTY_PLUGIN, kAudioUnitScope_Global, 0, &inner, &length) != noErr ||
	    !inner)
		return nil;
	const PfPlugin* handle = PF_ReloadHandleOf(inner);
	if (!handle)
		return nil;
	PF_CONTAINER* container = [[PF_CONTAINER alloc] initWithFrame:NSMakeRect(0, 0, size.width, size.height)];
	container->handle = handle;
	container->unit = unit;
	container->asked = size;
	[container attach];
	if (!container->child)
		return nil;
	PF_ReloadAddView(handle, (__bridge void*)container);
	return container;
}

@end

// Each held for its call, within which the host may let it go.

static void Detach(void* view)
{
	NS_VALID_UNTIL_END_OF_SCOPE PF_CONTAINER* const container = (__bridge PF_CONTAINER*)view;
	[container detach];
}

static void Attach(void* view)
{
	NS_VALID_UNTIL_END_OF_SCOPE PF_CONTAINER* const container = (__bridge PF_CONTAINER*)view;
	[container attach];
}

static void Orphan(void* view)
{
	((__bridge PF_CONTAINER*)view)->handle = nullptr;
}

__attribute__((constructor)) static void PF_RegisterViewHooks()
{
	gDetachView = &Detach;
	gAttachView = &Attach;
	gOrphanView = &Orphan;
}

extern "C" PfCocoaView plugframe_au_cocoa_view()
{
	NSBundle* bundle = [NSBundle bundleForClass:[PF_FACTORY class]];
	return PfCocoaView{ (void*)CFBridgingRetain(bundle.bundleURL),
	                    (void*)CFBridgingRetain(NSStringFromClass([PF_FACTORY class])) };
}
