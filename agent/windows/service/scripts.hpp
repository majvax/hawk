#pragma once

#include "access.hpp"
#include "e2e.hpp"
#include "waiting.hpp"

#include <cstdint>
#include <filesystem>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <vector>

// Scripts sent to this PC (docs/roadmap/023): run one at a time, as whoever
// is signed in, with the output kept for whoever sent them. They come over
// the shell channel, from whoever may run them. Who may as SYSTEM can have one
// run as that instead, where shell.system says so and when they ask for it:
// never because nobody is signed in.
//
//   viewer -> machine                         machine -> viewer
//   run   {id, name, language, minutes,       state  {id, state, ...}
//          length, account?, copy?}          output {id, offset} + bytes
//          + its start
//   part  {id, offset} + the rest of it       listed {id, last} + JSON
//   watch {id, offset}                        error  {id, message}
//   ack   {id, received}
//   stop  {id}
//   runs  {id}
//
// And for those that run by themselves (schedule.hpp), from whoever may have
// them do so; the owner has everyone's, and others their own:
//
//   schedule   {id, name, language,           scheduled {id, last} + JSON
//               minutes, account?, when,      script    {id, offset, length}
//               catch_up, paused, length,               + bytes
//               copy?} + its start
//   schedules  {id}
//   unschedule {id}
//   pause      {id, paused}
//   script     {id}
//
// `part` goes on with a schedule as with a run. One sent again replaces what
// it was. Each of its turns is a run like any other of its author's, which says
// which schedule it was; one that comes while the last still runs is passed over.
// One to be made up for if it's missed also waits for somebody to sign in.
//
// The same numbers and names are in agent/linux/src/scripts.rs, which this
// follows, and dashboard/src/scripts/protocol.ts: change them together.
//
// A run belongs to the account that sent it, under the id its app chose:
// sent twice, it runs once. A program is never held up by who watches it:
// only the last 256 KB are kept, and offsets skip what's gone (a state's
// `from` is where what's left starts).
//
// With `copy` {key, sealed}, on a run or a schedule, this PC also leaves a
// copy of how it went on the relay, for when this PC is off: sealed with that
// key, which goes along sealed for the account (client/src/results.rs).
// It's sent until the relay says it has it.
//
// One can also be left for this PC while it's off (waiting.hpp).
namespace hawk::service {

namespace script_op {
inline constexpr std::uint8_t run = 32;
inline constexpr std::uint8_t part = 33;
inline constexpr std::uint8_t watch = 34;
inline constexpr std::uint8_t ack = 35;
inline constexpr std::uint8_t stop = 36;
inline constexpr std::uint8_t runs = 37;
inline constexpr std::uint8_t schedule = 38;
inline constexpr std::uint8_t schedules = 39;
inline constexpr std::uint8_t unschedule = 40;
inline constexpr std::uint8_t pause = 41;
inline constexpr std::uint8_t script = 42;

inline constexpr std::uint8_t state = 48;
inline constexpr std::uint8_t output = 49;
inline constexpr std::uint8_t listed = 50;
inline constexpr std::uint8_t error = 51;
inline constexpr std::uint8_t scheduled = 52;
inline constexpr std::uint8_t text = 53;

// Whether a viewer's message on the shell channel is one of these.
[[nodiscard]] constexpr bool is_request(std::uint8_t op) {
    return op >= run && op <= script;
}
}  // namespace script_op

// The kinds this PC runs, as its hello lists them: those installed.
[[nodiscard]] std::vector<std::string> script_languages();

// What's asked of the relay connection's viewers (ViewerHub).
struct ScriptViewers {
    // What they may do now; empty when that viewer is gone.
    std::function<std::optional<Admission>(std::uint64_t)>    sender;
    std::function<void(std::uint64_t, const ChannelMessage&)> send;
    // Says something to the relay itself; false if it couldn't.
    std::function<bool(const std::string&)> tell_relay = {};
    // For what's left here while it's off, both; none is taken without. This
    // PC's id, and its signature (base64, empty if there's none).
    std::string                                    machine = {};
    std::function<std::string(const std::string&)> sign = {};
};

struct ScriptsOptions {
    // Only SYSTEM and the administrators may write to it.
    std::filesystem::path folder;
    // shell.system: whoever may can have one run as SYSTEM.
    bool system = false;
    // For the tests, which aren't a service: run them as this process does.
    bool as_self = false;
    // Likewise: the time, in unix milliseconds, for what's scheduled.
    std::function<std::int64_t()> clock = {};
};

// Thread-safety: everything may be called from any thread. Destroying it
// ends the script that runs.
class Scripts {
public:
    // `access` has to outlive it.
    Scripts(ScriptsOptions options, const Access& access);
    ~Scripts();
    Scripts(const Scripts&) = delete;
    Scripts& operator=(const Scripts&) = delete;
    Scripts(Scripts&&) = delete;
    Scripts& operator=(Scripts&&) = delete;

    // ScriptsOptions::system from now on. One that isn't let any more ends.
    void follow(bool system);

    // The relay connection's viewers. Disconnect before they're gone: it
    // returns once nothing uses them any more. Scripts run on.
    void connect(ScriptViewers viewers);
    void disconnect();
    // The relay took this PC for who it is, so it can be told things.
    void relay_ready();
    // It has the copy of this run, or never will.
    void copied(std::string run);
    // One that waited there; and that its sender (`by`, their identity key)
    // doesn't want it any more.
    void left(LeftScript script);
    void withdrawn(std::string run, std::string by);

    // A message the hub opened for this viewer (script_op::is_request).
    void handle(std::uint64_t viewer, ChannelMessage message);

    // The viewer is gone. What it sent runs on.
    void drop_viewer(std::uint64_t viewer);

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

}  // namespace hawk::service
