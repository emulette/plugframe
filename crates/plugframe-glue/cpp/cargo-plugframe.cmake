# The cargo-plugframe that builds this glue passes its version: an older one passes none, and may pass values this glue
# reads otherwise, or lack ones it needs. The build stops, saying what to install, before it builds a wrong bundle.
# The least cargo-plugframe of this minor version; a patch release leaves it as it is.
set(PF_LEAST_CARGO_PLUGFRAME 0.2.0)
set(PF_INSTALL_CARGO_PLUGFRAME "cargo install cargo-plugframe --version ~0.2 --locked")
if(NOT PF_CARGO_PLUGFRAME_VERSION)
	message(FATAL_ERROR
		"this plugframe-glue needs a cargo-plugframe that tells its build its version, which the one running is too "
		"old to do: install a newer one with `${PF_INSTALL_CARGO_PLUGFRAME}`")
endif()
if(PF_CARGO_PLUGFRAME_VERSION VERSION_LESS PF_LEAST_CARGO_PLUGFRAME)
	message(FATAL_ERROR
		"this plugframe-glue is built by cargo-plugframe ${PF_LEAST_CARGO_PLUGFRAME} or later, not "
		"${PF_CARGO_PLUGFRAME_VERSION}: install a newer one with `${PF_INSTALL_CARGO_PLUGFRAME}`")
endif()
# Out of the cache, so that each configure asks the cargo-plugframe running then.
unset(PF_CARGO_PLUGFRAME_VERSION CACHE)
