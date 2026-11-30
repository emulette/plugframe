//! The app: the plugin's editor in a window of its own, without a host. It reads and changes the plugin's parameters
//! as an instance of its own, and lists the files dropped on the window; it runs until the window closes.

use std::process::ExitCode;
use std::sync::Arc;

use plugframe::{Parameters, Plugin, logging};
use plugframe_example_window::{SIZE, Windowed, editor};
use plugframe_ui::Standalone;

fn main() -> ExitCode {
    logging::start(
        Windowed::NAME,
        Windowed::VERSION,
        env!("CARGO_CRATE_NAME"),
        "App",
    );
    let window = Standalone::new(Windowed::NAME)
        .with_min_size(SIZE)
        .with_parameters(Arc::new(Parameters::new(Windowed::PARAMETERS)));
    match editor().run(window) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            log::error!("{error}");
            ExitCode::FAILURE
        }
    }
}
