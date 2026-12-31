# AccessKit's macOS adapter

The modules beside this file are [AccessKit](https://github.com/AccessKit/accesskit)'s macOS adapter, `accesskit_macos`
0.27.3 (the tag `accesskit_macos-v0.27.3`), copied into plugframe-ui and changed. AccessKit is Copyright 2022 The
AccessKit Authors, under the Apache License, Version 2.0 (`LICENSE-APACHE`) or the MIT license (`LICENSE-MIT`), at your
option; `node.rs` derives in part from Chromium's accessibility abstraction, under the BSD-style license in
`LICENSE.chromium`. The changes are under the same terms.

The changes:

- The adapter registers its Objective-C classes under a name and a random suffix (`class.rs`, new) in place of fixed
  names, so that a second image that holds this code, as a plug-in's VST3 and AU loaded in one host, registers classes
  of its own rather than panicking. `PlatformNode` and the associated object are declared with `class::stateful_class!`
  in place of objc2's `declare_class!`, whose names are fixed, their methods registered through functions that catch a
  panic.
- `view_adapter.rs` replaces `subclass.rs`: it adds the view's accessibility methods to the view's own class, which
  baseview makes for each view and disposes of with it, in place of giving the view a subclass kept for each class.
- `patch.rs`, the window class patch, is left out, as are the public items plugframe-ui does not use; the rest is
  crate-private, the adapter takes the view and the main thread marker in place of a raw pointer, and maps and sets are
  the standard library's in place of hashbrown's.
- Each `unsafe` block says why it is sound, and nested `if`s are collapsed, as plugframe's lints ask.
- A question the host asks while the view is in no window is answered with nothing in place of a panic.
- A range of text whose end is past the largest number is answered with nothing in place of an overflow.
