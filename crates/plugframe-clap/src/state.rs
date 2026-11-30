//! The state the host keeps: plugframe's, the parameters and the plugin's own. A host that says what it keeps a state
//! for, through the state-context extension, has a preset saved as one; any other state is the project's. A state
//! loaded asks the host to read the parameters' values again. The next activation takes the latency they give: a state
//! loaded while the plugin is active that gives another latency asks the host to restart it.

use std::io::{Read, Write};
use std::sync::atomic::Ordering;

use clack_extensions::params::ParamRescanFlags;
use clack_extensions::state::PluginStateImpl;
use clack_extensions::state_context::{PluginStateContextImpl, StateContextType};
use clack_plugin::plugin::PluginError;
use clack_plugin::stream::{InputStream, OutputStream};
use plugframe::StateKind;

use crate::ClapPlugin;
use crate::plugin::MainThread;

fn kind(context: StateContextType) -> StateKind {
    match context {
        StateContextType::ForPreset => StateKind::Preset,
        _ => StateKind::Project,
    }
}

impl<P: ClapPlugin> MainThread<'_, P> {
    fn save_as(&self, output: &mut OutputStream, kind: StateKind) -> Result<(), PluginError> {
        output.write_all(&self.shared.instance.save(kind))?;
        Ok(())
    }

    fn load_as(&self, input: &mut InputStream, kind: StateKind) -> Result<(), PluginError> {
        let mut bytes = Vec::new();
        input.read_to_end(&mut bytes)?;
        self.shared
            .instance
            .restore(&bytes, kind)
            .map_err(|error| PluginError::Error(error))?;
        if let Some(params) = &self.params {
            params.rescan(&self.host, ParamRescanFlags::VALUES);
        }
        if self.shared.active.load(Ordering::Acquire) && self.shared.instance.latency_changes() {
            self.host.request_restart();
        }
        Ok(())
    }
}

impl<P: ClapPlugin> PluginStateImpl for MainThread<'_, P> {
    fn save(&self, output: &mut OutputStream) -> Result<(), PluginError> {
        self.save_as(output, StateKind::Project)
    }

    fn load(&self, input: &mut InputStream) -> Result<(), PluginError> {
        self.load_as(input, StateKind::Project)
    }
}

impl<P: ClapPlugin> PluginStateContextImpl for MainThread<'_, P> {
    fn save(
        &self,
        output: &mut OutputStream,
        context_type: StateContextType,
    ) -> Result<(), PluginError> {
        self.save_as(output, kind(context_type))
    }

    fn load(
        &self,
        input: &mut InputStream,
        context_type: StateContextType,
    ) -> Result<(), PluginError> {
        self.load_as(input, kind(context_type))
    }
}
