#include "waiting.hpp"

#include "statement.hpp"

#include <glaze/glaze.hpp>

#include <algorithm>
#include <format>
#include <ranges>

template <>
struct glz::meta<hawk::service::ScriptMailbox::Key> {
    using T                     = hawk::service::ScriptMailbox::Key;
    static constexpr auto value = object("pair", &T::pair, "made", &T::made, "replaced", &T::replaced);
};

template <>
struct glz::meta<hawk::service::ScriptMailbox::Kept> {
    using T                     = hawk::service::ScriptMailbox::Kept;
    static constexpr auto value = object("keys", &T::keys, "taken", &T::taken);
};

namespace hawk::service {

namespace {

constexpr std::string_view kMailbox = "hawk-mailbox-v1";
constexpr std::string_view kWaiting = "hawk-waiting-v1";

constexpr std::int64_t kDay = 24LL * 60 * 60 * 1000;
// A key is for this long, and kept until the last script sealed for it has
// had its last day.
constexpr std::int64_t kKeyFor = 7 * kDay;
constexpr std::int64_t kKeptAfter = 8 * kDay;
// How far ahead a key's time may be. One from later is from when the clock
// was wrong.
constexpr std::int64_t kAhead = 5LL * 60 * 1000;

[[nodiscard]] std::string name_of(const ScriptOrder& order) {
    return order.viewer + " " + order.run;
}

[[nodiscard]] std::optional<crypto::ExchangeKey> pair_of(const ScriptMailbox::Key& key) {
    const auto pair = crypto::base64_decode(key.pair);
    return pair.has_value() ? crypto::ExchangeKey::restore(*pair) : std::nullopt;
}

}  // namespace

std::string said_sender(const LeftScript& left) {
    const auto fields = parse_statement(left.order.statement, kWaiting);
    return fields.has_value() ? std::string(field(*fields, "viewer")) : std::string{};
}

std::optional<ScriptOrder> read_order(std::string_view machine, const LeftScript& left,
                                      std::span<const std::byte> sealed) {
    const auto fields = parse_statement(left.order.statement, kWaiting);
    if (!fields.has_value() || fields->size() != 6 || field(*fields, "machine") != machine ||
        field(*fields, "run") != left.run || field(*fields, "hash") != crypto::base64_encode(crypto::sha256(sealed))) {
        return std::nullopt;
    }
    const auto viewer = public_key_field(*fields, "viewer");
    const auto issued = parse_int(field(*fields, "issued"));
    const auto not_after = parse_int(field(*fields, "not_after"));
    if (!viewer.has_value() || !issued.has_value() || !not_after.has_value() || !verify(*viewer, left.order)) {
        return std::nullopt;
    }
    return ScriptOrder{.viewer = std::string(field(*fields, "viewer")),
                       .run = left.run,
                       .issued = *issued,
                       .not_after = *not_after};
}

std::string mailbox_statement(std::string_view machine, std::span<const std::byte> key,
                              const std::vector<std::string>& languages, std::int64_t now) {
    std::string scripts;
    if (!key.empty()) {
        for (const auto& language : languages) {
            scripts += (scripts.empty() ? "" : ",") + language;
        }
    }
    return std::format("{}\nmachine={}\nkey={}\nscripts={}\nissued={}", kMailbox, machine, crypto::base64_encode(key),
                       scripts, now);
}

ScriptMailbox ScriptMailbox::parse(std::string_view json) {
    ScriptMailbox mailbox;
    if (glz::read<glz::opts{.error_on_unknown_keys = false}>(mailbox.kept_, json)) {
        mailbox.kept_ = {};
    }
    return mailbox;
}

std::string ScriptMailbox::json() const {
    return glz::write_json(kept_).value_or("{}");
}

crypto::Bytes ScriptMailbox::current(std::int64_t now, bool& changed) {
    auto&      keys = kept_.keys;
    const auto gone = std::erase_if(
        keys, [now](const Key& key) { return key.replaced.has_value() && now - *key.replaced >= kKeptAfter; });
    const auto forgotten =
        std::erase_if(kept_.taken, [now](const auto& it) { return now / 1000 - kKeptAfter / 1000 >= it.second; });
    changed = gone > 0 || forgotten > 0;
    if (!keys.empty()) {
        const Key& last = keys.back();
        const auto age = now - last.made + kAhead;
        if (!last.replaced.has_value() && age >= 0 && age < kKeyFor) {
            if (const auto pair = pair_of(last); pair.has_value()) {
                return pair->public_key();
            }
        }
    }
    const auto made = crypto::ExchangeKey::generate();
    const auto pair = made.has_value() ? made->save() : std::nullopt;
    if (!pair.has_value()) {
        return {};
    }
    for (Key& key : keys) {
        key.replaced = key.replaced.value_or(now);
    }
    keys.push_back({.pair = crypto::base64_encode(*pair), .made = now, .replaced = std::nullopt});
    changed = true;
    return made->public_key();
}

std::optional<ScriptMailbox::Opened> ScriptMailbox::open(std::string_view machine, const ScriptOrder& order,
                                                         std::span<const std::byte> sealed) const {
    using namespace std::string_view_literals;
    if (sealed.size() < crypto::public_key_size + crypto::gcm_iv_size + crypto::gcm_tag_size) {
        return std::nullopt;
    }
    const auto one_off = sealed.first(crypto::public_key_size);
    const auto iv = sealed.subspan(crypto::public_key_size, crypto::gcm_iv_size);
    const auto rest = sealed.subspan(crypto::public_key_size + crypto::gcm_iv_size);
    std::string bound(kWaiting);
    bound.append("\0"sv).append(machine).append("\0"sv).append(order.viewer).append("\0"sv).append(order.run);
    for (const Key& key : std::views::reverse(kept_.keys)) {
        const auto pair = pair_of(key);
        const auto shared = pair.has_value() ? pair->agree(one_off) : std::nullopt;
        if (!shared.has_value()) {
            continue;
        }
        crypto::Bytes both(one_off.begin(), one_off.end());
        both.insert(both.end(), pair->public_key().begin(), pair->public_key().end());
        const auto agreed = crypto::AesGcm::create(
            crypto::hkdf_sha256(*shared, crypto::sha256(both), kWaiting, crypto::aes_key_size));
        const auto plain =
            agreed.has_value() ? agreed->decrypt(iv, rest, std::as_bytes(std::span(bound))) : std::nullopt;
        if (!plain.has_value()) {
            continue;
        }
        // How long the header is (4 bytes, big endian), the header, the script.
        if (plain->size() < 4) {
            return std::nullopt;
        }
        std::size_t length = 0;
        for (std::size_t i = 0; i < 4; ++i) {
            length = length << 8 | std::to_integer<std::size_t>((*plain)[i]);
        }
        if (length > plain->size() - 4) {
            return std::nullopt;
        }
        const std::string_view text(reinterpret_cast<const char*>(plain->data()) + 4, plain->size() - 4);
        return Opened{.header = std::string(text.substr(0, length)), .script = std::string(text.substr(length))};
    }
    return std::nullopt;
}

bool ScriptMailbox::was_taken(const ScriptOrder& order) const {
    return kept_.taken.contains(name_of(order));
}

void ScriptMailbox::take(const ScriptOrder& order) {
    kept_.taken[name_of(order)] = order.not_after;
}

}  // namespace hawk::service
