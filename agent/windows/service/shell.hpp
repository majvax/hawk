#pragma once

#include "access.hpp"
#include "config.hpp"
#include "e2e.hpp"

#include <cstdint>
#include <memory>

// Shells for viewers who may open terminals: a ConPTY running the configured
// command, or an installed shell the viewer chose, as one of the PC's accounts
// (accounts.hpp) in its own environment. Each one runs in a job object that
// kills everything it started once the shell closes.
//
// A shell belongs to an account, not to a connection. When its viewer goes
// (a closed tab, a lost network, a relay restarting) it runs on without
// one, for the config's keep_minutes, and the same account can attach to it
// again from anywhere: it gets the last of the output, then the rest as it
// comes. It ends when it's closed, when that time is up, when the
// permission it was opened with does, or with the service. A viewer that
// didn't say it can come back (`keep`), that may not keep any, or that came on
// a share for one visit, takes its shells with it.
//
// Whoever may open them as SYSTEM can have one as that instead, if the
// config's shell.system says so. It runs in the service's own session, so
// it needs nobody signed in and nothing it opens lands on their desktop.
// Only the installed shells, by full path from folders only administrators
// can write to: never the configured command, which could be anywhere.
//
// The messages travel over ViewerHub's shell channel, end-to-end encrypted.
// Each one is an op, a JSON header and (for keystrokes and output) bytes:
//
//   viewer -> machine                    machine -> viewer
//   list   {id}                          choices {id} + JSON
//   open   {id, cols, rows,              opened {id}
//           shell?, account?, bits?,
//           keep?}
//   attach {id}                          attached {id, cols, rows, length}
//                                        detached {id}
//   input  {id} + bytes                  output {id, offset} + bytes
//   resize {id, cols, rows}              exited {id, code}
//   ack    {id, received}                error  {id, message}
//   close  {id}
//
// `choices` is what this viewer could open right now: the accounts, and each
// shell with those it's for ("user", "account:NAME", "system") and its 64- or
// 32-bit builds. `open` names one of them, never a command; naming none runs
// the configured command as whoever is signed in. It also has the shells of
// theirs that are still running.
//
// After `attached`, the first `length` bytes of output are what was missed,
// drawn for a terminal of that size; offsets start over. A shell has one
// viewer at a time: attaching takes it from the last one, who is told
// `detached`.
//
// Output is windowed: at most 256 KB of it unacknowledged per shell, and
// the ConPTY isn't read again until the viewer catches up, so a command
// printing without end can't flood the relay or the viewer.
namespace hawk::service {

namespace shell_op {
inline constexpr std::uint8_t open = 1;
inline constexpr std::uint8_t input = 2;
inline constexpr std::uint8_t resize = 3;
inline constexpr std::uint8_t ack = 4;
inline constexpr std::uint8_t close = 5;
inline constexpr std::uint8_t list = 6;
inline constexpr std::uint8_t attach = 7;

inline constexpr std::uint8_t opened = 17;
inline constexpr std::uint8_t output = 18;
inline constexpr std::uint8_t exited = 19;
inline constexpr std::uint8_t error = 20;
inline constexpr std::uint8_t choices = 21;
inline constexpr std::uint8_t attached = 22;
inline constexpr std::uint8_t detached = 23;
}  // namespace shell_op

// Thread-safety: handle() and drop_viewer() may be called from any thread.
// Destroying it closes every shell.
class ShellSessions {
public:
    // `access` has to outlive it.
    ShellSessions(ShellConfig config, const Access& access);
    ~ShellSessions();
    ShellSessions(const ShellSessions&) = delete;
    ShellSessions& operator=(const ShellSessions&) = delete;
    ShellSessions(ShellSessions&&) = delete;
    ShellSessions& operator=(ShellSessions&&) = delete;

    // The relay connection's viewers. Disconnect before destroying the hub:
    // it returns once nothing uses it any more, and every shell is without
    // its viewer.
    void connect(ViewerHub& hub);
    void disconnect();

    // A message the hub opened for this viewer.
    void handle(std::uint64_t viewer, ChannelMessage message);

    // What it goes by from now on. One that isn't let any more ends.
    void follow(ShellConfig config);

    // The viewer stopped watching: its shells go on without it, or are
    // closed with everything they started if they aren't to be kept.
    void drop_viewer(std::uint64_t viewer);

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

}  // namespace hawk::service
