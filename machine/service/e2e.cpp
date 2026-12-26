#include "e2e.hpp"

#include "clipboard_images.hpp"
#include "win_util.hpp"

#include <glaze/glaze.hpp>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <charconv>
#include <cmath>
#include <cstring>
#include <cstdint>
#include <filesystem>
#include <format>
#include <fstream>
#include <iterator>
#include <map>
#include <mutex>
#include <set>
#include <system_error>
#include <utility>

namespace hawk::service {

namespace {

namespace fs = std::filesystem;

const fs::path kDataDirectory = R"(C:\ProgramData\HawkService)";
const fs::path kOwnerKeyPath = kDataDirectory / "owner-key.txt";
const fs::path kAccessStatePath = kDataDirectory / "access-state.txt";

constexpr std::string_view kJoinContext = "hawk-join-v1";
constexpr std::string_view kGrantContext = "hawk-grant-v1";
constexpr std::string_view kRevokeContext = "hawk-revoke-v1";
constexpr std::string_view kAcceptContext = "hawk-accept-v1";
constexpr std::string_view kStreamKeyAad = "hawk-stream-key-v1";
constexpr std::string_view kInputAad = "hawk-input-v1";
constexpr std::string_view kClipboardAad = "hawk-clipboard-v1";
// Clipboard pictures: the image channel either way, and a viewer's chunks
// of one to paste, sealed apart so the relay can hold those to control.
constexpr std::string_view kClipboardImageAad = "hawk-clipboard-image-v1";
constexpr std::string_view kClipboardImagePutAad = "hawk-clipboard-image-put-v1";
// The image channel's answers, sealed on the reply key with clipboard text.
constexpr std::string_view kClipboardImageReplyAad = "hawk-clipboard-image-reply-v1";
constexpr std::string_view kFileAad = "hawk-file-v1";
constexpr std::string_view kShellAad = "hawk-shell-v1";
constexpr std::string_view kMetricsAad = "hawk-metrics-v1";
constexpr std::string_view kPowerAad = "hawk-power-v1";
// Asking for the device list and choosing a device are sealed apart, so
// the relay can't pass one off as the other.
constexpr std::string_view kAudioListAad = "hawk-audio-list-v1";
constexpr std::string_view kAudioSelectAad = "hawk-audio-select-v1";
constexpr std::string_view kAudioAad = "hawk-audio-v1";
// Likewise reading the config and changing it.
constexpr std::string_view kConfigGetAad = "hawk-config-get-v1";
constexpr std::string_view kConfigSetAad = "hawk-config-set-v1";
constexpr std::string_view kConfigAad = "hawk-config-v1";
constexpr std::string_view kQualityAad = "hawk-quality-v1";
constexpr std::string_view kDisplayAad = "hawk-display-v1";
// Ctrl+Alt+Del, and the machine's answer to it on the reply key.
constexpr std::string_view kSasAad = "hawk-sas-v1";
// A process to end, and the machine's answer to it on the reply key.
constexpr std::string_view kEndProcessAad = "hawk-end-process-v1";
// A file- or shell-channel plaintext: op, header length (u16, big-endian),
// the JSON header, then bytes.
constexpr std::size_t kChannelPreamble = 3;

// The first byte of a sealed clipboard message; UTF-8 text follows it.
// Viewer to machine: set (with text) or get (without). Machine to viewer:
// text (answering a get) or push (a copy on the machine, sync mode).
constexpr std::byte kClipboardSet{1};
constexpr std::byte kClipboardGet{2};
constexpr std::byte kClipboardText{3};
constexpr std::byte kClipboardPush{4};

// The first byte of the answer to a Ctrl+Alt+Del: pressed, or not (with why,
// in UTF-8, after it). Must match SAS_SENT and SAS_FAILED in
// dashboard/src/security/e2e.ts.
constexpr std::byte kSasSent{1};
constexpr std::byte kSasFailed{2};
// The longest reason sent with it; the relay drops a longer answer
// (MAX_SEALED_SAS_REPLY_LEN).
constexpr std::size_t kMaxSasError = 512;

// The first byte of the answer to a process to end: ended, or not; a JSON
// saying which, and why not, after it. Must match END_PROCESS_ENDED and
// END_PROCESS_FAILED in dashboard/src/security/e2e.ts.
constexpr std::byte kEndProcessEnded{1};
constexpr std::byte kEndProcessFailed{2};
// The longest JSON sent with it; the relay drops a longer answer
// (MAX_SEALED_END_PROCESS_REPLY_LEN). Name and reason are cut to fit.
constexpr std::size_t kMaxEndProcessReply = 1024;
constexpr std::size_t kMaxEndProcessName = 255;
constexpr std::size_t kMaxEndProcessError = 512;

// A single-view grant still admits its viewer this long after their
// viewing ends, so a dashboard that dropped and reconnects isn't refused.
// Mirrors the relay's SINGLE_VIEW_GRACE.
constexpr std::int64_t kSingleViewGraceSeconds = 60;
// Beyond this a wheel event is a bug or an attempt to spin the remote page.
constexpr std::int32_t kMaxWheel = 1200;
// More keys than a person can hold; caps what a viewer can make us track.
constexpr std::size_t kMaxHeld = 32;

constexpr std::byte   kFrameKindEncrypted{0x02};
constexpr std::byte   kFrameKeyframeFlag{0x01};
// The frame is an Opus packet, not video; see dashboard/src/security/e2e.ts.
constexpr std::byte   kFrameAudioFlag{0x02};
constexpr std::size_t kFrameAadSize = 14;  // kind, flags, timestamp, key id

[[nodiscard]] std::int64_t unix_seconds() {
    return std::chrono::duration_cast<std::chrono::seconds>(std::chrono::system_clock::now().time_since_epoch())
        .count();
}

[[nodiscard]] std::optional<std::int64_t> parse_int(std::string_view text) {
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

[[nodiscard]] std::optional<Fields> parse_statement(std::string_view text, std::string_view context) {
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

[[nodiscard]] std::string_view field(const Fields& fields, std::string_view key) {
    const auto found = fields.find(key);
    return found == fields.end() ? std::string_view{} : std::string_view(found->second);
}

[[nodiscard]] std::optional<crypto::Bytes> public_key_field(const Fields& fields, std::string_view key) {
    auto decoded = crypto::base64_decode(field(fields, key));
    if (!decoded.has_value() || !crypto::is_public_key(*decoded)) {
        return std::nullopt;
    }
    return decoded;
}

// True when `signed_statement` carries a valid signature by `public_key`.
[[nodiscard]] bool verify(std::span<const std::byte> public_key, const SignedStatement& signed_statement) {
    const auto signature = crypto::base64_decode(signed_statement.signature);
    return signature.has_value() &&
           crypto::ecdsa_verify(public_key, crypto::as_bytes(signed_statement.statement), *signature);
}

[[nodiscard]] std::optional<std::string> read_file(const fs::path& path) {
    auto contents = win::read_protected_file(path);
    if (!contents.has_value()) {
        spdlog::error("e2e: ignoring {}: {}", path.string(), contents.error());
        return std::nullopt;
    }
    return *std::move(contents);
}

// Writes to a temporary file and renames it over the old one, so a crash
// mid-write never leaves half a file behind.
[[nodiscard]] bool write_file(const fs::path& path, std::string_view contents) {
    std::error_code error;
    fs::create_directories(kDataDirectory, error);
    const auto temporary = fs::path(path).concat(".tmp");
    {
        std::ofstream file(temporary, std::ios::binary | std::ios::trunc);
        file << contents;
        if (!file) {
            return false;
        }
    }
    fs::rename(temporary, path, error);
    return !error;
}

[[nodiscard]] std::string canonical_code(std::string_view code) {
    std::string canonical;
    for (const char c : code) {
        if (std::isalnum(static_cast<unsigned char>(c)) == 0) {
            continue;
        }
        char upper = static_cast<char>(std::toupper(static_cast<unsigned char>(c)));
        if (upper == 'O') {
            upper = '0';
        } else if (upper == 'I' || upper == 'L') {
            upper = '1';
        }
        canonical.push_back(upper);
    }
    return canonical;
}

// What the owner's signatures have said so far, kept across restarts so a
// relay can't replay an old grant after a newer one, or after a revocation.
struct AccessState {
    std::map<std::string, std::int64_t, std::less<>> latest_grant;  // viewer key -> newest grant's issued (ms)
    std::map<std::string, std::int64_t, std::less<>> revoked;       // viewer key -> newest revocation's issued (ms)
    std::map<std::string, std::int64_t, std::less<>> used;          // single-view grant id -> when used (s)

    static AccessState load() {
        AccessState state;
        const auto  contents = read_file(kAccessStatePath);
        if (!contents.has_value()) {
            return state;
        }
        std::string_view rest = *contents;
        while (!rest.empty()) {
            const auto newline = rest.find('\n');
            const auto line = rest.substr(0, newline);
            rest = newline == std::string_view::npos ? std::string_view{} : rest.substr(newline + 1);
            const auto first = line.find(' ');
            const auto second = line.rfind(' ');
            if (first == std::string_view::npos || second == first) {
                continue;
            }
            const auto kind = line.substr(0, first);
            const auto key = std::string(line.substr(first + 1, second - first - 1));
            const auto value = parse_int(line.substr(second + 1));
            if (!value.has_value()) {
                continue;
            }
            if (kind == "grant") {
                state.latest_grant[key] = *value;
            } else if (kind == "revoked") {
                state.revoked[key] = *value;
            } else if (kind == "used") {
                state.used[key] = *value;
            }
        }
        return state;
    }

    void save() const {
        std::string contents;
        for (const auto& [key, value] : latest_grant) {
            contents += std::format("grant {} {}\n", key, value);
        }
        for (const auto& [key, value] : revoked) {
            contents += std::format("revoked {} {}\n", key, value);
        }
        for (const auto& [key, value] : used) {
            contents += std::format("used {} {}\n", key, value);
        }
        if (!write_file(kAccessStatePath, contents)) {
            spdlog::error("e2e: saving {} failed", kAccessStatePath.string());
        }
    }

    [[nodiscard]] std::int64_t get(const std::map<std::string, std::int64_t, std::less<>>& map,
                                   std::string_view key) const {
        const auto found = map.find(key);
        return found == map.end() ? 0 : found->second;
    }
};

// One input event as the dashboard seals it (protocol.ts InputEvent).
struct InputMessage {
    std::string  kind;  // "mouse_move", "mouse_button", "wheel", "key", "text", "chord"
    double       x = 0.0;
    double       y = 0.0;
    std::string  button;
    bool         down = false;
    std::int32_t dx = 0;
    std::int32_t dy = 0;
    std::string  code;
    std::string  text;
    std::uint32_t modifiers = 0;  // chord: ipc::modifier_* bits
    std::string  display;  // mouse_*, wheel: the one it was aimed at
};

struct AcceptMessage {
    std::string   type = "viewer_accept";
    std::uint64_t viewer = 0;
    std::string   statement;
    std::string   signature;
    std::string   wrapped_key;
    // What this viewer may do with the clipboard: "off", "pull" or "sync".
    // For the dashboard to show the right buttons; the machine checks for
    // itself on every request.
    std::string clipboard;
    // Whether this viewer may send and fetch files. Likewise only a hint.
    bool files = false;
    // Whether it may read the machine's analytics. Likewise.
    bool analytics = false;
    // Whether it may open shells. Likewise.
    bool shell = false;
    // Whether pictures go with its clipboard. Likewise.
    bool clipboard_images = false;
};

struct RejectMessage {
    std::string   type = "viewer_reject";
    std::uint64_t viewer = 0;
    std::string   reason;
};

struct StreamKeyMessage {
    std::string   type = "stream_key";
    std::uint64_t viewer = 0;
    std::string   wrapped_key;
};

struct ClipboardMessage {
    std::string   type = "clipboard";
    std::uint64_t viewer = 0;
    std::string   sealed;
};

// A sealed file- or shell-channel message for one viewer; `type` says which.
struct ChannelOutMessage {
    std::string   type;
    std::uint64_t viewer = 0;
    std::string   sealed;
};

// A viewer's process to end, once opened: which one.
struct EndProcessBody {
    std::uint32_t pid = 0;
    std::int64_t  started = 0;  // unix milliseconds
};

// The machine's answer to it, after the status byte.
struct EndProcessReply {
    std::uint32_t pid = 0;
    std::int64_t  started = 0;
    std::string   name;
    std::string   error;
};

}  // namespace

}  // namespace hawk::service

template <>
struct glz::meta<hawk::service::InputMessage> {
    using T                     = hawk::service::InputMessage;
    static constexpr auto value = object("kind", &T::kind, "x", &T::x, "y", &T::y, "button", &T::button, "down",
                                         &T::down, "dx", &T::dx, "dy", &T::dy, "code", &T::code,
                                         "text", &T::text, "modifiers", &T::modifiers, "display",
                                         &T::display);
};

template <>
struct glz::meta<hawk::service::AcceptMessage> {
    using T                     = hawk::service::AcceptMessage;
    static constexpr auto value = object("type", &T::type, "viewer", &T::viewer, "statement", &T::statement,
                                         "signature", &T::signature, "wrapped_key", &T::wrapped_key, "clipboard", &T::clipboard,
                                         "files", &T::files, "shell", &T::shell, "analytics", &T::analytics,
                                         "clipboard_images", &T::clipboard_images);
};

template <>
struct glz::meta<hawk::service::RejectMessage> {
    using T                     = hawk::service::RejectMessage;
    static constexpr auto value = object("type", &T::type, "viewer", &T::viewer, "reason", &T::reason);
};

template <>
struct glz::meta<hawk::service::StreamKeyMessage> {
    using T                     = hawk::service::StreamKeyMessage;
    static constexpr auto value = object("type", &T::type, "viewer", &T::viewer, "wrapped_key", &T::wrapped_key);
};

template <>
struct glz::meta<hawk::service::ClipboardMessage> {
    using T                     = hawk::service::ClipboardMessage;
    static constexpr auto value = object("type", &T::type, "viewer", &T::viewer, "sealed", &T::sealed);
};

template <>
struct glz::meta<hawk::service::ChannelOutMessage> {
    using T                     = hawk::service::ChannelOutMessage;
    static constexpr auto value = object("type", &T::type, "viewer", &T::viewer, "sealed", &T::sealed);
};

namespace hawk::service {

namespace {

template <typename Message>
[[nodiscard]] std::string to_json(const Message& message) {
    auto json = glz::write_json(message);
    return json.has_value() ? *json : std::string{};
}

// A held key or button, named so two viewers holding the same one compare
// equal: "button:left", "key:ShiftLeft".
[[nodiscard]] std::optional<std::string> held_name(const ipc::InputPacket& packet) {
    switch (static_cast<ipc::InputKind>(packet.kind)) {
        case ipc::InputKind::mouse_button:
            return std::format("button:{}", packet.button);
        case ipc::InputKind::key:
            return std::format("key:{}", packet.code.data());
        default:
            return std::nullopt;
    }
}

// The packet that lets go of a held key or button.
[[nodiscard]] ipc::InputPacket release_packet(std::string_view held) {
    ipc::InputPacket packet{};
    if (held.starts_with("button:")) {
        packet.kind = static_cast<std::uint8_t>(ipc::InputKind::mouse_button);
        packet.button = static_cast<std::uint8_t>(parse_int(held.substr(7)).value_or(0));
    } else {
        const auto code = held.substr(4);
        packet.kind = static_cast<std::uint8_t>(ipc::InputKind::key);
        std::ranges::copy(code.substr(0, packet.code.size() - 1), packet.code.begin());
    }
    packet.down = 0;
    return packet;
}

// The character at `i` in `text` and how many bytes it takes; nullopt
// unless it's well-formed UTF-8, without overlongs, surrogates or anything
// past U+10FFFF.
[[nodiscard]] std::optional<std::pair<char32_t, std::size_t>> next_code_point(std::string_view text, std::size_t i) {
    constexpr std::array<std::uint32_t, 5> kSmallest{0, 0, 0x80, 0x800, 0x10000};
    const auto                             lead = static_cast<unsigned char>(text[i]);
    std::size_t                            length = 0;
    std::uint32_t                          point = 0;
    if (lead < 0x80U) {
        return std::pair{static_cast<char32_t>(lead), std::size_t{1}};
    }
    if ((lead & 0xE0U) == 0xC0U) {
        length = 2;
        point = lead & 0x1FU;
    } else if ((lead & 0xF0U) == 0xE0U) {
        length = 3;
        point = lead & 0x0FU;
    } else if ((lead & 0xF8U) == 0xF0U) {
        length = 4;
        point = lead & 0x07U;
    } else {
        return std::nullopt;
    }
    if (i + length > text.size()) {
        return std::nullopt;
    }
    for (std::size_t k = 1; k < length; ++k) {
        const auto next = static_cast<unsigned char>(text[i + k]);
        if ((next & 0xC0U) != 0x80U) {
            return std::nullopt;
        }
        point = (point << 6U) | (next & 0x3FU);
    }
    if (point < kSmallest[length] || point > 0x10FFFFU || (point >= 0xD800U && point <= 0xDFFFU)) {
        return std::nullopt;
    }
    return std::pair{static_cast<char32_t>(point), length};
}

// True for well-formed UTF-8: what the clipboard is handed is text the
// machine can convert.
[[nodiscard]] bool is_utf8(std::string_view text) {
    for (std::size_t i = 0; i < text.size();) {
        const auto point = next_code_point(text, i);
        if (!point.has_value()) {
            return false;
        }
        i += point->second;
    }
    return true;
}

// Typed text as one packet: well-formed UTF-8 of at most max_text_units
// UTF-16 units, and characters only. A line break, a tab, Backspace and
// every other control are keys, sent as keys; text that holds one is
// refused rather than typed as something it isn't.
[[nodiscard]] std::optional<ipc::InputPacket> to_text_packet(std::string_view text) {
    ipc::InputPacket packet{};
    packet.kind = static_cast<std::uint8_t>(ipc::InputKind::text);
    std::array<char16_t, ipc::max_text_units> units{};
    std::size_t                               count = 0;
    for (std::size_t i = 0; i < text.size();) {
        const auto decoded = next_code_point(text, i);
        if (!decoded.has_value()) {
            return std::nullopt;
        }
        const auto [point, length] = *decoded;
        i += length;
        if (point < 0x20 || (point >= 0x7F && point <= 0x9F)) {
            return std::nullopt;
        }
        const std::size_t needed = point >= 0x10000 ? 2 : 1;
        if (count + needed > units.size()) {
            return std::nullopt;
        }
        if (needed == 2) {
            const char32_t offset = point - 0x10000;
            units.at(count++) = static_cast<char16_t>(0xD800 + (offset >> 10U));
            units.at(count++) = static_cast<char16_t>(0xDC00 + (offset & 0x3FFU));
        } else {
            units.at(count++) = static_cast<char16_t>(point);
        }
    }
    if (count == 0) {
        return std::nullopt;
    }
    packet.length = static_cast<std::uint8_t>(count);
    std::memcpy(packet.code.data(), units.data(), count * sizeof(char16_t));
    return packet;
}

// A shortcut by character: one character with a single UTF-16 unit (the
// machine looks up the key that types it), and modifiers that make it a
// shortcut, Ctrl, Alt or Win among them. Shift alone is just typing.
[[nodiscard]] std::optional<ipc::InputPacket> to_chord_packet(std::string_view text, std::uint32_t modifiers) {
    constexpr std::uint32_t kAll = 0U | ipc::modifier_ctrl | ipc::modifier_alt | ipc::modifier_shift | ipc::modifier_win;
    constexpr std::uint32_t kShortcut = 0U | ipc::modifier_ctrl | ipc::modifier_alt | ipc::modifier_win;
    if ((modifiers & ~kAll) != 0 || (modifiers & kShortcut) == 0) {
        return std::nullopt;
    }
    auto packet = to_text_packet(text);
    if (!packet.has_value() || packet->length != 1) {
        return std::nullopt;
    }
    packet->kind = static_cast<std::uint8_t>(ipc::InputKind::chord);
    packet->button = static_cast<std::uint8_t>(modifiers);
    return packet;
}

// A viewer's event, brought into range, as hawk-capture takes it; nullopt
// for anything that can't be made sense of.
[[nodiscard]] std::optional<ipc::InputPacket> to_packet(const InputMessage& event) {
    ipc::InputPacket packet{};
    if (event.kind == "mouse_move") {
        if (!std::isfinite(event.x) || !std::isfinite(event.y)) {
            return std::nullopt;
        }
        packet.kind = static_cast<std::uint8_t>(ipc::InputKind::mouse_move);
        packet.x = std::clamp(event.x, 0.0, 1.0);
        packet.y = std::clamp(event.y, 0.0, 1.0);
    } else if (event.kind == "mouse_button") {
        ipc::InputButton button{};
        if (event.button == "left") {
            button = ipc::InputButton::left;
        } else if (event.button == "right") {
            button = ipc::InputButton::right;
        } else if (event.button == "middle") {
            button = ipc::InputButton::middle;
        } else {
            return std::nullopt;
        }
        packet.kind = static_cast<std::uint8_t>(ipc::InputKind::mouse_button);
        packet.button = static_cast<std::uint8_t>(button);
        packet.down = event.down ? 1 : 0;
    } else if (event.kind == "wheel") {
        packet.kind = static_cast<std::uint8_t>(ipc::InputKind::wheel);
        packet.wheel_dx = std::clamp(event.dx, -kMaxWheel, kMaxWheel);
        packet.wheel_dy = std::clamp(event.dy, -kMaxWheel, kMaxWheel);
    } else if (event.kind == "key") {
        // The packet holds the name and its terminator. A longer name, or
        // one with anything but letters and digits, is no key on any
        // keyboard.
        const bool valid = !event.code.empty() && event.code.size() < packet.code.size() &&
                           std::ranges::all_of(event.code, [](char c) { return std::isalnum(static_cast<unsigned char>(c)) != 0; });
        if (!valid) {
            return std::nullopt;
        }
        packet.kind = static_cast<std::uint8_t>(ipc::InputKind::key);
        packet.down = event.down ? 1 : 0;
        std::ranges::copy(event.code, packet.code.begin());
    } else if (event.kind == "text") {
        return to_text_packet(event.text);
    } else if (event.kind == "chord") {
        return to_chord_packet(event.text, event.modifiers);
    } else {
        return std::nullopt;
    }
    return packet;
}

void put_u32_be(crypto::Bytes& out, std::uint32_t value) {
    for (int shift = 24; shift >= 0; shift -= 8) {
        out.push_back(static_cast<std::byte>((value >> shift) & 0xFFU));
    }
}

void put_u64_be(crypto::Bytes& out, std::uint64_t value) {
    for (int shift = 56; shift >= 0; shift -= 8) {
        out.push_back(static_cast<std::byte>((value >> shift) & 0xFFU));
    }
}

// A 12-byte GCM nonce from a counter: counter (big-endian) || 4 zeros.
[[nodiscard]] crypto::Bytes counter_nonce(std::uint64_t counter) {
    crypto::Bytes nonce;
    put_u64_be(nonce, counter);
    nonce.resize(crypto::gcm_iv_size);
    return nonce;
}


// The longest prefix of `text` within `limit` bytes that doesn't cut a
// character in half.
[[nodiscard]] std::string_view utf8_prefix(std::string_view text, std::size_t limit) {
    if (text.size() <= limit) {
        return text;
    }
    std::size_t end = limit;
    while (end > 0 && (static_cast<unsigned char>(text[end]) & 0xC0U) == 0x80U) {
        --end;
    }
    return text.substr(0, end);
}

struct StreamKey {
    std::uint32_t                 id = 0;
    crypto::Bytes                 raw;
    std::optional<crypto::AesGcm> cipher;
    std::uint64_t                 frames = 0;  // the nonce counter
};

[[nodiscard]] StreamKey new_stream_key(std::uint32_t id) {
    StreamKey key{.id = id, .raw = crypto::Bytes(crypto::aes_key_size), .cipher = std::nullopt, .frames = 0};
    crypto::random(key.raw);
    key.cipher = crypto::AesGcm::create(key.raw);
    return key;
}

struct Viewer {
    std::string                  viewer_key;  // base64 identity key
    std::string                  role;        // "owner", "control" or "view"
    std::string                  fingerprint;  // of viewer_key, for the log
    crypto::AesGcm               input_key;
    crypto::AesGcm               wrap_key;
    // Seals what the machine sends this viewer alone (clipboard text),
    // under nonces from its own counter.
    crypto::AesGcm               reply_key;
    std::uint64_t                reply_counter = 0;
    // The same for file data, which the relay queues apart from everything
    // else (and so may deliver out of order with it): a key and counter of
    // its own.
    crypto::AesGcm               file_key;
    std::uint64_t                file_counter = 0;
    // And shell output, likewise queued with file data.
    crypto::AesGcm               shell_key;
    std::uint64_t                shell_counter = 0;
    // And metrics, likewise.
    crypto::AesGcm               metrics_key;
    std::uint64_t                metrics_counter = 0;
    // And the output device list, likewise.
    crypto::AesGcm               audio_key;
    std::uint64_t                audio_counter = 0;
    // And the config, likewise.
    crypto::AesGcm               config_key;
    std::uint64_t                config_counter = 0;
    // And clipboard pictures, likewise.
    crypto::AesGcm               image_key;
    std::uint64_t                image_counter = 0;
    // Its dashboard said it takes pictures (an image-channel hello).
    bool                         takes_images = false;
    // Whether the owner's grant allows analytics (always, for the owner).
    bool                         analytics = false;
    // Shared by input and clipboard requests, which the dashboard numbers
    // from one counter.
    std::uint64_t                last_counter = 0;
    std::int64_t                 grant_issued = 0;  // 0 for the owner
    std::optional<std::int64_t>  not_after;         // unix seconds
    std::optional<std::string>   single_view_grant;
    std::set<std::string, std::less<>> held;
    bool                         sent_input = false;
    bool                         awaiting_clipboard = false;
    // Refused after it joined (revoked, expired): waits for the relay's
    // viewer_left to let go of its input, and gets nothing meanwhile.
    bool refused = false;
};

// What a grant lets a viewer do, once its signature and terms checked out.
struct Admission {
    std::string                 role;
    bool                        analytics = false;
    std::int64_t                grant_issued = 0;
    std::optional<std::int64_t> not_after;
    std::optional<std::string>  single_view_grant;
};

}  // namespace

std::string enroll_code_hash(std::string_view code) {
    return crypto::base64_encode(crypto::sha256(crypto::as_bytes(canonical_code(code))));
}

crypto::Sha256Digest enroll_binding(std::string_view code, std::string_view context,
                                    std::span<const std::byte> public_key) {
    const auto key = crypto::hkdf_sha256(crypto::as_bytes(canonical_code(code)), {}, "hawk-enroll-v1", 32);
    auto       message = crypto::as_bytes(context);
    message.push_back(std::byte{0});
    message.insert(message.end(), public_key.begin(), public_key.end());
    return crypto::hmac_sha256(key, message);
}

std::string fingerprint(std::span<const std::byte> public_key) {
    const auto  digest = crypto::sha256(public_key);
    std::string text;
    for (std::size_t i = 0; i < 16; ++i) {
        if (i > 0 && i % 2 == 0) {
            text += ' ';
        }
        text += std::format("{:02X}", std::to_integer<unsigned>(digest[i]));
    }
    return text;
}

std::optional<crypto::Bytes> load_owner_key() {
    const auto contents = read_file(kOwnerKeyPath);
    if (!contents.has_value()) {
        return std::nullopt;
    }
    auto text = std::string_view(*contents);
    while (!text.empty() && std::isspace(static_cast<unsigned char>(text.back())) != 0) {
        text.remove_suffix(1);
    }
    auto key = crypto::base64_decode(text);
    if (!key.has_value() || !crypto::is_public_key(*key)) {
        return std::nullopt;
    }
    return key;
}

bool save_owner_key(std::span<const std::byte> key) {
    return write_file(kOwnerKeyPath, crypto::base64_encode(key) + "\n");
}

struct ViewerHub::Impl {
    const MachineKey&            machine_key;
    std::string                  machine_id;
    std::optional<crypto::Bytes> owner_key;
    std::string                  owner_key_text;
    ClipboardConfig              clipboard;
    bool                         files_enabled = false;
    bool                         shell_enabled = false;
    bool                         metrics_enabled = false;
    Sender                       send;
    // Held from sealing a shell message to sending it: several threads send
    // them (one per shell, and the worker), and each viewer's counter only
    // goes up, so they have to leave in the order they were numbered. Not
    // the main lock, so a slow send never holds up sealing frames.
    std::mutex                   shell_send_mutex;
    // The same for clipboard pictures: the relay thread answers a paste
    // while ClipboardImages' worker sends chunks.
    std::mutex                   image_send_mutex;

    std::mutex                       mutex;
    AccessState                      state = AccessState::load();
    std::map<std::uint64_t, Viewer>  viewers;
    StreamKey                        stream = new_stream_key(1);
    std::chrono::steady_clock::time_point last_expiry_check{};

    Impl(const MachineKey& key, std::string id, std::optional<crypto::Bytes> owner, const MachineConfig& config,
         Sender sender)
        : machine_key(key),
          machine_id(std::move(id)),
          owner_key(std::move(owner)),
          owner_key_text(owner_key.has_value() ? crypto::base64_encode(*owner_key) : std::string{}),
          clipboard(config.clipboard),
          files_enabled(config.files.enabled),
          shell_enabled(config.shell.enabled),
          metrics_enabled(config.metrics.enabled),
          send(std::move(sender)) {}

    // What each role may do. Not a ladder: dev has a shell and files but
    // neither the screen nor input. Asked by capability, never by rank.
    [[nodiscard]] static bool can_view(const Viewer& viewer) {
        return viewer.role == "owner" || viewer.role == "control" || viewer.role == "view";
    }
    [[nodiscard]] static bool can_control(const Viewer& viewer) {
        return viewer.role == "owner" || viewer.role == "control";
    }

    // A write to the machine's disk is a write: control, dev or owner.
    [[nodiscard]] bool may_use_files(const Viewer& viewer) const {
        return files_enabled && !viewer.refused &&
               (viewer.role == "owner" || viewer.role == "control" || viewer.role == "dev");
    }

    [[nodiscard]] bool may_use_shell(const Viewer& viewer) const {
        return shell_enabled && !viewer.refused && (viewer.role == "owner" || viewer.role == "dev");
    }

    // Ending a process: what control reaches through Task Manager, and dev
    // through its shell, anyway; the owner too.
    [[nodiscard]] static bool may_end_processes(const Viewer& viewer) {
        return !viewer.refused &&
               (viewer.role == "owner" || viewer.role == "control" || viewer.role == "dev");
    }

    // Read-only, and only what the owner allowed: not part of any role.
    [[nodiscard]] bool may_use_metrics(const Viewer& viewer) const {
        return metrics_enabled && !viewer.refused && viewer.analytics;
    }

    // Restarting or signing out takes the machine from whoever sits at it:
    // control or owner, as with input.
    [[nodiscard]] static bool may_use_power(const Viewer& viewer) {
        return !viewer.refused && can_control(viewer);
    }

    // The machine's config: control reads it, only the owner changes it.
    // It's the machine's own rules for everyone it's shared with.
    [[nodiscard]] static bool may_read_config(const Viewer& viewer) {
        return !viewer.refused && can_control(viewer);
    }
    [[nodiscard]] static bool may_change_config(const Viewer& viewer) {
        return !viewer.refused && viewer.role == "owner";
    }

    [[nodiscard]] bool may_set_clipboard(const Viewer& viewer) const {
        return clipboard.mode != ClipboardMode::off && can_control(viewer);
    }

    [[nodiscard]] bool may_read_clipboard(const Viewer& viewer) const {
        return clipboard.mode != ClipboardMode::off &&
               (can_control(viewer) || (viewer.role == "view" && clipboard.view_pull));
    }

    // Pictures go wherever text may, while the config allows them.
    [[nodiscard]] bool may_use_images(const Viewer& viewer) const {
        return clipboard.images && !viewer.refused && may_read_clipboard(viewer);
    }

    // op || u16 header length || header || data.
    [[nodiscard]] static crypto::Bytes channel_plaintext(const ChannelMessage& message) {
        crypto::Bytes plain;
        plain.reserve(kChannelPreamble + message.header.size() + message.data.size());
        plain.push_back(std::byte{message.op});
        plain.push_back(static_cast<std::byte>(message.header.size() >> 8U));
        plain.push_back(static_cast<std::byte>(message.header.size() & 0xFFU));
        const auto header = std::as_bytes(std::span(message.header));
        plain.insert(plain.end(), header.begin(), header.end());
        plain.insert(plain.end(), message.data.begin(), message.data.end());
        return plain;
    }

    [[nodiscard]] static std::optional<ChannelMessage> parse_channel(const crypto::Bytes& plain) {
        if (plain.size() < kChannelPreamble) {
            return std::nullopt;
        }
        const auto header_size =
            (std::to_integer<std::size_t>(plain[1]) << 8U) | std::to_integer<std::size_t>(plain[2]);
        if (plain.size() < kChannelPreamble + header_size) {
            return std::nullopt;
        }
        ChannelMessage message;
        message.op = std::to_integer<std::uint8_t>(plain.front());
        message.header.assign(reinterpret_cast<const char*>(plain.data()) + kChannelPreamble, header_size);
        message.data.assign(plain.begin() + static_cast<std::ptrdiff_t>(kChannelPreamble + header_size), plain.end());
        return message;
    }

    // counter || AES-GCM(key, plaintext), as the JSON the relay routes.
    [[nodiscard]] static std::string seal_channel(std::uint64_t viewer, std::string_view type, const crypto::AesGcm& key,
                                                  std::uint64_t& counter, std::string_view aad,
                                                  const ChannelMessage& message) {
        const auto    number = ++counter;
        crypto::Bytes out;
        put_u64_be(out, number);
        const auto sealed = key.encrypt(counter_nonce(number), channel_plaintext(message), crypto::as_bytes(aad));
        out.insert(out.end(), sealed.begin(), sealed.end());
        return to_json(ChannelOutMessage{.type = std::string(type), .viewer = viewer, .sealed = crypto::base64_encode(out)});
    }

    // What the dashboard is told this viewer may do with the clipboard.
    [[nodiscard]] std::string clipboard_access(const Viewer& viewer) const {
        if (!may_read_clipboard(viewer)) {
            return "off";
        }
        return clipboard.mode == ClipboardMode::sync ? "sync" : "pull";
    }

    // counter || AES-GCM(reply key, op || text), base64: for one viewer.
    // Clipboard text, Ctrl+Alt+Del and end-process answers share the key and
    // its counter, and are told apart by `aad`.
    [[nodiscard]] static std::string seal_reply(Viewer& viewer, std::string_view aad, std::byte op,
                                                std::string_view text) {
        crypto::Bytes plain;
        plain.reserve(1 + text.size());
        plain.push_back(op);
        const auto bytes = std::as_bytes(std::span(text));
        plain.insert(plain.end(), bytes.begin(), bytes.end());
        return seal_reply_bytes(viewer, aad, plain);
    }

    [[nodiscard]] static std::string seal_reply_bytes(Viewer& viewer, std::string_view aad, const crypto::Bytes& plain) {
        const auto    counter = ++viewer.reply_counter;
        crypto::Bytes out;
        put_u64_be(out, counter);
        const auto sealed = viewer.reply_key.encrypt(counter_nonce(counter), plain, crypto::as_bytes(aad));
        out.insert(out.end(), sealed.begin(), sealed.end());
        return crypto::base64_encode(out);
    }

    // Opens counter || ciphertext from a viewer, sealed under its input key
    // with `aad`: the plaintext if it's genuine and its counter is newer
    // than any before. Input and clipboard requests share the counter.
    [[nodiscard]] static std::optional<crypto::Bytes> open_request(Viewer& viewer, std::string_view sealed,
                                                                   std::string_view aad) {
        const auto bytes = crypto::base64_decode(sealed);
        if (!bytes.has_value() || bytes->size() < 8 + crypto::gcm_tag_size) {
            return std::nullopt;
        }
        std::uint64_t counter = 0;
        for (std::size_t i = 0; i < 8; ++i) {
            counter = (counter << 8U) | std::to_integer<std::uint64_t>((*bytes)[i]);
        }
        // Each counter once, in order: the relay can't replay a keystroke.
        if (counter <= viewer.last_counter) {
            return std::nullopt;
        }
        auto plain =
            viewer.input_key.decrypt(counter_nonce(counter), std::span(*bytes).subspan(8), crypto::as_bytes(aad));
        if (!plain.has_value()) {
            return std::nullopt;
        }
        viewer.last_counter = counter;
        return plain;
    }

    void reject(std::uint64_t viewer, std::string reason) {
        spdlog::info("e2e: refusing viewer {}: {}", viewer, reason);
        send(to_json(RejectMessage{.viewer = viewer, .reason = std::move(reason)}));
    }

    // iv || AES-GCM(wrap key, key id || stream key): the stream key for
    // one viewer's eyes only.
    [[nodiscard]] std::string wrap_stream_key(const Viewer& viewer) const {
        crypto::Bytes plain;
        put_u32_be(plain, stream.id);
        plain.insert(plain.end(), stream.raw.begin(), stream.raw.end());
        crypto::Bytes iv(crypto::gcm_iv_size);
        crypto::random(iv);
        auto sealed = viewer.wrap_key.encrypt(iv, plain, crypto::as_bytes(kStreamKeyAad));
        iv.insert(iv.end(), sealed.begin(), sealed.end());
        return crypto::base64_encode(iv);
    }

    // Moves every viewer still admitted to a fresh stream key. The new key
    // goes out before the switch, and frames are sealed under the same
    // lock, so nobody gets a frame before its key.
    void rekey() {
        auto next = new_stream_key(stream.id + 1);
        std::swap(stream, next);  // wrap_stream_key reads `stream`
        for (const auto& [id, viewer] : viewers) {
            // A dev viewer never had the stream key, and isn't given one.
            if (!viewer.refused && can_view(viewer)) {
                send(to_json(StreamKeyMessage{.viewer = id, .wrapped_key = wrap_stream_key(viewer)}));
            }
        }
    }

    // Refuses a viewer that had been admitted, and moves the rest to a key
    // it doesn't have.
    void refuse(std::uint64_t id, Viewer& viewer, std::string reason) {
        if (viewer.refused) {
            return;
        }
        viewer.refused = true;
        reject(id, std::move(reason));
        rekey();
    }

    // Checks the owner's grant for this viewer. Caller holds the lock.
    [[nodiscard]] std::expected<Admission, std::string> admit(const std::string& viewer_key,
                                                              const std::optional<SignedStatement>& grant) {
        if (viewer_key == owner_key_text) {
            return Admission{.role = "owner", .analytics = true};
        }
        if (!grant.has_value()) {
            return std::unexpected("the owner hasn't signed a grant for this account");
        }
        if (!verify(*owner_key, *grant)) {
            return std::unexpected("the grant isn't signed by the owner");
        }
        const auto fields = parse_statement(grant->statement, kGrantContext);
        // Seven fields, or eight with analytics: grants signed before it
        // existed still work, and allow none.
        if (!fields.has_value() || (fields->size() != 7 && fields->size() != 8) ||
            field(*fields, "machine") != machine_id || field(*fields, "viewer") != viewer_key) {
            return std::unexpected("the grant is for someone or something else");
        }
        const auto analytics = field(*fields, "analytics");
        if (fields->size() == 8 && analytics != "0" && analytics != "1") {
            return std::unexpected("the grant is malformed");
        }
        const auto role = std::string(field(*fields, "role"));
        const auto issued = parse_int(field(*fields, "issued"));
        if ((role != "view" && role != "control" && role != "dev") || !issued.has_value()) {
            return std::unexpected("the grant is malformed");
        }
        const auto now = unix_seconds();
        std::optional<std::int64_t> not_after;
        for (const auto* name : {"not_before", "not_after"}) {
            const auto value = field(*fields, name);
            if (value == "-") {
                continue;
            }
            const auto time = parse_int(value);
            if (!time.has_value()) {
                return std::unexpected("the grant is malformed");
            }
            if (std::string_view(name) == "not_before" && now < *time) {
                return std::unexpected("this share hasn't started yet");
            }
            if (std::string_view(name) == "not_after") {
                if (now >= *time) {
                    return std::unexpected("this share has expired");
                }
                not_after = *time;
            }
        }
        if (*issued < state.get(state.latest_grant, viewer_key)) {
            return std::unexpected("a newer grant replaced this one");
        }
        if (*issued <= state.get(state.revoked, viewer_key)) {
            return std::unexpected("access was revoked");
        }
        std::optional<std::string> single_view;
        if (field(*fields, "single_view") == "1") {
            auto id = crypto::base64_encode(crypto::sha256(crypto::as_bytes(grant->statement)));
            const auto used = state.used.find(id);
            if (used != state.used.end() && now - used->second > kSingleViewGraceSeconds) {
                return std::unexpected("this one-viewing share was already used");
            }
            single_view = std::move(id);
        }
        if (*issued > state.get(state.latest_grant, viewer_key)) {
            state.latest_grant[viewer_key] = *issued;
            state.save();
        }
        return Admission{.role = role,
                         .analytics = analytics == "1",
                         .grant_issued = *issued,
                         .not_after = not_after,
                         .single_view_grant = std::move(single_view)};
    }
};

ViewerHub::ViewerHub(const MachineKey& key, std::string machine_id, std::optional<crypto::Bytes> owner_key,
                     const MachineConfig& config, Sender send)
    : impl_(std::make_unique<Impl>(key, std::move(machine_id), std::move(owner_key), config, std::move(send))) {}

ViewerHub::~ViewerHub() = default;

void ViewerHub::join(std::uint64_t viewer, const SignedStatement& request, const std::optional<SignedStatement>& grant) {
    auto& impl = *impl_;
    if (!impl.owner_key.has_value()) {
        impl.reject(viewer, "this machine was enrolled before end-to-end encryption; its owner must enroll it again");
        return;
    }
    const auto fields = parse_statement(request.statement, kJoinContext);
    if (!fields.has_value() || field(*fields, "machine") != impl.machine_id) {
        impl.reject(viewer, "malformed join request");
        return;
    }
    const auto viewer_key = public_key_field(*fields, "viewer");
    const auto ephemeral = public_key_field(*fields, "ephemeral");
    if (!viewer_key.has_value() || !ephemeral.has_value() || !verify(*viewer_key, request)) {
        impl.reject(viewer, "the join request isn't signed by its viewer");
        return;
    }
    const auto viewer_key_text = std::string(field(*fields, "viewer"));

    std::expected<Admission, std::string> admission;
    {
        const std::lock_guard lock(impl.mutex);
        admission = impl.admit(viewer_key_text, grant);
    }
    if (!admission.has_value()) {
        impl.reject(viewer, admission.error());
        return;
    }

    // The key exchange, and the machine's signature over its half: slow
    // (the TPM signs), so outside the lock frames are sealed under.
    auto exchange = crypto::ExchangeKey::generate();
    auto shared = exchange.has_value() ? exchange->agree(*ephemeral) : std::nullopt;
    if (!shared.has_value()) {
        impl.reject(viewer, "key exchange failed");
        return;
    }
    const auto join_hash = crypto::sha256(crypto::as_bytes(request.statement));
    // HKDF output is a prefix of any longer output: the first 64 bytes are
    // the input and wrap keys whatever length is asked for.
    const auto keys = crypto::hkdf_sha256(*shared, join_hash, "hawk-session-v1", 288);
    auto input_key = crypto::AesGcm::create(std::span(keys).first(32));
    auto wrap_key = crypto::AesGcm::create(std::span(keys).subspan(32, 32));
    auto reply_key = crypto::AesGcm::create(std::span(keys).subspan(64, 32));
    auto file_key = crypto::AesGcm::create(std::span(keys).subspan(96, 32));
    auto shell_key = crypto::AesGcm::create(std::span(keys).subspan(128, 32));
    auto metrics_key = crypto::AesGcm::create(std::span(keys).subspan(160, 32));
    auto audio_key = crypto::AesGcm::create(std::span(keys).subspan(192, 32));
    auto config_key = crypto::AesGcm::create(std::span(keys).subspan(224, 32));
    auto image_key = crypto::AesGcm::create(std::span(keys).subspan(256, 32));
    const auto accept = std::format("{}\nmachine={}\njoin={}\nephemeral={}\nrole={}", kAcceptContext, impl.machine_id,
                                    crypto::base64_encode(join_hash), crypto::base64_encode(exchange->public_key()),
                                    admission->role);
    const auto signature = impl.machine_key.sign(crypto::as_bytes(accept));
    if (!input_key.has_value() || !wrap_key.has_value() || !reply_key.has_value() || !file_key.has_value() ||
        !shell_key.has_value() || !metrics_key.has_value() || !audio_key.has_value() || !config_key.has_value() ||
        !image_key.has_value() || !signature.has_value()) {
        impl.reject(viewer, "the machine couldn't sign its answer");
        return;
    }

    const std::lock_guard lock(impl.mutex);
    Viewer session{
        .viewer_key = viewer_key_text,
        .role = admission->role,
        .fingerprint = fingerprint(*viewer_key),
        .input_key = std::move(*input_key),
        .wrap_key = std::move(*wrap_key),
        .reply_key = std::move(*reply_key),
        .file_key = std::move(*file_key),
        .shell_key = std::move(*shell_key),
        .metrics_key = std::move(*metrics_key),
        .audio_key = std::move(*audio_key),
        .config_key = std::move(*config_key),
        .image_key = std::move(*image_key),
        .analytics = admission->analytics,
        .grant_issued = admission->grant_issued,
        .not_after = admission->not_after,
        .single_view_grant = admission->single_view_grant,
    };
    // Asked again by a viewer already watching: whatever its input holds
    // stays recorded, so it's still released when it leaves.
    if (const auto previous = impl.viewers.find(viewer); previous != impl.viewers.end()) {
        session.held = std::move(previous->second.held);
        session.sent_input = previous->second.sent_input;
    }
    // The screen is only for roles that watch it: a dev viewer gets no
    // stream key, so frames are noise to it whatever the relay forwards.
    const auto wrapped = Impl::can_view(session) ? impl.wrap_stream_key(session) : std::string{};
    auto       clipboard = impl.clipboard_access(session);
    const bool files = impl.may_use_files(session);
    const bool shell = impl.may_use_shell(session);
    const bool analytics = impl.may_use_metrics(session);
    const bool images = impl.may_use_images(session);
    spdlog::info("e2e: viewer {} ({}) admitted as {}", viewer, session.fingerprint, admission->role);
    impl.viewers.insert_or_assign(viewer, std::move(session));
    impl.send(to_json(AcceptMessage{.viewer = viewer,
                                    .statement = accept,
                                    .signature = crypto::base64_encode(*signature),
                                    .wrapped_key = wrapped,
                                    .clipboard = std::move(clipboard),
                                    .files = files,
                                    .analytics = analytics,
                                    .shell = shell,
                                    .clipboard_images = images}));
}

std::vector<ipc::InputPacket> ViewerHub::leave(std::uint64_t viewer) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end()) {
        return {};
    }
    Viewer leaving = std::move(found->second);
    impl.viewers.erase(found);

    if (leaving.single_view_grant.has_value() && !impl.state.used.contains(*leaving.single_view_grant)) {
        impl.state.used[*leaving.single_view_grant] = unix_seconds();
        impl.state.save();
    }
    // Whoever is left moves to a key the one leaving never had.
    impl.rekey();

    // Lets go of what this viewer holds. With nobody else holding anything,
    // everything is released, which also catches a release that never
    // arrived; otherwise only what no other viewer holds too.
    std::vector<ipc::InputPacket> releases;
    if (!leaving.sent_input) {
        return releases;
    }
    const bool others_hold = std::ranges::any_of(impl.viewers, [](const auto& entry) { return !entry.second.held.empty(); });
    if (!others_hold) {
        releases.push_back(ipc::InputPacket{.kind = static_cast<std::uint8_t>(ipc::InputKind::release_all)});
        return releases;
    }
    for (const auto& held : leaving.held) {
        const bool shared =
            std::ranges::any_of(impl.viewers, [&](const auto& entry) { return entry.second.held.contains(held); });
        if (!shared) {
            releases.push_back(release_packet(held));
        }
    }
    return releases;
}

std::optional<ipc::InputPacket> ViewerHub::input(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused || !Impl::can_control(found->second)) {
        return std::nullopt;
    }
    Viewer&    session = found->second;
    const auto plain = Impl::open_request(session, sealed, kInputAad);
    if (!plain.has_value()) {
        return std::nullopt;
    }

    InputMessage event;
    const std::string json(reinterpret_cast<const char*>(plain->data()), plain->size());
    if (glz::read<glz::opts{.error_on_unknown_keys = false}>(event, json)) {
        return std::nullopt;
    }
    auto packet = to_packet(event);
    if (!packet.has_value()) {
        return std::nullopt;
    }
    const auto kind = static_cast<ipc::InputKind>(packet->kind);
    if ((kind == ipc::InputKind::mouse_move || kind == ipc::InputKind::mouse_button || kind == ipc::InputKind::wheel) &&
        ipc::is_display_id(event.display)) {
        std::ranges::copy(event.display, packet->code.begin());  // hawk-capture compares it
    }
    session.sent_input = true;
    if (const auto held = held_name(*packet); held.has_value()) {
        if (packet->down == 0) {
            session.held.erase(*held);
        } else if (session.held.size() < kMaxHeld) {
            session.held.insert(*held);
        }
    }
    return packet;
}

std::optional<ClipboardRequest> ViewerHub::clipboard(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused || !impl.may_read_clipboard(found->second)) {
        return std::nullopt;
    }
    Viewer&    session = found->second;
    const auto plain = Impl::open_request(session, sealed, kClipboardAad);
    if (!plain.has_value() || plain->empty()) {
        return std::nullopt;
    }
    const auto op = plain->front();
    const auto text = std::string_view(reinterpret_cast<const char*>(plain->data()) + 1, plain->size() - 1);
    if (op == kClipboardGet && text.empty()) {
        session.awaiting_clipboard = true;
        spdlog::info("clipboard: viewer {} ({}) asked for the clipboard", viewer, session.fingerprint);
        return ClipboardRequest{.op = ClipboardRequest::Op::get, .text = {}};
    }
    if (op == kClipboardSet && impl.may_set_clipboard(session)) {
        if (text.size() > impl.clipboard.max_size || !is_utf8(text)) {
            spdlog::warn("clipboard: viewer {} ({}) sent {} bytes that aren't text within the limit; ignored", viewer,
                         session.fingerprint, text.size());
            return std::nullopt;
        }
        spdlog::info("clipboard: viewer {} ({}) set the clipboard ({} bytes)", viewer, session.fingerprint,
                     text.size());
        return ClipboardRequest{.op = ClipboardRequest::Op::set, .text = std::string(text)};
    }
    spdlog::warn("clipboard: viewer {} ({}) asked for something its role doesn't allow; ignored", viewer,
                 session.fingerprint);
    return std::nullopt;
}

void ViewerHub::deliver_clipboard(std::string_view text, bool pushed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    if (pushed && impl.clipboard.mode != ClipboardMode::sync) {
        return;
    }
    const auto prefix = utf8_prefix(text, impl.clipboard.max_size);
    for (auto& [id, viewer] : impl.viewers) {
        if (viewer.refused || !impl.may_read_clipboard(viewer) || (!pushed && !viewer.awaiting_clipboard)) {
            continue;
        }
        viewer.awaiting_clipboard = false;
        spdlog::info("clipboard: {} viewer {} ({}) the clipboard ({} bytes)", pushed ? "pushed to" : "sent", id,
                     viewer.fingerprint, prefix.size());
        impl.send(to_json(ClipboardMessage{
            .viewer = id,
            .sealed = Impl::seal_reply(viewer, kClipboardAad, pushed ? kClipboardPush : kClipboardText, prefix)}));
    }
}

std::vector<std::uint64_t> ViewerHub::deliver_clipboard_image(bool pushed) {
    auto&                      impl = *impl_;
    const std::lock_guard      lock(impl.mutex);
    std::vector<std::uint64_t> recipients;
    if (pushed && impl.clipboard.mode != ClipboardMode::sync) {
        return recipients;
    }
    for (auto& [id, viewer] : impl.viewers) {
        if (viewer.refused || !impl.may_read_clipboard(viewer) || (!pushed && !viewer.awaiting_clipboard)) {
            continue;
        }
        viewer.awaiting_clipboard = false;
        if (impl.may_use_images(viewer) && viewer.takes_images) {
            spdlog::info("clipboard: {} viewer {} ({}) the clipboard's picture", pushed ? "pushing to" : "sending",
                         id, viewer.fingerprint);
            recipients.push_back(id);
        } else if (!pushed) {
            impl.send(to_json(ClipboardMessage{
                .viewer = id, .sealed = Impl::seal_reply(viewer, kClipboardAad, kClipboardText, {})}));
        }
    }
    return recipients;
}

std::optional<ChannelMessage> ViewerHub::clipboard_image(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_images(found->second)) {
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kClipboardImageAad);
    auto       message = plain.has_value() ? Impl::parse_channel(*plain) : std::nullopt;
    if (message.has_value() && message->op == image_op::hello) {
        found->second.takes_images = true;
        return std::nullopt;
    }
    return message;
}

std::optional<ChannelMessage> ViewerHub::clipboard_image_put(std::uint64_t viewer, std::string_view sealed,
                                                             std::string& refusal) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused) {
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kClipboardImagePutAad);
    auto       message = plain.has_value() ? Impl::parse_channel(*plain) : std::nullopt;
    if (message.has_value() && !impl.may_set_clipboard(found->second)) {
        refusal = "pasting into the machine's clipboard needs control, and the clipboard on";
    } else if (message.has_value() && !impl.may_use_images(found->second)) {
        refusal = "the machine's config keeps its clipboard to text";
    }
    if (!refusal.empty()) {
        spdlog::warn("clipboard: viewer {} sent a picture its role or the config doesn't allow; refused", viewer);
    }
    return message;
}

bool ViewerHub::send_clipboard_image(std::uint64_t viewer, const ChannelMessage& message) {
    if (message.header.size() > 0xFFFFU) {
        return false;
    }
    auto&                 impl = *impl_;
    const std::lock_guard order(impl.image_send_mutex);
    std::unique_lock      lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_images(found->second) || !found->second.takes_images) {
        return false;
    }
    Viewer&    session = found->second;
    const auto json = Impl::seal_channel(viewer, "clipboard_image", session.image_key, session.image_counter,
                                         kClipboardImageAad, message);
    // Outside the main lock, as with shells; still inside the ordering one.
    lock.unlock();
    impl.send(json);
    return true;
}

bool ViewerHub::send_clipboard_image_reply(std::uint64_t viewer, const ChannelMessage& message) {
    if (message.header.size() > 0xFFFFU) {
        return false;
    }
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused) {
        return false;
    }
    // Under the lock, as clipboard text and Ctrl+Alt+Del answers are: they
    // share the reply key's counter, so they leave in the order numbered.
    const auto sealed = Impl::seal_reply_bytes(found->second, kClipboardImageReplyAad, Impl::channel_plaintext(message));
    impl.send(to_json(ChannelOutMessage{.type = "clipboard_image_reply", .viewer = viewer, .sealed = sealed}));
    return true;
}

std::optional<ChannelMessage> ViewerHub::file(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_files(found->second)) {
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kFileAad);
    return plain.has_value() ? Impl::parse_channel(*plain) : std::nullopt;
}

bool ViewerHub::send_file(std::uint64_t viewer, const ChannelMessage& message) {
    if (message.header.size() > 0xFFFFU) {
        return false;
    }
    auto&            impl = *impl_;
    std::unique_lock lock(impl.mutex);
    const auto       found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_files(found->second)) {
        return false;
    }
    Viewer&    session = found->second;
    const auto json = Impl::seal_channel(viewer, "file", session.file_key, session.file_counter, kFileAad, message);
    // Sent outside the lock: a chunk takes a while on a slow link, and the
    // capture thread seals frames under this lock. File messages are only
    // ever sent from FileTransfers' one thread, so they stay in order.
    lock.unlock();
    impl.send(json);
    return true;
}

std::optional<ChannelMessage> ViewerHub::shell(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_shell(found->second)) {
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kShellAad);
    return plain.has_value() ? Impl::parse_channel(*plain) : std::nullopt;
}

bool ViewerHub::send_shell(std::uint64_t viewer, const ChannelMessage& message) {
    if (message.header.size() > 0xFFFFU) {
        return false;
    }
    auto&                 impl = *impl_;
    const std::lock_guard order(impl.shell_send_mutex);
    std::unique_lock      lock(impl.mutex);
    const auto       found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_shell(found->second)) {
        return false;
    }
    Viewer&    session = found->second;
    const auto json = Impl::seal_channel(viewer, "shell", session.shell_key, session.shell_counter, kShellAad, message);
    // Outside the main lock, as with files; still inside the ordering one.
    lock.unlock();
    impl.send(json);
    return true;
}

std::optional<ChannelMessage> ViewerHub::metrics(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_metrics(found->second)) {
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kMetricsAad);
    return plain.has_value() ? Impl::parse_channel(*plain) : std::nullopt;
}

bool ViewerHub::send_metrics(std::uint64_t viewer, const ChannelMessage& message) {
    if (message.header.size() > 0xFFFFU) {
        return false;
    }
    auto&            impl = *impl_;
    std::unique_lock lock(impl.mutex);
    const auto       found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_metrics(found->second)) {
        return false;
    }
    Viewer&    session = found->second;
    const auto json =
        Impl::seal_channel(viewer, "metrics", session.metrics_key, session.metrics_counter, kMetricsAad, message);
    // Outside the lock, as with files: only MetricsChannel's one thread
    // sends these, so they stay in order.
    lock.unlock();
    impl.send(json);
    return true;
}

std::optional<ViewerHub::ShellOwner> ViewerHub::shell_owner(std::uint64_t viewer) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !impl.may_use_shell(found->second)) {
        return std::nullopt;
    }
    const Viewer& session = found->second;
    return ShellOwner{.key = session.viewer_key,
                      .grant_issued = session.grant_issued,
                      .not_after = session.not_after,
                      .single_view = session.single_view_grant.has_value()};
}

bool ViewerHub::may_keep_shell(const ShellOwner& owner) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    if (owner.grant_issued == 0) {
        // Enrolled again by someone else meanwhile, it's nobody's.
        return owner.key == impl.owner_key_text;
    }
    if (owner.grant_issued <= impl.state.get(impl.state.revoked, owner.key) ||
        (owner.not_after.has_value() && unix_seconds() >= *owner.not_after)) {
        return false;
    }
    return std::ranges::none_of(impl.viewers, [&](const auto& entry) {
        const Viewer& viewer = entry.second;
        return viewer.viewer_key == owner.key && viewer.grant_issued >= owner.grant_issued &&
               !impl.may_use_shell(viewer);
    });
}

bool ViewerHub::may_open_system_shell(std::uint64_t viewer) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    return found != impl.viewers.end() && impl.may_use_shell(found->second) && found->second.role == "owner";
}

bool ViewerHub::has_control(std::uint64_t viewer) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    return found != impl.viewers.end() && !found->second.refused && Impl::can_control(found->second);
}

std::string ViewerHub::fingerprint_of(std::uint64_t viewer) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    return found == impl.viewers.end() ? std::string{} : found->second.fingerprint;
}

void ViewerHub::apply_revocations(const std::vector<SignedStatement>& revocations) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    if (!impl.owner_key.has_value()) {
        return;
    }
    bool changed = false;
    for (const auto& revocation : revocations) {
        const auto fields = parse_statement(revocation.statement, kRevokeContext);
        if (!fields.has_value() || fields->size() != 3 || field(*fields, "machine") != impl.machine_id ||
            !verify(*impl.owner_key, revocation)) {
            spdlog::warn("e2e: ignoring a revocation that isn't the owner's, or isn't for this machine");
            continue;
        }
        const auto viewer_key = std::string(field(*fields, "viewer"));
        const auto issued = parse_int(field(*fields, "issued"));
        if (!issued.has_value() || *issued <= impl.state.get(impl.state.revoked, viewer_key)) {
            continue;
        }
        impl.state.revoked[viewer_key] = *issued;
        changed = true;
    }
    if (!changed) {
        return;
    }
    impl.state.save();
    for (auto& [id, viewer] : impl.viewers) {
        if (viewer.role != "owner" && viewer.grant_issued <= impl.state.get(impl.state.revoked, viewer.viewer_key)) {
            impl.refuse(id, viewer, "access was revoked");
        }
    }
}

void ViewerHub::check_expiry() {
    auto&      impl = *impl_;
    const auto now = std::chrono::steady_clock::now();
    const std::lock_guard lock(impl.mutex);
    if (now - impl.last_expiry_check < std::chrono::seconds(1)) {
        return;
    }
    impl.last_expiry_check = now;
    const auto unix_now = unix_seconds();
    for (auto& [id, viewer] : impl.viewers) {
        if (viewer.not_after.has_value() && unix_now >= *viewer.not_after) {
            impl.refuse(id, viewer, "this share has expired");
        }
    }
}

crypto::Bytes ViewerHub::seal_frame(std::span<const std::byte> access_unit, bool keyframe,
                                    std::chrono::microseconds timestamp, bool audio) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    auto&                 stream = impl.stream;
    if (!stream.cipher.has_value()) {
        return {};
    }
    crypto::Bytes frame;
    frame.reserve(kFrameAadSize + crypto::gcm_iv_size + access_unit.size() + crypto::gcm_tag_size);
    frame.push_back(kFrameKindEncrypted);
    frame.push_back((keyframe ? kFrameKeyframeFlag : std::byte{0}) | (audio ? kFrameAudioFlag : std::byte{0}));
    const auto ticks = static_cast<std::uint64_t>(timestamp.count());
    for (std::size_t i = 0; i < sizeof(ticks); ++i) {
        frame.push_back(static_cast<std::byte>((ticks >> (8 * i)) & 0xFFU));
    }
    put_u32_be(frame, stream.id);
    stream.frames += 1;
    const auto nonce = counter_nonce(stream.frames);
    const auto sealed = stream.cipher->encrypt(nonce, access_unit, std::span(frame).first(kFrameAadSize));
    if (sealed.empty()) {
        return {};
    }
    frame.insert(frame.end(), nonce.begin(), nonce.end());
    frame.insert(frame.end(), sealed.begin(), sealed.end());
    return frame;
}

std::optional<PowerAction> ViewerHub::power(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !Impl::may_use_power(found->second)) {
        spdlog::warn("power: viewer {} asked for a power action its role doesn't allow; ignored", viewer);
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kPowerAad);
    if (!plain.has_value() || plain->size() != 1) {
        return std::nullopt;
    }
    const auto action = to_power_action(std::to_integer<std::uint8_t>(plain->front()));
    if (action.has_value()) {
        spdlog::info("power: viewer {} ({}) asked to {}", viewer, found->second.fingerprint, to_string(*action));
    }
    return action;
}

bool ViewerHub::audio_devices(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused || !Impl::can_view(found->second)) {
        return false;
    }
    return Impl::open_request(found->second, sealed, kAudioListAad).has_value();
}

std::optional<std::string> ViewerHub::audio_select(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused || !Impl::can_control(found->second)) {
        spdlog::warn("audio: viewer {} asked to choose the output device, which its role doesn't allow; ignored",
                     viewer);
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kAudioSelectAad);
    if (!plain.has_value()) {
        return std::nullopt;
    }
    std::string id(reinterpret_cast<const char*>(plain->data()), plain->size());
    spdlog::info("audio: viewer {} ({}) chose the output device {}", viewer, found->second.fingerprint,
                 id.empty() ? "(default)" : id);
    return id;
}

bool ViewerHub::send_audio(std::uint64_t viewer, const ChannelMessage& message) {
    if (message.header.size() > 0xFFFFU) {
        return false;
    }
    auto&            impl = *impl_;
    std::unique_lock lock(impl.mutex);
    const auto       found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused || !Impl::can_view(found->second)) {
        return false;
    }
    Viewer&    session = found->second;
    const auto json = Impl::seal_channel(viewer, "audio", session.audio_key, session.audio_counter, kAudioAad, message);
    // Outside the lock, as with metrics: only the relay thread sends these.
    lock.unlock();
    impl.send(json);
    return true;
}

bool ViewerHub::config_get(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !Impl::may_read_config(found->second)) {
        return false;
    }
    return Impl::open_request(found->second, sealed, kConfigGetAad).has_value();
}

std::optional<std::string> ViewerHub::config_set(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !Impl::may_change_config(found->second)) {
        spdlog::warn("config: viewer {} asked to change the config, which only the owner may; ignored", viewer);
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kConfigSetAad);
    if (!plain.has_value()) {
        return std::nullopt;
    }
    return std::string(reinterpret_cast<const char*>(plain->data()), plain->size());
}

bool ViewerHub::may_change_config(std::uint64_t viewer) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    return found != impl.viewers.end() && Impl::may_change_config(found->second);
}

bool ViewerHub::send_config(std::uint64_t viewer, const ChannelMessage& message) {
    if (message.header.size() > 0xFFFFU) {
        return false;
    }
    auto&            impl = *impl_;
    std::unique_lock lock(impl.mutex);
    const auto       found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !Impl::may_read_config(found->second)) {
        return false;
    }
    Viewer&    session = found->second;
    const auto json =
        Impl::seal_channel(viewer, "config", session.config_key, session.config_counter, kConfigAad, message);
    // Outside the lock, as with audio: only the relay thread sends these.
    lock.unlock();
    impl.send(json);
    return true;
}

std::optional<QualityPreset> ViewerHub::quality(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused || !Impl::can_control(found->second)) {
        spdlog::warn("quality: viewer {} asked for a quality preset, which its role doesn't allow; ignored", viewer);
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kQualityAad);
    if (!plain.has_value()) {
        return std::nullopt;
    }
    const auto preset = parse_quality(std::string_view(reinterpret_cast<const char*>(plain->data()), plain->size()));
    if (!preset.has_value()) {
        spdlog::warn("quality: viewer {} asked for a preset there isn't; ignored", viewer);
        return std::nullopt;
    }
    spdlog::info("quality: viewer {} ({}) chose {}", viewer, found->second.fingerprint, to_string(*preset));
    return preset;
}

std::optional<std::string> ViewerHub::display(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused || !Impl::can_control(found->second)) {
        spdlog::warn("displays: viewer {} asked for another display, which its role doesn't allow; ignored", viewer);
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kDisplayAad);
    if (!plain.has_value()) {
        return std::nullopt;
    }
    std::string id(reinterpret_cast<const char*>(plain->data()), plain->size());
    if (!ipc::is_display_id(id)) {
        spdlog::warn("displays: viewer {} asked for a display there can't be; ignored", viewer);
        return std::nullopt;
    }
    spdlog::info("displays: viewer {} ({}) chose {}", viewer, found->second.fingerprint, id);
    return id;
}

bool ViewerHub::sas(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused || !Impl::can_control(found->second)) {
        spdlog::warn("sas: viewer {} asked for Ctrl+Alt+Del, which its role doesn't allow; ignored", viewer);
        return false;
    }
    if (!Impl::open_request(found->second, sealed, kSasAad).has_value()) {
        return false;
    }
    spdlog::info("sas: viewer {} ({}) pressed Ctrl+Alt+Del", viewer, found->second.fingerprint);
    return true;
}

void ViewerHub::send_sas_result(std::uint64_t viewer, std::string_view error) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused) {
        return;
    }
    const auto sealed = Impl::seal_reply(found->second, kSasAad, error.empty() ? kSasSent : kSasFailed,
                                         utf8_prefix(error, kMaxSasError));
    impl.send(to_json(ChannelOutMessage{.type = "sas", .viewer = viewer, .sealed = sealed}));
}

std::optional<EndProcessRequest> ViewerHub::end_process(std::uint64_t viewer, std::string_view sealed) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || !Impl::may_end_processes(found->second)) {
        spdlog::warn("processes: viewer {} asked to end a process, which its role doesn't allow; ignored", viewer);
        return std::nullopt;
    }
    const auto plain = Impl::open_request(found->second, sealed, kEndProcessAad);
    if (!plain.has_value()) {
        return std::nullopt;
    }
    EndProcessBody body;
    const std::string_view json(reinterpret_cast<const char*>(plain->data()), plain->size());
    if (glz::read<glz::opts{.error_on_unknown_keys = false}>(body, json)) {
        spdlog::warn("processes: viewer {} sent a malformed request to end a process; ignored", viewer);
        return std::nullopt;
    }
    spdlog::info("processes: viewer {} ({}) asked to end PID {}", viewer, found->second.fingerprint, body.pid);
    return EndProcessRequest{.target = {.pid = body.pid, .started = body.started},
                             .owner = found->second.role == "owner"};
}

void ViewerHub::send_end_process_result(std::uint64_t viewer, const ProcessTarget& target,
                                        const EndProcessOutcome& outcome) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    const auto            found = impl.viewers.find(viewer);
    if (found == impl.viewers.end() || found->second.refused) {
        return;
    }
    EndProcessReply reply{.pid = target.pid,
                          .started = target.started,
                          .name = std::string(utf8_prefix(outcome.name, kMaxEndProcessName)),
                          .error = std::string(utf8_prefix(outcome.error, kMaxEndProcessError))};
    auto json = to_json(reply);
    if (json.size() > kMaxEndProcessReply) {
        // A name escaped past the room left: the dashboard knows it anyway.
        reply.name.clear();
        json = to_json(reply);
    }
    const auto sealed =
        Impl::seal_reply(found->second, kEndProcessAad, outcome.ended ? kEndProcessEnded : kEndProcessFailed, json);
    impl.send(to_json(ChannelOutMessage{.type = "end_process", .viewer = viewer, .sealed = sealed}));
}

void ViewerHub::set_clipboard(const ClipboardConfig& clipboard) {
    auto&                 impl = *impl_;
    const std::lock_guard lock(impl.mutex);
    impl.clipboard = clipboard;
}

}  // namespace hawk::service
