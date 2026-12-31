#pragma once

#include "e2e.hpp"

#include <cstdint>
#include <memory>

// Signing in to one of the PC's accounts, or its domain's, with its password:
// for those who may use any that they know the password of
// (`terminal.open@password`, and the same for files and scripts). It counts for
// that viewer until they leave: what they ask for as `account:NAME` is then
// theirs to ask. The password isn't kept, only what Windows gave for it, with
// which that account also reaches what's its own on the network.
//
// Both on the shells' channel and on the files', end-to-end encrypted:
//
//   viewer -> machine                    machine -> viewer
//   sign_in {id, account} + password     signed_in {id, account, problem?}
//
// The answer has the account by the name to ask for it with. agent/linux's
// sign_in.rs does the same: change them together.
namespace hawk::service {

namespace sign_in_op {
inline constexpr std::uint8_t sign_in = 64;
inline constexpr std::uint8_t signed_in = 65;
}  // namespace sign_in_op

// Wrong passwords are counted for as long as it's there, whatever the
// connection.
//
// Thread-safety: everything may be called from any thread.
class SignIns {
public:
    enum class Channel : unsigned char { shell, file };

    SignIns();
    ~SignIns();
    SignIns(const SignIns&) = delete;
    SignIns& operator=(const SignIns&) = delete;
    SignIns(SignIns&&) = delete;
    SignIns& operator=(SignIns&&) = delete;

    // The relay connection's viewers. Disconnect before destroying the hub: it
    // returns once nothing uses it any more.
    void connect(ViewerHub& hub);
    void disconnect();

    // A `sign_in` the hub opened for this viewer. The answer takes a moment.
    void handle(std::uint64_t viewer, Channel channel, ChannelMessage message);

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

}  // namespace hawk::service
