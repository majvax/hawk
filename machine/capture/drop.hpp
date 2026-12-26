#pragma once

#include <optional>
#include <span>
#include <string>

namespace hawk::capture {

// `hawk-capture --drop <x> <y> [--display <id>] [--primary-only]`: lets files
// go at a point of a display, as if they'd been dragged there from a window on this PC, so
// that whatever is there takes them its own way: the desktop, a folder in
// Explorer, an app.
//
// hawk-service starts it as the logged-on user (never as SYSTEM: what's
// dropped on must be able to reach the data, and gets no more than the
// user's rights), when the viewer lets go. It looks at once which window is
// there, then waits for the files' full paths on its standard input: UTF-8,
// each ended by a NUL. The end of the input without any means there's
// nothing to drop after all.
//
// It answers with one ipc::DropResult byte on its standard output
// (common/drop_pipe.hpp), then stays for as long as whoever took the files
// still reads from it.
//
// nullopt if the command line doesn't ask for a drop; otherwise the exit
// code.
[[nodiscard]] std::optional<int> run_drop(std::span<char* const> args);

}  // namespace hawk::capture
