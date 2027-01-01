cmake_minimum_required(VERSION 3.30)
include(cmake/warning.cmake)

if (NOT DEFINED CMAKE_CXX_STANDARD)
    set(CMAKE_CXX_STANDARD 23)
endif()

set(CMAKE_CXX_EXTENSIONS OFF)


# One version for every component, from the VERSION file at the repository's
# root (see scripts/bump-version). A prerelease suffix ("1.1.0-rc.1") is kept in
# HAWK_VERSION; CMake's own version is only the numeric part.
set(HAWK_VERSION_FILE "${CMAKE_CURRENT_SOURCE_DIR}/../../VERSION")
file(READ "${HAWK_VERSION_FILE}" HAWK_VERSION)
string(STRIP "${HAWK_VERSION}" HAWK_VERSION)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${HAWK_VERSION_FILE}")
string(REGEX MATCH "^[0-9]+[.][0-9]+[.][0-9]+" HAWK_VERSION_CORE "${HAWK_VERSION}")
if(NOT HAWK_VERSION_CORE)
    message(FATAL_ERROR "VERSION must start with MAJOR.MINOR.PATCH, not \"${HAWK_VERSION}\"")
endif()

project(
    hawk
    VERSION ${HAWK_VERSION_CORE}
    DESCRIPTION "Self-hosted remote desktop"
    HOMEPAGE_URL ""
    LANGUAGES CXX
)


set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
# The repository's bin/ by default, where scripts/install-agent.ps1 looks;
# CI and side-by-side builds pass their own.
if(NOT DEFINED CMAKE_RUNTIME_OUTPUT_DIRECTORY)
    cmake_path(SET HAWK_ROOT NORMALIZE "${CMAKE_CURRENT_SOURCE_DIR}/../..")
    set(CMAKE_RUNTIME_OUTPUT_DIRECTORY "${HAWK_ROOT}bin")
endif()

# Explicitly disable automatic C++20 module scanning to avoid injecting
# unsupported experimental flags like -fmodules-ts with some GCC/MinGW builds.
set(CMAKE_CXX_SCAN_FOR_MODULES OFF)

include(cmake/version.cmake)
include(Dependencies.cmake)

if(NOT CMAKE_SYSTEM_NAME STREQUAL "Windows")
    message(FATAL_ERROR
        "This project targets the Windows service API (winhttp/advapi32) and "
        "must be built with a Windows toolchain, e.g. via "
        "-DCMAKE_TOOLCHAIN_FILE=cmake/toolchains/x86_64-w64-mingw32.cmake"
    )
endif()

# For hawk-capture's manifest (capture/capture.rc).
enable_language(RC)

add_executable(hawk-agent
    service/main.cpp
    service/access.cpp
    service/accounts.cpp
    service/alerts.cpp
    service/audio_devices.cpp
    service/capture_host.cpp
    service/clipboard_images.cpp
    service/config.cpp
    service/config_sync.cpp
    service/crypto.cpp
    service/drop.cpp
    service/e2e.cpp
    service/file_names.cpp
    service/files.cpp
    service/fleet.cpp
    service/folder.cpp
    service/inventory.cpp
    service/scripts.cpp
    service/setup_key.cpp
    service/shell.cpp
    service/sign_in.cpp
    service/updater.cpp
    service/waiting.cpp
    service/machine_identity.cpp
    service/machine_key.cpp
    service/metrics.cpp
    service/power.cpp
    service/process_control.cpp
    service/sas.cpp
    service/websocket/websocket.cpp
    ${HAWK_VERSION_RC}
)

target_include_directories(hawk-agent PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}"
)

target_compile_definitions(hawk-agent PRIVATE
    UNICODE
    _UNICODE
)

target_link_libraries(hawk-agent PRIVATE
    fmt::fmt
    spdlog::spdlog
    glaze::glaze
    winhttp
    advapi32
    wtsapi32
    # signing accounts in, and listing them
    netapi32
    secur32
    powrprof
    userenv
    shell32
    ole32
    crypt32
    ncrypt
    bcrypt
    # metrics: performance counters, network interfaces, GPUs, process memory
    pdh
    iphlpapi
    dxgi
    psapi
)

# ServiceMain's entry point is wmain(); mingw needs -municode to select the
# wide-character CRT startup instead of the default main()-based one.
target_link_options(hawk-agent PRIVATE -municode)

target_set_warning(hawk-agent OFF)

# Unpacking what viewers send, tried on this PC: `hawk-folder-test`, by CI.
add_executable(hawk-folder-test EXCLUDE_FROM_ALL
    tests/folder.cpp
    service/file_names.cpp
    service/folder.cpp
)
target_include_directories(hawk-folder-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(hawk-folder-test PRIVATE UNICODE _UNICODE)
target_link_libraries(hawk-folder-test PRIVATE fmt::fmt spdlog::spdlog glaze::glaze advapi32 wtsapi32)
target_set_warning(hawk-folder-test OFF)

# What the machine tells its owner by itself: `hawk-alerts-test`, by CI.
add_executable(hawk-alerts-test EXCLUDE_FROM_ALL
    tests/alerts.cpp
    service/alerts.cpp
)
target_include_directories(hawk-alerts-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_link_libraries(hawk-alerts-test PRIVATE glaze::glaze)
target_set_warning(hawk-alerts-test OFF)

# What's on the computer: `hawk-inventory-test`, by CI.
add_executable(hawk-inventory-test EXCLUDE_FROM_ALL
    tests/inventory.cpp
    service/inventory.cpp
)
target_include_directories(hawk-inventory-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(hawk-inventory-test PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN)
target_link_libraries(hawk-inventory-test PRIVATE glaze::glaze wtsapi32)
target_set_warning(hawk-inventory-test OFF)

# Scripts sent to the computer, run on this one: `hawk-scripts-test`, by CI.
add_executable(hawk-scripts-test EXCLUDE_FROM_ALL
    tests/scripts.cpp
    service/access.cpp
    service/accounts.cpp
    service/crypto.cpp
    service/fleet.cpp
    service/scripts.cpp
    service/waiting.cpp
)
target_include_directories(hawk-scripts-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(hawk-scripts-test PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN)
# What the dashboard seals has to open here (client/tests/make-vectors.ts).
target_compile_definitions(hawk-scripts-test PRIVATE HAWK_VECTORS="${CMAKE_CURRENT_SOURCE_DIR}/../../client/tests/vectors.json")
target_link_libraries(hawk-scripts-test PRIVATE fmt::fmt spdlog::spdlog glaze::glaze advapi32 bcrypt crypt32 netapi32 secur32 wtsapi32 userenv shell32 ole32)
target_set_warning(hawk-scripts-test OFF)

# Shells, scripts and files as other accounts: `hawk-accounts-test`, by CI
# (scripts/test-accounts.ps1).
add_executable(hawk-accounts-test EXCLUDE_FROM_ALL
    tests/accounts.cpp
    service/access.cpp
    service/accounts.cpp
    service/crypto.cpp
    service/drop.cpp
    service/file_names.cpp
    service/files.cpp
    service/fleet.cpp
    service/folder.cpp
    service/process_control.cpp
    service/scripts.cpp
    service/shell.cpp
    service/sign_in.cpp
    service/waiting.cpp
)
target_include_directories(hawk-accounts-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(hawk-accounts-test PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN)
target_link_libraries(hawk-accounts-test PRIVATE fmt::fmt spdlog::spdlog glaze::glaze advapi32 bcrypt crypt32 netapi32 secur32 wtsapi32 userenv shell32 ole32)
target_set_warning(hawk-accounts-test OFF)

# Who may do what, from a fleet's list of changes: `hawk-fleet-test`, by CI.
add_executable(hawk-fleet-test EXCLUDE_FROM_ALL
    tests/fleet.cpp
    service/crypto.cpp
    service/fleet.cpp
)
target_include_directories(hawk-fleet-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(hawk-fleet-test PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN)
# What every reader of one is held to (client/tests/make-fleet.ts).
target_compile_definitions(hawk-fleet-test PRIVATE HAWK_FLEETS="${CMAKE_CURRENT_SOURCE_DIR}/../../client/tests/fleet.json")
target_link_libraries(hawk-fleet-test PRIVATE fmt::fmt spdlog::spdlog glaze::glaze bcrypt crypt32)
target_set_warning(hawk-fleet-test OFF)

# What this machine makes of that list: `hawk-access-test`, by CI.
add_executable(hawk-access-test EXCLUDE_FROM_ALL
    tests/access.cpp
    service/access.cpp
    service/crypto.cpp
    service/fleet.cpp
    service/setup_key.cpp
)
target_include_directories(hawk-access-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(hawk-access-test PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN)
# A setup file's key, as the Rust and the dashboard's code have it.
target_compile_definitions(hawk-access-test PRIVATE HAWK_SETUP_KEY="${CMAKE_CURRENT_SOURCE_DIR}/../../client/tests/setup-key.json")
target_link_libraries(hawk-access-test PRIVATE fmt::fmt spdlog::spdlog glaze::glaze advapi32 bcrypt crypt32 wtsapi32)
target_set_warning(hawk-access-test OFF)

# And what viewers get to do here: `hawk-hub-test`, by CI.
add_executable(hawk-hub-test EXCLUDE_FROM_ALL
    tests/hub.cpp
    service/access.cpp
    service/config.cpp
    service/crypto.cpp
    service/e2e.cpp
    service/fleet.cpp
    service/machine_key.cpp
    service/power.cpp
)
target_include_directories(hawk-hub-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(hawk-hub-test PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN)
target_link_libraries(hawk-hub-test PRIVATE fmt::fmt spdlog::spdlog glaze::glaze advapi32 bcrypt crypt32 ncrypt powrprof wtsapi32)
target_set_warning(hawk-hub-test OFF)

# What it goes by, from its file and its fleets: `hawk-config-test`, by CI.
add_executable(hawk-config-test EXCLUDE_FROM_ALL
    tests/config.cpp
    service/config.cpp
    service/config_sync.cpp
    service/crypto.cpp
    service/fleet.cpp
)
target_include_directories(hawk-config-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_compile_definitions(hawk-config-test PRIVATE UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN)
target_link_libraries(hawk-config-test PRIVATE fmt::fmt spdlog::spdlog glaze::glaze advapi32 bcrypt crypt32 wtsapi32)
target_set_warning(hawk-config-test OFF)

# Pictures converted without a graphics card: `hawk-picture-test`, by CI.
add_executable(hawk-picture-test EXCLUDE_FROM_ALL
    tests/picture.cpp
    capture/picture.cpp
)
target_include_directories(hawk-picture-test PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
target_set_warning(hawk-picture-test OFF)

# Standalone per-session helper: captures the desktop via DXGI Desktop
# Duplication and replays the viewer's input with SendInput. Must run as an
# ordinary process in the interactive user's own session — a Session 0
# service has no desktop to see and no desktop to type into at all, so this
# is deliberately a separate executable from hawk-agent rather than a
# thread inside it.
add_executable(hawk-capture
    capture/main.cpp
    capture/duplication.cpp
    capture/encoder.cpp
    capture/picture.cpp
    capture/input.cpp
    capture/composite.cpp
    capture/desktop.cpp
    capture/displays.cpp
    capture/drop.cpp
    capture/screen_source.cpp
    capture/clipboard.cpp
    capture/clipboard_image.cpp
    capture/audio.cpp
    capture/capture.rc  # embeds capture.manifest (DPI awareness, asInvoker)
    ${HAWK_VERSION_RC}
)

# windres doesn't report the files an .rc pulls in, so without this an edit
# to the manifest alone never reaches the exe.
set_source_files_properties(capture/capture.rc PROPERTIES
    OBJECT_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/capture/capture.manifest"
)

target_include_directories(hawk-capture PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}"
)

target_link_libraries(hawk-capture PRIVATE
    fmt::fmt
    spdlog::spdlog
    opus
    user32
    shell32
    d3d11
    dxgi
    dxguid
    mfplat
    mfuuid
    ole32
    oleaut32
    winmm
    # clipboard pictures: PNG in and out
    windowscodecs
)

target_set_warning(hawk-capture OFF)

# Released binaries run on PCs without MinGW: link its C++ runtime, libgcc
# and winpthread in, rather than needing their DLLs beside the exe. (The
# UCRT they still use is part of Windows 10 and later.)
if(MINGW)
    target_link_options(hawk-agent PRIVATE -static)
    target_link_options(hawk-capture PRIVATE -static)
    target_link_options(hawk-folder-test PRIVATE -static)
    target_link_options(hawk-picture-test PRIVATE -static)
    target_link_options(hawk-alerts-test PRIVATE -static)
    target_link_options(hawk-inventory-test PRIVATE -static)
    target_link_options(hawk-scripts-test PRIVATE -static)
    target_link_options(hawk-accounts-test PRIVATE -static)
    target_link_options(hawk-fleet-test PRIVATE -static)
    target_link_options(hawk-access-test PRIVATE -static)
    target_link_options(hawk-hub-test PRIVATE -static)
    target_link_options(hawk-config-test PRIVATE -static)
endif()
