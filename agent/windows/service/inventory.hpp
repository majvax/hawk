#pragma once

#include <cstdint>
#include <string>
#include <vector>

// What this computer is made of and what's installed on it, read when a
// viewer asks. agent/linux/src/metrics/inventory.rs does the same on Linux.
namespace hawk::service {

// What the recorder already knows (metrics.cpp's MachineInfo).
struct InventoryBasics {
    std::string              hostname;
    std::string              os;
    std::string              cpu;
    std::uint32_t            cores = 0;
    std::uint32_t            threads = 0;
    std::uint64_t            memory = 0;
    std::vector<std::string> graphics;
};

// As JSON, at most `most` bytes of it: the last programs by name are left
// out, and counted, when there are too many.
[[nodiscard]] std::string inventory_json(const InventoryBasics& basics, bool hardware, bool software,
                                         std::size_t most = 480 * 1024);

}  // namespace hawk::service
