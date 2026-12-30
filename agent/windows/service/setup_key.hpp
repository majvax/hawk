#pragma once

#include "crypto.hpp"
#include "statement.hpp"

#include <cstdint>
#include <expected>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace hawk::service {

// The enrolment key that a setup file for many machines has where another has
// its one-time code: `hawk-key-1.FLEET.FIRST.KEY`, with the top fleet's id, the
// SHA-256 of its first change, and X || Y || d of a P-256 key, in URL-safe
// base64. client/src/enrollment.rs has the same.
class SetupKey {
public:
    // Whether it's one, and not a code. It may still be damaged.
    [[nodiscard]] static bool                    is(std::string_view text);
    [[nodiscard]] static std::optional<SetupKey> parse(std::string_view text);

    [[nodiscard]] const std::string& fleet() const noexcept { return fleet_; }
    // The public half, base64: what the fleet's list has.
    [[nodiscard]] const std::string& public_key() const noexcept { return public_key_; }
    // Whether that's the first change of the fleet it's for.
    [[nodiscard]] bool is_for(const SignedStatement& first) const;
    // Base64; empty if it can't.
    [[nodiscard]] std::string sign(std::span<const std::byte> message) const;

    // The change that adds a machine: this one, by the id the relay gives it,
    // with its own public key (base64). `list` is its fleet's, from the start.
    // `now` is the relay's: a PC that was just set up may not know the time.
    // Or why not.
    [[nodiscard]] std::expected<SignedStatement, std::string> join(const std::vector<SignedStatement>& list,
                                                                   std::string_view id, std::string_view machine,
                                                                   std::int64_t now) const;

private:
    SetupKey(std::string fleet, crypto::Bytes first, crypto::SigningKey key)
        : fleet_(std::move(fleet)), first_(std::move(first)), key_(std::move(key)),
          public_key_(crypto::base64_encode(key_.public_key())) {}

    std::string        fleet_;
    crypto::Bytes      first_;
    crypto::SigningKey key_;
    std::string        public_key_;
};

}  // namespace hawk::service
