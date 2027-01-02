# A plugframe plugin's AAX bundle: the C++ glue built against the developer's Avid AAX SDK and linked with the plugin's
# Rust static library. `cargo plugframe aax` builds it, passing the plugin's names, ids and version, the SDK folder, its
# library, its kind, and where to put the bundle.
cmake_minimum_required(VERSION 3.19)
include(${CMAKE_CURRENT_SOURCE_DIR}/../cargo-plugframe.cmake)
foreach(variable PF_NAME PF_VENDOR PF_BUNDLE_ID PF_VERSION PF_AAX_MANUFACTURER PF_AAX_PRODUCT PF_AAX_CATEGORY
                 PF_EFFECT_ID PF_ANALYSIS_EFFECT_ID PF_RUST_LIBRARY AAX_SDK_DIR)
	if("${${variable}}" STREQUAL "")
		message(FATAL_ERROR "${variable} must be set")
	endif()
endforeach()
# PF_AAX_LAYOUTS_C, each layout's ids as the elements of a C array of PF_AAX_LayoutIDs, and PF_AAX_HAS_AUDIOSUITE, 1
# when they have a processing AudioSuite plugin's.
if("${PF_AAX_LAYOUTS_C}" STREQUAL "" OR "${PF_AAX_HAS_AUDIOSUITE}" STREQUAL "")
	message(FATAL_ERROR "PF_AAX_LAYOUTS_C and PF_AAX_HAS_AUDIOSUITE must be set")
endif()
# PF_AAX_PAIRS_C, each pair's ids as the elements of a C array of PF_AAX_PairIDs, may be empty: a plugin without pairs
# has none, as a cargo-plugframe that does not pass it builds. So may PF_AAX_REPLACED_C, the ids of the older inserts the
# plugin's take the place of as the elements of a C array of AAX_SPlugInIdentifierTriad, and PF_AAX_REPLACED_INSERTS_C,
# which of them each of the plugin's takes the place of as those of one of PF_AAX_ReplacedInserts.
project(PlugframeAAX VERSION ${PF_VERSION} LANGUAGES C CXX)

# PF_KIND, the kind of plugin the manifest says the bundle is, and PF_AAX_MULTI_MONO_KEY, what its `multi-mono` says,
# true, false, or none without the key, which cargo-plugframe passes for every plugin.
pf_require_from_cargo_plugframe(PF_KIND PF_AAX_MULTI_MONO_KEY)
set(PF_KINDS effect midi-controlled-effect instrument midi-effect)
list(FIND PF_KINDS "${PF_KIND}" PF_KIND_NUMBER)
if(PF_KIND_NUMBER LESS 0)
	message(FATAL_ERROR "PF_KIND is effect, midi-controlled-effect, instrument or midi-effect, not ${PF_KIND}")
endif()

set(PF_MULTI_MONO_KEYS none true false)
if(NOT PF_AAX_MULTI_MONO_KEY IN_LIST PF_MULTI_MONO_KEYS)
	message(FATAL_ERROR "PF_AAX_MULTI_MONO_KEY is none, true or false, not ${PF_AAX_MULTI_MONO_KEY}")
endif()
# cargo-plugframe passes PF_AAX_MULTI_MONO for an older glue alone: read here, or CMake warns of it.
set(PF_OLDER_GLUE_MULTI_MONO "${PF_AAX_MULTI_MONO}")

# PF_AAX_GROUP_PAGES, 1 for a page table that lays the parameters out by their groups, 0 or unset for one that does not.
if(NOT PF_AAX_GROUP_PAGES)
	set(PF_AAX_GROUP_PAGES 0)
endif()
# PF_AAX_DISABLE_HANDLES, 1 for a processing AudioSuite plugin that renders without handles, 0 or unset for one with.
if(NOT PF_AAX_DISABLE_HANDLES)
	set(PF_AAX_DISABLE_HANDLES 0)
endif()
# PF_AAX_ANALYSIS_REQUIRED, 1 for an analysis AudioSuite plugin Pro Tools analyses with before each render, 0 or unset
# for one whose analysis the user runs.
if(NOT PF_AAX_ANALYSIS_REQUIRED)
	set(PF_AAX_ANALYSIS_REQUIRED 0)
endif()

# PF_AAX_AUDIOSUITE_PROPERTIES_C, the properties the manifest gives the AudioSuite plugin's effect as the elements of a C
# array, each followed by a comma, and PF_AAX_CLIP_SUFFIX, PF_AAX_ANALYZE_LABEL and PF_AAX_RENDER_LABEL, the texts it
# gives it, may be empty.

# PF_AAX_PASSES_AUDIO, 1 for a plugin whose output is always its input, 0 or unset for one that may change it.
if(NOT PF_AAX_PASSES_AUDIO)
	set(PF_AAX_PASSES_AUDIO 0)
endif()
# PF_AAX_HIDDEN_IN_MENUS, 1 for a plugin the host's menus leave out, 0 or unset for one they list.
if(NOT PF_AAX_HIDDEN_IN_MENUS)
	set(PF_AAX_HIDDEN_IN_MENUS 0)
endif()

set(PF_GLUE_DIR ${CMAKE_CURRENT_SOURCE_DIR}/..)
# PF_AAX_SHORT_NAMES_C, the shorter names as C string literals each followed by a comma, may be empty.
# PF_AAX_ANALYSIS, the analysis AudioSuite plugin's id, only for a plugin with an analysis.
if(PF_AAX_ANALYSIS)
	set(PF_AAX_HAS_ANALYSIS 1)
else()
	set(PF_AAX_HAS_ANALYSIS 0)
	set(PF_AAX_ANALYSIS "none")
endif()
# The names go into C string literals, their backslashes and quotes escaped.
foreach(variable PF_NAME PF_VENDOR PF_EFFECT_ID PF_ANALYSIS_EFFECT_ID PF_AAX_CLIP_SUFFIX PF_AAX_ANALYZE_LABEL
                 PF_AAX_RENDER_LABEL)
	string(REPLACE "\\" "\\\\" ${variable}_C "${${variable}}")
	string(REPLACE "\"" "\\\"" ${variable}_C "${${variable}_C}")
endforeach()
# The package version Pro Tools reads: major, minor and patch in bytes 2, 1 and 0.
math(EXPR PF_AAX_VERSION
	"(${PROJECT_VERSION_MAJOR} << 16) | (${PROJECT_VERSION_MINOR} << 8) | ${PROJECT_VERSION_PATCH}")
configure_file(PF_AAX_Config.h.in PF_AAX_Config.h @ONLY)

# The files the SDK's and the glue's code names, as its assertions do, from those folders on, not from where they are on
# the machine that builds.
# The folders as CMake gives the sources' paths: without `..` or a trailing slash, their links kept.
get_filename_component(AAX_SDK_DIR "${AAX_SDK_DIR}" ABSOLUTE)
get_filename_component(PF_GLUE_DIR "${PF_GLUE_DIR}" ABSOLUTE)
if(APPLE)
	add_compile_options("-fmacro-prefix-map=${AAX_SDK_DIR}=AAX_SDK" "-fmacro-prefix-map=${PF_GLUE_DIR}=plugframe-glue")
elseif(CMAKE_CXX_COMPILER_ID STREQUAL "MSVC")
	# MSVC only cuts a path's start off, which it compares as the compiler is given it: with backslashes. Not for the
	# resource compiler, which takes /d for a macro's definition.
	foreach(folder "${AAX_SDK_DIR}" "${PF_GLUE_DIR}")
		string(REPLACE "/" "\\" folder "${folder}/")
		add_compile_options("$<$<COMPILE_LANGUAGE:C,CXX>:/d1trimfile:${folder}>")
	endforeach()
endif()
set(AAX_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
add_subdirectory(${AAX_SDK_DIR} aax_sdk EXCLUDE_FROM_ALL)
include(${AAX_SDK_DIR}/cmake/AAX_SDKFunctions.cmake)

# What the Rust library links against (`--print native-static-libs`).
if(APPLE)
	set(PF_RUST_SYSTEM_LIBRARIES
		"-framework AppKit"
		"-framework AudioToolbox"
		"-framework CoreFoundation"
		"-framework CoreGraphics"
		"-framework Foundation"
		"-framework Metal"
		"-framework QuartzCore"
		objc
		iconv)
elseif(WIN32)
	# Rust lists synchronization from 1.100 on; linking it does an older Rust's library no harm.
	set(PF_RUST_SYSTEM_LIBRARIES kernel32 ntdll userenv ws2_32 dbghelp synchronization)
endif()

# PF_RELOAD_DYLIB: a hot reload shell, the development build cargo plugframe makes with --hot-reload, which links the
# hot reload forwarder in place of the Rust library and loads the library it names, again each time it changes.
if(PF_RELOAD_DYLIB)
	add_library(PF_Reload STATIC ${PF_GLUE_DIR}/reload/pf_reload.cpp)
	target_include_directories(PF_Reload PRIVATE ${PF_GLUE_DIR}/include ${PF_GLUE_DIR}/reload)
	# Forward slashes, which a C string takes as they are, where Windows' backslashes would be escapes.
	file(TO_CMAKE_PATH "${PF_RELOAD_DYLIB}" PF_RELOAD_DYLIB_PATH)
	target_compile_definitions(PF_Reload PRIVATE "PF_RELOAD_DYLIB=\"${PF_RELOAD_DYLIB_PATH}\"")
	set_target_properties(PF_Reload PROPERTIES CXX_STANDARD 20)
	set(PF_RUST_LIBRARY PF_Reload)
endif()

# The page table, which only the Rust library can list the parameters for.
add_executable(PF_AAX_PageTable PF_AAX_PageTable.cpp)
set_target_properties(PF_AAX_PageTable PROPERTIES CXX_STANDARD 20 CXX_STANDARD_REQUIRED ON)
target_include_directories(PF_AAX_PageTable PRIVATE ${PF_GLUE_DIR}/include ${CMAKE_CURRENT_BINARY_DIR})
target_link_libraries(PF_AAX_PageTable PRIVATE AAX_SDK::AAX_CMonolithicParameters ${PF_RUST_LIBRARY}
	${PF_RUST_SYSTEM_LIBRARIES})
set(PF_PAGE_TABLE ${CMAKE_CURRENT_BINARY_DIR}/PF_Pages.xml)
add_custom_command(OUTPUT ${PF_PAGE_TABLE} COMMAND PF_AAX_PageTable ${PF_PAGE_TABLE} DEPENDS PF_AAX_PageTable)
add_custom_target(PF_AAX_Pages DEPENDS ${PF_PAGE_TABLE})

aax_plugin(TARGET_NAME PlugframeAAX
	OUTPUT_NAME "${PF_NAME}"
	VERSION ${PROJECT_VERSION}
	COPYRIGHT_STRING "${PF_COPYRIGHT}"
	BUNDLE_IDENTIFIER "${PF_BUNDLE_ID}.aax"
)

# The page table goes into the bundle on every build: the SDK's own resource copy runs only when the plugin relinks,
# and the table changes with the parameters alone. The SDK makes the plugin a bundle target only on macOS; on Windows it
# links the binary into the bundle's `Contents/x64`.
if(APPLE)
	set(PF_AAX_BUNDLE_DIR "$<TARGET_BUNDLE_DIR:PlugframeAAX>")
else()
	set(PF_AAX_BUNDLE_DIR "$<TARGET_FILE_DIR:PlugframeAAX>/../..")
endif()
add_custom_target(PF_AAX_Resources ALL
	COMMAND ${CMAKE_COMMAND} -E copy ${PF_PAGE_TABLE} "${PF_AAX_BUNDLE_DIR}/Contents/Resources/PF_Pages.xml"
	DEPENDS PlugframeAAX ${PF_PAGE_TABLE}
)

target_sources(PlugframeAAX PRIVATE
	PF_AAX_Describe.cpp
	PF_AAX_GUI.cpp
	PF_AAX_HostProcessor.cpp
	PF_AAX_Parameters.cpp
)
target_include_directories(PlugframeAAX PRIVATE ${PF_GLUE_DIR}/include ${CMAKE_CURRENT_BINARY_DIR})
# Pro Tools calls only the ACF entry points; the Rust library's and the SDK's other symbols stay inside the bundle.
if(APPLE)
	foreach(entry ACFRegisterPlugin ACFRegisterComponent ACFGetClassFactory ACFCanUnloadNow ACFStartup ACFShutdown
	              ACFGetSDKVersion)
		target_link_options(PlugframeAAX PRIVATE "LINKER:-exported_symbol,_${entry}")
	endforeach()
	# What no export reaches is left out, as the other formats' adapters, whose entry points the Rust library holds too.
	# MSVC's linker does so by itself in a release configuration.
	target_link_options(PlugframeAAX PRIVATE "LINKER:-dead_strip")
elseif(MSVC)
	# The symbols a crash report is read by, in a .pdb outside the bundle, which the binary names without its folder.
	# /DEBUG turns off what a release link leaves out by default, so that is asked for again. The name is given, as CMake
	# writes the percent signs of the linker's own %_PDB% twice for Visual Studio. The generator expression keeps Visual
	# Studio from adding a folder of the configuration's name.
	target_link_options(PlugframeAAX PRIVATE /DEBUG /OPT:REF /OPT:ICF "/PDBALTPATH:${PF_NAME}.pdb")
	set_target_properties(PlugframeAAX PROPERTIES PDB_OUTPUT_DIRECTORY "$<1:${CMAKE_CURRENT_BINARY_DIR}/symbols>")
endif()
target_link_libraries(PlugframeAAX PRIVATE
	AAX_SDK::AAX_CMonolithicParameters
	${PF_RUST_LIBRARY}
	${PF_RUST_SYSTEM_LIBRARIES}
)

# An opt-in SDK test for the probes. Building a plugin does not build or run the test.
add_executable(PF_AAX_TestToggles EXCLUDE_FROM_ALL
	PF_AAX_TestToggles.cpp PF_AAX_Describe.cpp PF_AAX_GUI.cpp PF_AAX_HostProcessor.cpp)
set_target_properties(PF_AAX_TestToggles PROPERTIES CXX_STANDARD 20 CXX_STANDARD_REQUIRED ON)
target_include_directories(PF_AAX_TestToggles PRIVATE ${PF_GLUE_DIR}/include ${CMAKE_CURRENT_BINARY_DIR})
target_link_libraries(PF_AAX_TestToggles PRIVATE AAX_SDK::AAX_Export AAX_SDK::AAXLibrary
	AAX_SDK::AAX_CMonolithicParameters ${PF_RUST_LIBRARY} ${PF_RUST_SYSTEM_LIBRARIES})
