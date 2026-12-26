#pragma once

#include "common/drop_pipe.hpp"
#include "win_util.hpp"

#include <expected>
#include <optional>
#include <string>
#include <vector>

namespace hawk::service {

// Files let go somewhere on the machine's screen: hawk-capture in its
// `--drop` mode (capture/drop.hpp), running as the logged-on user in their
// session. Started when the viewer lets go, so that it knows what was there,
// and given the files once they're here. Destroyed before that, it goes away
// without dropping anything.
class PlacedDrop {
public:
    // `x` and `y` are fractions of that display, as with pointer events; an
    // empty `display` is the primary one, as is every one with
    // `primary_only`. The error is for the viewer.
    [[nodiscard]] static std::expected<PlacedDrop, std::string> aim(HANDLE user, double x, double y,
                                                                    const std::string& display, bool primary_only);

    // Drops these files, by their full paths, all in one folder.
    void drop(const std::vector<std::wstring>& paths);

    // How it went, once it's known.
    [[nodiscard]] std::optional<ipc::DropResult> result();

private:
    win::UniqueHandle process_;
    win::UniqueHandle paths_;   // its standard input
    win::UniqueHandle answer_;  // its standard output
};

}  // namespace hawk::service
