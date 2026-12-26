#pragma once

#include <cstdint>

// What `hawk-capture --drop` answers hawk-service (see capture/drop.hpp).
namespace hawk::ipc {

enum class DropResult : std::uint8_t {
    dropped = 'd',
    refused = 'r',  // what's there takes no files
    changed = 'c',  // something else is there now
    failed = 'f',   // Windows wouldn't start the drag, or the screen is locked
};

}  // namespace hawk::ipc
