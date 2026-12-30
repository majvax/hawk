#include "setup_key.hpp"

#include "fleet.hpp"

#include <algorithm>
#include <array>
#include <span>
#include <utility>

namespace hawk::service {

namespace {

constexpr std::string_view kPrefix = "hawk-key-1.";
constexpr std::string_view kAnother = "the fleet the relay named doesn't match the setup file, so it isn't trusted";
constexpr std::string_view kOver =
    "this setup file adds no more machines: it has added as many as it's for, is over, or was stopped";

[[nodiscard]] std::optional<crypto::Bytes> base64_url_decode(std::string_view text) {
    if (text.empty() || text.find_first_of("+/=\r\n ") != std::string_view::npos) {
        return std::nullopt;
    }
    std::string plain(text);
    std::ranges::replace(plain, '-', '+');
    std::ranges::replace(plain, '_', '/');
    plain.append((4 - plain.size() % 4) % 4, '=');
    return crypto::base64_decode(plain);
}

}  // namespace

bool SetupKey::is(std::string_view text) {
    return text.starts_with(kPrefix);
}

std::optional<SetupKey> SetupKey::parse(std::string_view text) {
    if (!is(text)) {
        return std::nullopt;
    }
    text.remove_prefix(kPrefix.size());
    std::array<std::string_view, 3> parts;
    for (std::size_t at = 0; at < parts.size(); ++at) {
        const auto dot = text.find('.');
        if ((dot == std::string_view::npos) != (at + 1 == parts.size())) {
            return std::nullopt;
        }
        parts[at] = text.substr(0, dot);
        text.remove_prefix(std::min(text.size(), parts[at].size() + 1));
    }
    auto first = base64_url_decode(parts[1]);
    auto saved = base64_url_decode(parts[2]);
    if (parts[0].empty() || !first.has_value() || first->size() != crypto::sha256_size || !saved.has_value()) {
        return std::nullopt;
    }
    auto key = crypto::SigningKey::restore(*saved);
    if (!key.has_value()) {
        return std::nullopt;
    }
    return SetupKey(std::string(parts[0]), std::move(*first), std::move(*key));
}

bool SetupKey::is_for(const SignedStatement& first) const {
    return crypto::equal(crypto::sha256(crypto::as_bytes(first.statement)), first_);
}

std::string SetupKey::sign(std::span<const std::byte> message) const {
    const auto signature = key_.sign(message);
    return signature.has_value() ? crypto::base64_encode(*signature) : std::string{};
}

std::expected<SignedStatement, std::string> SetupKey::join(const std::vector<SignedStatement>& list,
                                                           std::string_view id, std::string_view machine,
                                                           std::int64_t now) const {
    if (list.empty() || !is_for(list.front())) {
        return std::unexpected(std::string(kAnother));
    }
    auto fleet = Fleet::start(list.front());
    if (!fleet.has_value()) {
        return std::unexpected(std::string(kAnother));
    }
    for (const auto& change : std::span(list).subspan(1)) {
        if (!fleet->add(change).has_value()) {
            return std::unexpected(std::string(kAnother));
        }
    }
    const auto* here = fleet->working_key(public_key_, std::max(now, fleet->time));
    if (here == nullptr) {
        return std::unexpected(std::string(kOver));
    }
    SignedStatement change{
        .statement = fleet->next(public_key_, now, "add-machine", {{"id", id}, {"key", machine}, {"into", here->into}}),
        .signature = {},
    };
    change.signature = sign(crypto::as_bytes(change.statement));
    if (!fleet->add(change).has_value()) {
        return std::unexpected(std::string(kAnother));
    }
    return change;
}

}  // namespace hawk::service
