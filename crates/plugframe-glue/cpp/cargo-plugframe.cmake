message(STATUS "Built by cargo-plugframe ${PF_CARGO_PLUGFRAME_VERSION}")
# How to install the cargo-plugframe that builds this glue.
set(PF_INSTALL_CARGO_PLUGFRAME [[cargo install cargo-plugframe --version "~0.4" --locked]])

# Stops the build unless each variable named is set: values the cargo-plugframe matching this glue always passes and an
# older one does not, for which no default stands in without building a wrong bundle. Each is kept for this configure
# and taken out of the cache, so that each configure asks the cargo-plugframe running then.
macro(pf_require_from_cargo_plugframe)
	foreach(pf_required ${ARGN})
		if("${${pf_required}}" STREQUAL "")
			# CMake wraps the text but for an indented line, which keeps the command whole to paste.
			message(FATAL_ERROR
				"${pf_required} must be set, which the cargo-plugframe running is too old to do: install the one "
				"matching this plugframe-glue:\n  ${PF_INSTALL_CARGO_PLUGFRAME}\n")
		endif()
		set(${pf_required} "${${pf_required}}")
		unset(${pf_required} CACHE)
	endforeach()
endmacro()
