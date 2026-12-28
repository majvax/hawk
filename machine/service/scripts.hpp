#pragma once

#include "e2e.hpp"

#include <cstdint>
#include <filesystem>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <vector>

// Scripts sent to this PC (docs/roadmap/023): run one at a time, as whoever
// is signed in, with the output kept for whoever sent them. They come over
// the shell channel, from whoever may open a shell. The owner, and only the
// owner, can have one run as SYSTEM instead, where shell.system says so and
// when they ask for it: never because nobody is signed in.
//
//   viewer -> machine                         machine -> viewer
//   run   {id, name, language, minutes,       state  {id, state, ...}
//          length, account?} + its start      output {id, offset} + bytes
//   part  {id, offset} + the rest of it       listed {id, last} + JSON
//   watch {id, offset}                        error  {id, message}
//   ack   {id, received}
//   stop  {id}
//   runs  {id}
//
// The same numbers and names are in agent/src/scripts.rs, which this
// follows, and dashboard/src/scripts/protocol.ts: change them together.
//
// A run belongs to the account that sent it, under the id its app chose:
// sent twice, it runs once. A program is never held up by who watches it:
// only the last 256 KB are kept, and offsets skip what's gone (a state's
// `from` is where what's left starts).
namespace hawk::service {

namespace script_op {
inline constexpr std::uint8_t run = 32;
inline constexpr std::uint8_t part = 33;
inline constexpr std::uint8_t watch = 34;
inline constexpr std::uint8_t ack = 35;
inline constexpr std::uint8_t stop = 36;
inline constexpr std::uint8_t runs = 37;

inline constexpr std::uint8_t state = 48;
inline constexpr std::uint8_t output = 49;
inline constexpr std::uint8_t listed = 50;
inline constexpr std::uint8_t error = 51;

// Whether a viewer's message on the shell channel is one of these.
[[nodiscard]] constexpr bool is_request(std::uint8_t op) {
    return op >= run && op <= runs;
}
}  // namespace script_op

// The kinds this PC runs, as its hello lists them: those installed.
[[nodiscard]] std::vector<std::string> script_languages();

// What's asked of the relay connection's viewers (ViewerHub).
struct ScriptViewers {
    // Empty when that viewer is gone, or isn't allowed shells.
    std::function<std::optional<ViewerHub::ShellOwner>(std::uint64_t)> sender;
    // Whether they're this PC's owner.
    std::function<bool(std::uint64_t)> is_owner;
    // Whether what they sent may still run while they're away.
    std::function<bool(const ViewerHub::ShellOwner&)>          may_keep;
    std::function<void(std::uint64_t, const ChannelMessage&)> send;
};

struct ScriptsOptions {
    // Only SYSTEM and the administrators may write to it.
    std::filesystem::path folder;
    // shell.system: the owner may have one run as SYSTEM.
    bool system = false;
    // For the tests, which aren't a service: run them as this process does.
    bool as_self = false;
};

// Thread-safety: everything may be called from any thread. Destroying it
// ends the script that runs.
class Scripts {
public:
    explicit Scripts(ScriptsOptions options);
    ~Scripts();
    Scripts(const Scripts&) = delete;
    Scripts& operator=(const Scripts&) = delete;
    Scripts(Scripts&&) = delete;
    Scripts& operator=(Scripts&&) = delete;

    // The relay connection's viewers. Disconnect before they're gone: it
    // returns once nothing uses them any more. Scripts run on.
    void connect(ScriptViewers viewers);
    void disconnect();

    // A message the hub opened for this viewer (script_op::is_request).
    void handle(std::uint64_t viewer, ChannelMessage message);

    // The viewer is gone. What it sent runs on.
    void drop_viewer(std::uint64_t viewer);

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

}  // namespace hawk::service
