# The cargo-plugframe that builds this glue passes its version: an older one passes none, and may pass values this glue
# reads otherwise, or lack ones it needs. The build stops, saying what to install, before it builds a wrong bundle.
# The least cargo-plugframe whose version this glue takes. One at or past it may still be older than the glue, so the
# values the glue needs are each required too (pf_require_from_cargo_plugframe).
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

# Stops the build unless each variable named is set: values the cargo-plugframe matching this glue always passes and an
# older one does not, for which no default stands in without building a wrong bundle. Each is kept for this configure
# and taken out of the cache, as the version is.
macro(pf_require_from_cargo_plugframe)
	foreach(pf_required ${ARGN})
		if("${${pf_required}}" STREQUAL "")
			message(FATAL_ERROR
				"${pf_required} must be set, which the cargo-plugframe running is too old to do: install the one "
				"matching this plugframe-glue with `${PF_INSTALL_CARGO_PLUGFRAME}`")
		endif()
		set(${pf_required} "${${pf_required}}")
		unset(${pf_required} CACHE)
	endforeach()
endmacro()
