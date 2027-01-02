# A plugframe plugin's AU v2 bundle: the C++ glue built with Apple's AudioUnitSDK and linked with the plugin's Rust
# static library. `cargo plugframe au` builds it, passing the plugin's names, codes and version, its kind and the unit's,
# its library, and where to put the bundle.
cmake_minimum_required(VERSION 3.19)
include(${CMAKE_CURRENT_SOURCE_DIR}/../cargo-plugframe.cmake)
foreach(variable PF_NAME PF_VENDOR PF_DESCRIPTION PF_BUNDLE_ID PF_VERSION PF_SUBTYPE PF_MANUFACTURER PF_RUST_LIBRARY
                 PF_BUNDLE_DIRECTORY)
	if("${${variable}}" STREQUAL "")
		message(FATAL_ERROR "${variable} must be set")
	endif()
endforeach()
project(PlugframeAU VERSION ${PF_VERSION} LANGUAGES CXX)

# PF_KIND, the kind of plugin the manifest says the bundle is, which cargo-plugframe passes for every kind. Each kind is
# its own AU type, which hosts list under the tag.
pf_require_from_cargo_plugframe(PF_KIND)
if(PF_KIND STREQUAL "effect")
	set(PF_KIND_NUMBER 0)
	set(PF_AU_TYPE aufx)
	set(PF_AU_TAG Effects)
elseif(PF_KIND STREQUAL "midi-controlled-effect")
	set(PF_KIND_NUMBER 1)
	set(PF_AU_TYPE aumf)
	set(PF_AU_TAG Effects)
elseif(PF_KIND STREQUAL "instrument")
	set(PF_KIND_NUMBER 2)
	set(PF_AU_TYPE aumu)
	set(PF_AU_TAG Synthesizer)
elseif(PF_KIND STREQUAL "midi-effect")
	set(PF_KIND_NUMBER 3)
	set(PF_AU_TYPE aumi)
	set(PF_AU_TAG MIDI)
else()
	message(FATAL_ERROR "PF_KIND is effect, midi-controlled-effect, instrument or midi-effect, not ${PF_KIND}")
endif()
# PF_AU_KIND, the kind of unit the manifest gives in place of the plugin's kind, empty or unset for the plugin's own.
set(PF_UNIT_KIND_NUMBER ${PF_KIND_NUMBER})
if(PF_AU_KIND STREQUAL "effect" AND PF_KIND STREQUAL "midi-controlled-effect")
	set(PF_UNIT_KIND_NUMBER 0)
	set(PF_AU_TYPE aufx)
elseif(PF_AU_KIND STREQUAL "generator" AND PF_KIND STREQUAL "instrument")
	set(PF_UNIT_KIND_NUMBER 4)
	set(PF_AU_TYPE augn)
	set(PF_AU_TAG Generator)
elseif(NOT "${PF_AU_KIND}" STREQUAL "")
	message(FATAL_ERROR
		"PF_AU_KIND is effect for a midi-controlled-effect, generator for an instrument, or empty, not "
		"${PF_AU_KIND} for ${PF_KIND}")
endif()

set(PF_GLUE_DIR ${CMAKE_CURRENT_SOURCE_DIR}/..)
set(AU_SDK_DIR ${PF_GLUE_DIR}/AudioUnitSDK)

# The version the AU registry reads: major, minor and patch in bytes 2, 1 and 0.
math(EXPR PF_AU_VERSION
	"(${PROJECT_VERSION_MAJOR} << 16) | (${PROJECT_VERSION_MINOR} << 8) | ${PROJECT_VERSION_PATCH}")
# The names go into the Info.plist as XML text, their markup characters as entities.
foreach(variable PF_NAME PF_VENDOR PF_DESCRIPTION PF_BUNDLE_ID PF_COPYRIGHT PF_ICON)
	string(REPLACE "&" "&amp;" ${variable}_XML "${${variable}}")
	string(REPLACE "<" "&lt;" ${variable}_XML "${${variable}_XML}")
	string(REPLACE ">" "&gt;" ${variable}_XML "${${variable}_XML}")
endforeach()
# PF_COPYRIGHT, the copyright the bundle shows, only when the manifest gives one.
if(PF_COPYRIGHT)
	set(PF_COPYRIGHT_ENTRY "<key>NSHumanReadableCopyright</key>\n\t<string>${PF_COPYRIGHT_XML}</string>")
endif()
# PF_ICON, the name of the icon file cargo plugframe copies into the bundle's resources, only when the manifest gives
# one.
if(PF_ICON)
	set(PF_ICON_ENTRY "<key>CFBundleIconFile</key>\n\t<string>${PF_ICON_XML}</string>")
endif()
configure_file(Info.plist.in Info.plist @ONLY)
# PF_AU_REPLACED_C, the older plugins whose place the unit takes as the elements of a C array of
# AudioUnitOtherPluginDesc, and PF_AU_REPLACED_PARAMETERS_C, their parameters as those of one of PF_ReplacedParameter,
# may each be empty, or unset by a cargo-plugframe that does not pass them.
configure_file(PF_AU_Config.h.in PF_AU_Config.h @ONLY)

file(GLOB AU_SDK_SOURCES CONFIGURE_DEPENDS ${AU_SDK_DIR}/src/AudioUnitSDK/*.cpp)

add_library(PlugframeAU MODULE PF_AU.cpp ${AU_SDK_SOURCES})

# PF_RELOAD_DYLIB: a hot reload shell, the development build cargo plugframe makes with --hot-reload, which links the
# hot reload forwarder in place of the Rust library and loads the library it names, again each time it changes.
if(PF_RELOAD_DYLIB)
	enable_language(OBJCXX)
	string(MAKE_C_IDENTIFIER "${PF_BUNDLE_ID}" PF_RELOAD_SUFFIX)
	add_library(PF_Reload STATIC ${PF_GLUE_DIR}/reload/pf_reload.cpp ${PF_GLUE_DIR}/reload/pf_reload_au.mm)
	target_include_directories(PF_Reload PRIVATE ${PF_GLUE_DIR}/include ${PF_GLUE_DIR}/reload)
	# Forward slashes, which a C string takes as they are, where Windows' backslashes would be escapes.
	file(TO_CMAKE_PATH "${PF_RELOAD_DYLIB}" PF_RELOAD_DYLIB_PATH)
	target_compile_definitions(PF_Reload PRIVATE "PF_RELOAD_DYLIB=\"${PF_RELOAD_DYLIB_PATH}\""
		PF_RELOAD_SUFFIX=${PF_RELOAD_SUFFIX})
	set_target_properties(PF_Reload PROPERTIES CXX_STANDARD 20 OBJCXX_STANDARD 20)
	set_source_files_properties(${PF_GLUE_DIR}/reload/pf_reload_au.mm PROPERTIES COMPILE_OPTIONS -fobjc-arc)
	target_compile_definitions(PlugframeAU PRIVATE PF_RELOAD)
	target_include_directories(PlugframeAU PRIVATE ${PF_GLUE_DIR}/reload)
	set(PF_RUST_LIBRARY PF_Reload)
endif()

set_target_properties(PlugframeAU PROPERTIES
	BUNDLE TRUE
	BUNDLE_EXTENSION component
	OUTPUT_NAME "${PF_NAME}"
	MACOSX_BUNDLE_INFO_PLIST ${CMAKE_CURRENT_BINARY_DIR}/Info.plist
	LIBRARY_OUTPUT_DIRECTORY ${PF_BUNDLE_DIRECTORY}
	CXX_STANDARD 23
	CXX_STANDARD_REQUIRED ON
	CXX_EXTENSIONS OFF
	CXX_VISIBILITY_PRESET hidden
	VISIBILITY_INLINES_HIDDEN ON
)

target_include_directories(PlugframeAU PRIVATE ${AU_SDK_DIR}/include ${PF_GLUE_DIR}/include ${CMAKE_CURRENT_BINARY_DIR})
target_compile_definitions(PlugframeAU PRIVATE PF_KIND=${PF_KIND_NUMBER} PF_UNIT_KIND=${PF_UNIT_KIND_NUMBER}
	"PF_ICON=\"${PF_ICON}\"")

# Hosts call only the factory the registry names; the Rust library's own entry points stay inside the bundle.
target_link_options(PlugframeAU PRIVATE "LINKER:-exported_symbol,_PF_AUFactory")
# What no export reaches is left out, as the other formats' adapters, whose entry points the Rust library holds too.
target_link_options(PlugframeAU PRIVATE "LINKER:-dead_strip")

target_link_libraries(PlugframeAU PRIVATE
	${PF_RUST_LIBRARY}
	"-framework AudioToolbox"
	"-framework CoreFoundation"
	"-framework CoreAudio"
	# The MIDI packets a plugin that sends notes and MIDI gives the host.
	"-framework CoreMIDI"
	# What the Rust library links against (`--print native-static-libs`).
	"-framework AppKit"
	"-framework CoreGraphics"
	"-framework Foundation"
	"-framework Metal"
	"-framework QuartzCore"
	objc
	iconv
)
