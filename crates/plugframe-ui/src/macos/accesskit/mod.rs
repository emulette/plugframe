// Copyright 2022 The AccessKit Authors. All rights reserved.
// Licensed under the Apache License, Version 2.0 (found in
// the LICENSE-APACHE file) or the MIT license (found in
// the LICENSE-MIT file), at your option.

//! AccessKit's macOS adapter, `accesskit_macos` 0.27.3, copied so that each image that holds it registers its
//! Objective-C classes under names of its own (`class`): AccessKit registers them under fixed names, and the second
//! plugframe plug-in image loaded in one process, as a plug-in's VST3 and AU in one host, would fail to and panic. The
//! README beside this file says what else differs.

mod adapter;
mod class;
mod context;
mod event;
mod filters;
mod node;
mod util;
mod view_adapter;

pub(crate) use view_adapter::ViewAdapter;
