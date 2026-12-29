#pragma once

#include "crypto.hpp"

#include <charconv>
#include <cstdint>
#include <map>
#include <optional>
#include <span>
#include <string>
#include <string_view>

// Reading what accounts sign (client/src/statement.rs): a context line,
// then key=value lines.
namespace hawk::service {

// A statement and its signature, as the relay passes them on.
struct SignedStatement {
    std::string statement;
    std::string signature;  // base64 r || s
};

[[nodiscard]] inline std::optional<std::int64_t> parse_int(std::string_view text) {
    std::int64_t value = 0;
    const auto [end, error] = std::from_chars(text.data(), text.data() + text.size(), value);
    if (error != std::errc{} || end != text.data() + text.size()) {
        return std::nullopt;
    }
    return value;
}

// The fields of a statement with this context: key=value lines after the
// context line. nullopt for another context, a malformed line or a key
// that appears twice.
using Fields = std::map<std::string, std::string, std::less<>>;

[[nodiscard]] inline std::optional<Fields> parse_statement(std::string_view text, std::string_view context) {
    Fields fields;
    bool   first = true;
    while (true) {
        const auto newline = text.find('\n');
        const auto line = text.substr(0, newline);
        if (first) {
            if (line != context) {
                return std::nullopt;
            }
            first = false;
        } else {
            const auto equals = line.find('=');
            if (equals == std::string_view::npos ||
                !fields.emplace(std::string(line.substr(0, equals)), std::string(line.substr(equals + 1))).second) {
                return std::nullopt;
            }
        }
        if (newline == std::string_view::npos) {
            return fields;
        }
        text.remove_prefix(newline + 1);
    }
}

[[nodiscard]] inline std::string_view field(const Fields& fields, std::string_view key) {
    const auto found = fields.find(key);
    return found == fields.end() ? std::string_view{} : std::string_view(found->second);
}

[[nodiscard]] inline std::optional<crypto::Bytes> public_key_field(const Fields& fields, std::string_view key) {
    auto decoded = crypto::base64_decode(field(fields, key));
    if (!decoded.has_value() || !crypto::is_public_key(*decoded)) {
        return std::nullopt;
    }
    return decoded;
}

// True when `signed_statement` carries a valid signature by `public_key`.
[[nodiscard]] inline bool verify(std::span<const std::byte> public_key, const SignedStatement& signed_statement) {
    const auto signature = crypto::base64_decode(signed_statement.signature);
    return signature.has_value() &&
           crypto::ecdsa_verify(public_key, crypto::as_bytes(signed_statement.statement), *signature);
}

}  // namespace hawk::service
