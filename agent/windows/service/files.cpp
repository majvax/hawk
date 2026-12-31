#include "files.hpp"

#include "accounts.hpp"
#include "drop.hpp"
#include "file_names.hpp"
#include "folder.hpp"
#include "may.hpp"
#include "win_util.hpp"

#include <windows.h>
#include <knownfolders.h>
#include <shlobj.h>
#include <userenv.h>
#include <wtsapi32.h>

#include <glaze/glaze.hpp>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cwctype>
#include <deque>
#include <format>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <thread>
#include <utility>
#include <variant>
#include <vector>

namespace hawk::service {

namespace {

using win::Impersonation;
using win::UniqueHandle;
using win::to_utf8;
using win::to_wide;
using win::user_token;
using Owner = std::shared_ptr<const win::Account>;

// What one chunk carries, and how many may be unacknowledged at once:
// half a megabyte in flight per transfer, whatever the link.
constexpr std::size_t kChunkSize = 64 * 1024;
constexpr std::size_t kWindowChunks = 8;
// Transfers one viewer may have going each way, and the machine overall.
constexpr std::size_t kMaxPerViewer = 2;
constexpr std::size_t kMaxTransfers = 6;
// Places one viewer may have files on their way to, and files that go to one.
constexpr std::size_t kMaxPlaces = 4;
constexpr std::size_t kMaxPlaced = 200;
// A download whose viewer stopped acknowledging is given up on; an upload
// whose viewer stopped sending is closed (its partial file stays).
constexpr auto kDownloadTimeout = std::chrono::seconds(20);
constexpr auto kUploadTimeout = std::chrono::minutes(2);
// After that it's looked again whether there still is such an account.
constexpr auto kOwnerKept = std::chrono::minutes(1);
// Partial files nobody came back for are cleaned up when the directory is
// next listed.
constexpr auto kStalePartial = std::chrono::hours(24 * 7);
// The listing has to fit one message header.
constexpr std::size_t kMaxListingBytes = 60 * 1024;
constexpr std::size_t kMaxListed = 1000;
constexpr std::size_t kMaxIdLength = 40;

using Clock = std::chrono::steady_clock;

[[nodiscard]] std::string hex(std::span<const std::byte> bytes) {
    std::string text;
    for (const auto byte : bytes) {
        text += std::format("{:02x}", std::to_integer<unsigned>(byte));
    }
    return text;
}

[[nodiscard]] bool is_valid_id(std::string_view id) {
    return !id.empty() && id.size() <= kMaxIdLength && std::ranges::all_of(id, [](char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '-';
    });
}

[[nodiscard]] std::uint64_t file_time_to_unix(FILETIME time) {
    const auto ticks = (static_cast<std::uint64_t>(time.dwHighDateTime) << 32U) | time.dwLowDateTime;
    constexpr std::uint64_t kEpochDifference = 116444736000000000ULL;  // 1601 -> 1970, in 100 ns
    return ticks < kEpochDifference ? 0 : (ticks - kEpochDifference) / 10000000ULL;
}

// SHA-256 of a file from its start, leaving the position at `then`.
[[nodiscard]] std::optional<crypto::Sha256Digest> hash_file(HANDLE file, std::uint64_t then) {
    LARGE_INTEGER zero{};
    if (SetFilePointerEx(file, zero, nullptr, FILE_BEGIN) == FALSE) {
        return std::nullopt;
    }
    crypto::Sha256Stream   hash;
    std::vector<std::byte> buffer(1024 * 1024);
    for (;;) {
        DWORD read = 0;
        if (ReadFile(file, buffer.data(), static_cast<DWORD>(buffer.size()), &read, nullptr) == FALSE) {
            return std::nullopt;
        }
        if (read == 0) {
            break;
        }
        hash.update(std::span(buffer).first(read));
    }
    LARGE_INTEGER position{};
    position.QuadPart = static_cast<LONGLONG>(then);
    if (SetFilePointerEx(file, position, nullptr, FILE_BEGIN) == FALSE) {
        return std::nullopt;
    }
    return hash.finish();
}

// --- message headers ---------------------------------------------------------

struct RequestHeader {
    std::string   id;
    std::string   name;
    std::uint64_t size = 0;
    std::string   sha256;  // base64
    bool          folder = false;
    std::uint64_t offset = 0;
    std::uint64_t received = 0;
    // aim and drop only.
    double                   x = 0;
    double                   y = 0;
    std::string              display;
    std::vector<std::string> names;
    // Whose drop folder it's about; the signed-in user's for those two.
    std::optional<std::string> account;
};

struct ReplyHeader {
    std::string                  id;
    std::optional<std::uint64_t> offset;
    std::optional<std::uint64_t> received;
    std::optional<std::uint64_t> size;
    std::optional<std::string>   name;
    std::optional<std::string>   sha256;
    std::optional<std::string>   message;
};

struct ListedFile {
    std::string   name;
    std::uint64_t size = 0;
    std::uint64_t modified = 0;  // unix seconds
};

struct Listing {
    std::string             dir;
    std::vector<ListedFile> files;
    // Whether this viewer may have files dropped on the screen.
    bool places = false;
    // Whether it takes whole folders: since this version, always.
    bool folders = true;
    // Whose they are, and whose this viewer could ask for.
    std::string               account = {};
    std::vector<win::Offered> accounts = {};
    // Why there's no folder to list, if so.
    std::optional<std::string> problem = {};
};

}  // namespace

}  // namespace hawk::service

template <>
struct glz::meta<hawk::service::RequestHeader> {
    using T                     = hawk::service::RequestHeader;
    static constexpr auto value = object("id", &T::id, "name", &T::name, "size", &T::size, "sha256", &T::sha256,
                                         "folder", &T::folder, "offset", &T::offset, "received", &T::received, "x", &T::x, "y", &T::y, "display",
                                         &T::display, "names", &T::names, "account", &T::account);
};

template <>
struct glz::meta<hawk::service::ReplyHeader> {
    using T                     = hawk::service::ReplyHeader;
    static constexpr auto value = object("id", &T::id, "offset", &T::offset, "received", &T::received, "size",
                                         &T::size, "name", &T::name, "sha256", &T::sha256, "message", &T::message);
};

template <>
struct glz::meta<hawk::service::ListedFile> {
    using T                     = hawk::service::ListedFile;
    static constexpr auto value = object("name", &T::name, "size", &T::size, "modified", &T::modified);
};

template <>
struct glz::meta<hawk::service::Listing> {
    using T                     = hawk::service::Listing;
    static constexpr auto value = object("dir", &T::dir, "files", &T::files, "places", &T::places,
                                         "folders", &T::folders, "account", &T::account, "accounts", &T::accounts,
                                         "problem", &T::problem);
};

namespace hawk::service {

namespace {

template <typename Header>
[[nodiscard]] std::string to_json(const Header& header) {
    auto json = glz::write_json(header);
    return json.has_value() ? *json : std::string{};
}

// What a viewer is a transfer for, and its id.
using TransferKey = std::pair<std::uint64_t, std::string>;

struct Upload {
    Owner                owner;
    std::wstring         dir;
    std::wstring         partial;
    std::wstring         name;
    bool                 folder = false;  // packed (folder.hpp)
    std::uint64_t        size = 0;
    std::uint64_t        received = 0;
    crypto::Sha256Digest sha256{};
    UniqueHandle         file;
    Clock::time_point    last_activity = Clock::now();
};

struct Download {
    std::string       name;
    UniqueHandle      file;
    std::uint64_t     size = 0;
    std::uint64_t     sent = 0;
    std::uint64_t     acked = 0;
    Clock::time_point last_ack = Clock::now();
};

struct Unpacking {
    Owner        owner;
    FolderUnpack folder;

    Unpacking(const Owner& whose, win::UniqueHandle token, const Upload& packed)
        : owner(whose), folder(std::move(token), packed.dir, packed.partial, packed.name) {}
};

// An account that's signed in for a while, as that takes a moment.
struct Kept {
    Owner             owner;
    // What it was signed in with, if that was a password. Others who may use the
    // account don't get what that opens on the network.
    std::shared_ptr<void> token;
    Clock::time_point since = Clock::now();
};

// Files on their way to a place on the screen.
struct Placing {
    PlacedDrop  drop;
    std::size_t count = 0;  // 0 until they've been given to it
};

struct Request {
    std::uint64_t viewer = 0;
    ChannelMessage   message;
};

struct Drop {
    std::uint64_t viewer = 0;
};

}  // namespace

struct FileTransfers::Impl {
    FilesConfig config;
    ViewerHub&  hub;

    std::mutex                               mutex;
    std::condition_variable                  wake;
    std::deque<std::variant<Request, Drop>>  queue;
    bool                                     stopping = false;
    std::atomic<bool>                        primary_only = false;

    // Worker thread only.
    std::map<TransferKey, Upload>   uploads;
    std::map<TransferKey, Download> downloads;
    std::map<TransferKey, Placing>  places;
    // Folders that have arrived. They go on without their viewer.
    std::map<TransferKey, Unpacking> unpacks;
    // Those asked for by name.
    std::map<std::pair<std::string, void*>, Kept> owners;

    std::jthread worker;

    Impl(FilesConfig files, ViewerHub& viewer_hub) : config(std::move(files)), hub(viewer_hub) {
        worker = std::jthread([this] { run(); });
    }

    ~Impl() {
        {
            const std::lock_guard lock(mutex);
            stopping = true;
        }
        wake.notify_all();
        worker.join();
    }

    Impl(const Impl&) = delete;
    Impl& operator=(const Impl&) = delete;
    Impl(Impl&&) = delete;
    Impl& operator=(Impl&&) = delete;

    void push(std::variant<Request, Drop> event) {
        {
            const std::lock_guard lock(mutex);
            queue.push_back(std::move(event));
        }
        wake.notify_one();
    }

    void run() {
        for (;;) {
            std::deque<std::variant<Request, Drop>> events;
            {
                std::unique_lock lock(mutex);
                // Only an open download needs waking for: its window drains
                // as acks arrive, and those come through the queue.
                const bool finishing =
                    !unpacks.empty() ||
                    std::ranges::any_of(places, [](const auto& each) { return each.second.count != 0; });
                wake.wait_for(lock, std::chrono::milliseconds(finishing ? 50 : 500),
                              [this] { return stopping || !queue.empty(); });
                if (stopping) {
                    break;
                }
                std::swap(events, queue);
            }
            for (auto& event : events) {
                if (auto* request = std::get_if<Request>(&event)) {
                    serve(request->viewer, request->message);
                } else {
                    forget_viewer(std::get<Drop>(event).viewer);
                }
            }
            pump();
            settle();
            name_folders();
            expire();
        }
        uploads.clear();
        downloads.clear();
        places.clear();
        unpacks.clear();
    }

    // --- replies --------------------------------------------------------------

    void reply(std::uint64_t viewer, std::uint8_t op, const auto& header, std::span<const std::byte> data = {}) {
        ChannelMessage message{.op = op, .header = to_json(header), .data = {data.begin(), data.end()}};
        hub.send_file(viewer, message);
    }

    void fail(std::uint64_t viewer, const std::string& id, std::string message) {
        spdlog::info("files: viewer {} ({}): {}", viewer, hub.fingerprint_of(viewer), message);
        reply(viewer, file_op::error, ReplyHeader{.id = id, .message = std::move(message)});
    }

    // --- the user's side of things ---------------------------------------------

    // The drop directory, created if it isn't there. Resolved as the user:
    // their Downloads folder, or their environment in a configured path.
    [[nodiscard]] std::optional<std::wstring> drop_dir(HANDLE token) const {
        std::wstring dir;
        if (config.drop_dir.empty()) {
            PWSTR downloads = nullptr;
            if (FAILED(SHGetKnownFolderPath(FOLDERID_Downloads, KF_FLAG_DEFAULT, token, &downloads))) {
                return std::nullopt;
            }
            dir = std::wstring(downloads) + L"\\Hawk";
            CoTaskMemFree(downloads);
        } else {
            const auto configured = to_wide(config.drop_dir);
            if (!configured.has_value()) {
                return std::nullopt;
            }
            std::array<wchar_t, 32768> expanded{};
            if (ExpandEnvironmentStringsForUserW(token, configured->c_str(), expanded.data(),
                                                 static_cast<DWORD>(expanded.size())) == FALSE) {
                return std::nullopt;
            }
            dir = expanded.data();
        }
        while (!dir.empty() && (dir.back() == L'\\' || dir.back() == L'/')) {
            dir.pop_back();
        }
        const Impersonation as_user(token);
        if (!as_user.ok()) {
            return std::nullopt;
        }
        if (CreateDirectoryW(dir.c_str(), nullptr) == FALSE && GetLastError() != ERROR_ALREADY_EXISTS) {
            return std::nullopt;
        }
        const DWORD attributes = GetFileAttributesW(dir.c_str());
        if (attributes == INVALID_FILE_ATTRIBUTES || (attributes & FILE_ATTRIBUTE_DIRECTORY) == 0) {
            return std::nullopt;
        }
        return dir;
    }

    // The account and its directory for one request, or why not.
    [[nodiscard]] std::expected<std::pair<Owner, std::wstring>, std::string> owner_and_dir(
        const As& as, const std::shared_ptr<void>& token) {
        Owner      owner;
        const auto key = std::pair(as.name, token.get());
        if (const auto kept = owners.find(key); !as.is_user() && kept != owners.end()) {
            owner = kept->second.owner;
        } else {
            auto account = win::account_of(as, token);
            if (!account.has_value()) {
                return std::unexpected(std::move(account.error()));
            }
            owner = std::make_shared<const win::Account>(std::move(*account));
            if (!as.is_user()) {
                owners.insert_or_assign(key, Kept{.owner = owner, .token = token});
            }
        }
        auto dir = drop_dir(owner->token.get());
        if (!dir.has_value()) {
            return std::unexpected(std::string("the machine's drop folder isn't available"));
        }
        return std::pair{std::move(owner), std::move(*dir)};
    }

    // The same, or a reply saying why not.
    [[nodiscard]] std::optional<std::pair<Owner, std::wstring>> user_and_dir(std::uint64_t viewer, const std::string& id,
                                                                             const As& as) {
        const auto who = hub.who(viewer);
        auto       context = owner_and_dir(as, who.has_value() ? who->token_of(as) : nullptr);
        if (!context.has_value()) {
            fail(viewer, id, std::move(context.error()));
            return std::nullopt;
        }
        return std::move(*context);
    }

    // --- requests ---------------------------------------------------------------

    // Empty for what takes none of its own.
    [[nodiscard]] static std::string_view permission_for(std::uint8_t op) {
        switch (op) {
            case file_op::list:
                return may::files_see;
            case file_op::offer:
            case file_op::chunk:
                return may::files_send;
            case file_op::fetch:
            case file_op::ack:
                return may::files_get;
            default:
                return {};
        }
    }

    [[nodiscard]] bool may_drop(std::uint64_t viewer) { return hub.may(viewer, may::files_drop); }

    void serve(std::uint64_t viewer, const ChannelMessage& message) {
        RequestHeader header;
        if (glz::read<glz::opts{.error_on_unknown_keys = false}>(header, message.header)) {
            return;
        }
        if (message.op != file_op::list && !is_valid_id(header.id)) {
            return;
        }
        const auto as = As::parse(header.account);
        if (!as.has_value() || as->is_system()) {
            fail(viewer, header.id, "files are one of this machine's users', and never SYSTEM's");
            return;
        }
        const auto who = hub.who(viewer);
        if (!who.has_value()) {
            return;
        }
        if (const auto needed = permission_for(message.op); !needed.empty() && !who->may_as(needed, *as)) {
            if (message.op == file_op::list) {
                // What else it says is for sending, too.
                hub.send_file(viewer, ChannelMessage{.op = file_op::listing,
                                                     .header = to_json(empty_listing(*who, *as)),
                                                     .data = {}});
            } else {
                fail(viewer, header.id, "you may not do that with this machine's files");
            }
            return;
        }
        switch (message.op) {
            case file_op::list:
                list(viewer, *who, *as);
                break;
            case file_op::offer:
                offer(viewer, header, *as);
                break;
            case file_op::chunk:
                chunk(viewer, header, message.data);
                break;
            case file_op::fetch:
                fetch(viewer, header, *as);
                break;
            case file_op::ack:
                ack(viewer, header);
                break;
            case file_op::cancel:
                cancel(viewer, header.id);
                break;
            case file_op::aim:
                aim(viewer, header);
                break;
            case file_op::drop:
                drop(viewer, header);
                break;
            default:
                break;
        }
    }

    [[nodiscard]] static Listing empty_listing(const Admission& who, const As& as) {
        return Listing{.dir = {},
                       .files = {},
                       .places = who.may(may::files_drop),
                       .folders = true,
                       .account = as.text(),
                       .accounts = win::offered(who, {may::files_see, may::files_get, may::files_send}, false),
                       .problem = {}};
    }

    void list(std::uint64_t viewer, const Admission& who, const As& as) {
        auto       listing = empty_listing(who, as);
        const auto say = [&](std::string problem) {
            listing.problem = std::move(problem);
            hub.send_file(viewer, ChannelMessage{.op = file_op::listing, .header = to_json(listing), .data = {}});
        };
        auto context = owner_and_dir(as, who.token_of(as));
        if (!context.has_value()) {
            say(std::move(context.error()));
            return;
        }
        const auto&         owner = context->first;
        const auto&         dir = context->second;
        const Impersonation as_user(owner->token.get());
        if (!as_user.ok()) {
            say("couldn't act as that account");
            return;
        }

        listing.dir = to_utf8(dir);
        WIN32_FIND_DATAW found{};
        HANDLE search = FindFirstFileExW((dir + L"\\*").c_str(), FindExInfoBasic, &found, FindExSearchNameMatch,
                                         nullptr, FIND_FIRST_EX_LARGE_FETCH);
        if (search != INVALID_HANDLE_VALUE) {
            const auto now = std::chrono::system_clock::now();
            do {
                const std::wstring_view name(found.cFileName);
                if ((found.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) ==
                        FILE_ATTRIBUTE_DIRECTORY &&
                    name.starts_with(kPartialPrefix) && name.ends_with(kUnpackingSuffix)) {
                    const auto made = std::chrono::seconds(file_time_to_unix(found.ftLastWriteTime));
                    if (now - std::chrono::system_clock::time_point(made) > kStalePartial) {
                        remove_folder(dir + L"\\" + std::wstring(name));
                    }
                    continue;
                }
                if ((found.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
                    continue;
                }
                const auto modified = file_time_to_unix(found.ftLastWriteTime);
                if (name.starts_with(kPartialPrefix) && name.ends_with(kPartialSuffix)) {
                    const auto age = now - std::chrono::system_clock::time_point(std::chrono::seconds(modified));
                    if (age > kStalePartial) {
                        DeleteFileW((dir + L"\\" + std::wstring(name)).c_str());
                    }
                    continue;
                }
                if (listing.files.size() < kMaxListed) {
                    listing.files.push_back(ListedFile{
                        .name = to_utf8(name),
                        .size = (static_cast<std::uint64_t>(found.nFileSizeHigh) << 32U) | found.nFileSizeLow,
                        .modified = modified,
                    });
                }
            } while (FindNextFileW(search, &found) != FALSE);
            FindClose(search);
        }
        std::ranges::sort(listing.files, [](const auto& a, const auto& b) { return a.modified > b.modified; });
        auto json = to_json(listing);
        while (json.size() > kMaxListingBytes && !listing.files.empty()) {
            listing.files.resize(listing.files.size() * 3 / 4);
            json = to_json(listing);
        }
        hub.send_file(viewer, ChannelMessage{.op = file_op::listing, .header = std::move(json), .data = {}});
    }

    [[nodiscard]] std::size_t count_for(const auto& transfers, std::uint64_t viewer) const {
        return static_cast<std::size_t>(
            std::ranges::count_if(transfers, [viewer](const auto& entry) { return entry.first.first == viewer; }));
    }

    [[nodiscard]] std::size_t total() const { return uploads.size() + downloads.size() + unpacks.size(); }

    void offer(std::uint64_t viewer, const RequestHeader& header, const As& as) {
        const TransferKey key{viewer, header.id};
        uploads.erase(key);  // offered again: start over from the partial file
        unpacks.erase(key);
        if (header.size > config.max_size) {
            fail(viewer, header.id, std::format("that's more than the {} bytes this machine takes", config.max_size));
            return;
        }
        const auto sha256 = crypto::base64_decode(header.sha256);
        auto       name = sanitize_name(header.name);
        if (!sha256.has_value() || sha256->size() != crypto::sha256_size || !name.has_value()) {
            fail(viewer, header.id, "malformed offer");
            return;
        }
        if (count_for(uploads, viewer) + count_for(unpacks, viewer) >= kMaxPerViewer || total() >= kMaxTransfers) {
            fail(viewer, header.id, "too many transfers at once; wait for one to finish");
            return;
        }
        auto context = user_and_dir(viewer, header.id, as);
        if (!context.has_value()) {
            return;
        }
        auto& [owner, dir] = *context;

        // Named by what's in it, so the same file offered again (after a
        // dropped connection, from another tab) finds what already arrived.
        crypto::Bytes identity(sha256->begin(), sha256->end());
        for (int shift = 56; shift >= 0; shift -= 8) {
            identity.push_back(static_cast<std::byte>((header.size >> shift) & 0xFFU));
        }
        const auto   identity_hash = crypto::sha256(identity);
        const auto   tag = hex(std::span(identity_hash).first(16));
        std::wstring partial = dir + L"\\" + std::wstring(kPartialPrefix) + std::wstring(tag.begin(), tag.end()) +
                               std::wstring(kPartialSuffix);
        if (std::ranges::any_of(uploads, [&](const auto& entry) { return entry.second.partial == partial; }) ||
            std::ranges::any_of(unpacks, [&](const auto& entry) { return entry.second.folder.packed() == partial; })) {
            fail(viewer, header.id, "this file is already being sent");
            return;
        }

        UniqueHandle file;
        {
            const Impersonation as_user(owner->token.get());
            if (!as_user.ok()) {
                fail(viewer, header.id, "couldn't act as that account");
                return;
            }
            file.reset(CreateFileW(partial.c_str(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ, nullptr,
                                   OPEN_ALWAYS, FILE_ATTRIBUTE_HIDDEN, nullptr));
        }
        if (!file) {
            fail(viewer, header.id, std::format("couldn't create the file (Win32 error {})", GetLastError()));
            return;
        }
        LARGE_INTEGER existing{};
        GetFileSizeEx(file.get(), &existing);
        auto offset = static_cast<std::uint64_t>(existing.QuadPart);
        if (offset > header.size) {
            offset = 0;
        }
        LARGE_INTEGER position{};
        position.QuadPart = static_cast<LONGLONG>(offset);
        if (SetFilePointerEx(file.get(), position, nullptr, FILE_BEGIN) == FALSE || SetEndOfFile(file.get()) == FALSE) {
            fail(viewer, header.id, "couldn't prepare the file");
            return;
        }

        Upload upload{.owner = owner,
                      .dir = dir,
                      .partial = std::move(partial),
                      .name = std::move(*name),
                      .folder = header.folder,
                      .size = header.size,
                      .received = offset,
                      .sha256 = {},
                      .file = std::move(file)};
        std::ranges::copy(*sha256, upload.sha256.begin());
        if (offset > 0) {
            spdlog::info("files: viewer {} ({}) resumes \"{}\" at {} of {} bytes", viewer, hub.fingerprint_of(viewer),
                         to_utf8(upload.name), offset, header.size);
        }
        auto& stored = uploads.insert_or_assign(key, std::move(upload)).first->second;
        reply(viewer, file_op::accepted, ReplyHeader{.id = header.id, .offset = offset});
        if (stored.received == stored.size) {
            finish_upload(key);
        }
    }

    void chunk(std::uint64_t viewer, const RequestHeader& header, std::span<const std::byte> data) {
        const TransferKey key{viewer, header.id};
        const auto        found = uploads.find(key);
        if (found == uploads.end()) {
            return;  // cancelled, or timed out: the viewer offers it again
        }
        Upload& upload = found->second;
        if (header.offset != upload.received || data.size() > kChunkSize || data.size() > upload.size - upload.received) {
            uploads.erase(found);
            fail(viewer, header.id, "a piece arrived out of place; send the file again to resume");
            return;
        }
        if (!write_all(upload.file.get(), data)) {
            uploads.erase(found);
            fail(viewer, header.id, std::format("writing the file failed (Win32 error {})", GetLastError()));
            return;
        }
        upload.received += data.size();
        upload.last_activity = Clock::now();
        reply(viewer, file_op::progress, ReplyHeader{.id = header.id, .received = upload.received});
        if (upload.received == upload.size) {
            finish_upload(key);
        }
    }

    // Everything arrived: check it's what was offered, and give it its name.
    void finish_upload(const TransferKey& key) {
        auto node = uploads.extract(key);
        if (node.empty()) {
            return;
        }
        const auto& [viewer, id] = key;
        Upload&     upload = node.mapped();
        const auto  digest = hash_file(upload.file.get(), upload.size);
        upload.file.reset();

        const Owner owner = upload.owner;
        const Impersonation as_user(owner->token.get());
        if (!as_user.ok()) {
            fail(viewer, id, "couldn't act as that account");
            return;
        }
        if (!digest.has_value() || !crypto::equal(*digest, upload.sha256)) {
            DeleteFileW(upload.partial.c_str());
            fail(viewer, id, "the file didn't arrive intact; send it again");
            return;
        }
        if (upload.folder) {
            HANDLE token = nullptr;
            if (DuplicateTokenEx(owner->token.get(), TOKEN_ALL_ACCESS, nullptr, SecurityImpersonation, TokenPrimary,
                                 &token) == FALSE) {
                fail(viewer, id, "couldn't act as that account");
                return;
            }
            unpacks.try_emplace(key, owner, UniqueHandle(token), upload);
            spdlog::info("files: viewer {} ({}) sent the folder \"{}\" ({} bytes, sha256 {})", viewer,
                         hub.fingerprint_of(viewer), to_utf8(upload.name), upload.size, hex(upload.sha256));
            return;
        }
        const auto name = free_name(upload.dir, upload.name);
        if (!name.has_value() ||
            MoveFileExW(upload.partial.c_str(), (upload.dir + L"\\" + *name).c_str(), MOVEFILE_WRITE_THROUGH) == FALSE) {
            fail(viewer, id, std::format("couldn't save the file (Win32 error {})", GetLastError()));
            return;
        }
        SetFileAttributesW((upload.dir + L"\\" + *name).c_str(), FILE_ATTRIBUTE_NORMAL);
        spdlog::info("files: viewer {} ({}) sent \"{}\" ({} bytes, sha256 {})", viewer, hub.fingerprint_of(viewer),
                     to_utf8(*name), upload.size, hex(upload.sha256));
        reply(viewer, file_op::done, ReplyHeader{.id = id, .name = to_utf8(*name)});
    }

    void fetch(std::uint64_t viewer, const RequestHeader& header, const As& as) {
        const TransferKey key{viewer, header.id};
        downloads.erase(key);  // asked again: start over from its offset
        // Only a name exactly as the listing gave it: nothing that could
        // reach out of the drop directory, and none of our partial files.
        const auto name = sanitize_name(header.name);
        if (!name.has_value() || to_utf8(*name) != header.name) {
            fail(viewer, header.id, "no such file");
            return;
        }
        if (count_for(downloads, viewer) >= kMaxPerViewer || total() >= kMaxTransfers) {
            fail(viewer, header.id, "too many transfers at once; wait for one to finish");
            return;
        }
        auto context = user_and_dir(viewer, header.id, as);
        if (!context.has_value()) {
            return;
        }
        auto& [owner, dir] = *context;
        UniqueHandle file;
        {
            const Impersonation as_user(owner->token.get());
            if (!as_user.ok()) {
                fail(viewer, header.id, "couldn't act as that account");
                return;
            }
            file.reset(CreateFileW((dir + L"\\" + *name).c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                                   OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr));
        }
        BY_HANDLE_FILE_INFORMATION info{};
        if (!file || GetFileInformationByHandle(file.get(), &info) == FALSE ||
            (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
            fail(viewer, header.id, "no such file");
            return;
        }
        const auto size = (static_cast<std::uint64_t>(info.nFileSizeHigh) << 32U) | info.nFileSizeLow;
        if (size > config.max_size) {
            fail(viewer, header.id, std::format("that's more than the {} bytes this machine sends", config.max_size));
            return;
        }
        if (header.offset > size) {
            fail(viewer, header.id, "the file changed since; download it again");
            return;
        }
        const auto digest = hash_file(file.get(), header.offset);
        if (!digest.has_value()) {
            fail(viewer, header.id, "couldn't read the file");
            return;
        }
        reply(viewer, file_op::meta,
              ReplyHeader{.id = header.id, .size = size, .sha256 = crypto::base64_encode(*digest)});
        if (header.offset == size) {
            log_download(viewer, header.name, size, *digest);
            return;
        }
        if (header.offset == 0) {
            log_download(viewer, header.name, size, *digest);
        }
        downloads.insert_or_assign(key, Download{.name = header.name,
                                                 .file = std::move(file),
                                                 .size = size,
                                                 .sent = header.offset,
                                                 .acked = header.offset,
                                                 .last_ack = Clock::now()});
    }

    void log_download(std::uint64_t viewer, const std::string& name, std::uint64_t size,
                      const crypto::Sha256Digest& digest) {
        spdlog::info("files: viewer {} ({}) fetches \"{}\" ({} bytes, sha256 {})", viewer, hub.fingerprint_of(viewer),
                     name, size, hex(digest));
    }

    void ack(std::uint64_t viewer, const RequestHeader& header) {
        const auto found = downloads.find(TransferKey{viewer, header.id});
        if (found == downloads.end()) {
            return;
        }
        Download& download = found->second;
        download.acked = std::clamp(header.received, download.acked, download.sent);
        download.last_ack = Clock::now();
        if (download.acked == download.size) {
            downloads.erase(found);
        }
    }

    void cancel(std::uint64_t viewer, const std::string& id) {
        const TransferKey key{viewer, id};
        if (auto node = uploads.extract(key); !node.empty()) {
            node.mapped().file.reset();
            if (const Impersonation as_user(node.mapped().owner->token.get()); as_user.ok()) {
                DeleteFileW(node.mapped().partial.c_str());
            }
            spdlog::info("files: viewer {} cancelled sending \"{}\"", viewer, to_utf8(node.mapped().name));
        }
        if (const auto found = unpacks.find(key); found != unpacks.end()) {
            const auto packed = found->second.folder.packed();
            const auto owner = found->second.owner;
            unpacks.erase(found);
            if (const Impersonation as_user(owner->token.get()); as_user.ok()) {
                DeleteFileW(packed.c_str());
            }
        }
        downloads.erase(key);
    }

    void aim(std::uint64_t viewer, const RequestHeader& header) {
        const TransferKey key{viewer, header.id};
        places.erase(key);
        if (!may_drop(viewer)) {
            fail(viewer, header.id, "you may not drop files on this machine's screen");
            return;
        }
        if (count_for(places, viewer) >= kMaxPlaces) {
            fail(viewer, header.id, "too many files are being dropped at once");
            return;
        }
        const auto token = user_token();
        if (!token) {
            fail(viewer, header.id, std::string(win::kNobody));
            return;
        }
        auto aimed = PlacedDrop::aim(token.get(), header.x, header.y, header.display, primary_only);
        if (!aimed.has_value()) {
            fail(viewer, header.id, std::move(aimed.error()));
            return;
        }
        places.emplace(key, Placing{.drop = std::move(*aimed)});
    }

    void drop(std::uint64_t viewer, const RequestHeader& header) {
        const auto found = places.find(TransferKey{viewer, header.id});
        if (found != places.end() && (header.names.empty() || !may_drop(viewer))) {
            places.erase(found);
            return;
        }
        if (found == places.end()) {
            fail(viewer, header.id, "the machine no longer knows where they were let go");
            return;
        }
        if (found->second.count != 0) {
            return;
        }
        if (header.names.size() > kMaxPlaced) {
            places.erase(found);
            fail(viewer, header.id, "too many files to drop at once");
            return;
        }
        auto context = user_and_dir(viewer, header.id, As{});
        if (!context.has_value()) {
            places.erase(found);
            return;
        }
        // As with fetch: names as the listing gives them, and nothing else.
        std::vector<std::wstring> paths;
        for (const auto& each : header.names) {
            const auto name = sanitize_name(each);
            if (!name.has_value() || to_utf8(*name) != each) {
                places.erase(found);
                fail(viewer, header.id, "no such file");
                return;
            }
            paths.push_back(context->second + L"\\" + *name);
        }
        found->second.drop.drop(paths);
        found->second.count = paths.size();
    }

    // Tells viewers how their drops went.
    void settle() {
        for (auto it = places.begin(); it != places.end();) {
            const auto& [viewer, id] = it->first;
            const auto result = it->second.count == 0 ? std::nullopt : it->second.drop.result();
            if (!result.has_value()) {
                ++it;
                continue;
            }
            switch (*result) {
                case ipc::DropResult::dropped:
                    spdlog::info("files: viewer {} ({}) dropped {} on the screen", viewer, hub.fingerprint_of(viewer),
                                 it->second.count);
                    reply(viewer, file_op::dropped, ReplyHeader{.id = id});
                    break;
                case ipc::DropResult::refused:
                    fail(viewer, id, "what's there takes no files");
                    break;
                case ipc::DropResult::changed:
                    fail(viewer, id, "something else is there now");
                    break;
                case ipc::DropResult::failed:
                    fail(viewer, id, "Windows wouldn't take them there");
                    break;
            }
            it = places.erase(it);
        }
    }

    // Tells viewers what the folders that are unpacked are called.
    void name_folders() {
        for (auto it = unpacks.begin(); it != unpacks.end();) {
            const auto& [viewer, id] = it->first;
            const auto result = it->second.folder.result();
            if (!result.has_value()) {
                ++it;
                continue;
            }
            if (result->has_value()) {
                spdlog::info("files: the folder from viewer {} is \"{}\"", viewer, to_utf8(**result));
                reply(viewer, file_op::done, ReplyHeader{.id = id, .name = to_utf8(**result)});
            } else {
                fail(viewer, id, result->error());
            }
            it = unpacks.erase(it);
        }
    }

    void forget_viewer(std::uint64_t viewer) {
        std::erase_if(places, [viewer](const auto& entry) { return entry.first.first == viewer; });
        std::erase_if(uploads, [viewer](const auto& entry) { return entry.first.first == viewer; });
        std::erase_if(downloads, [viewer](const auto& entry) { return entry.first.first == viewer; });
    }

    // Keeps every download's window full.
    void pump() {
        std::vector<std::byte> buffer(kChunkSize);
        for (auto it = downloads.begin(); it != downloads.end();) {
            auto& [key, download] = *it;
            bool  gone = false;
            while (download.sent < download.size && download.sent - download.acked < kWindowChunks * kChunkSize) {
                const auto want = static_cast<DWORD>(std::min<std::uint64_t>(kChunkSize, download.size - download.sent));
                DWORD      read = 0;
                if (ReadFile(download.file.get(), buffer.data(), want, &read, nullptr) == FALSE || read != want) {
                    fail(key.first, key.second, "the file changed while it was being sent");
                    gone = true;
                    break;
                }
                const ChannelMessage message{.op = file_op::data,
                                          .header = to_json(ReplyHeader{.id = key.second, .offset = download.sent}),
                                          .data = {buffer.begin(), buffer.begin() + read}};
                if (!hub.send_file(key.first, message)) {
                    gone = true;
                    break;
                }
                download.sent += read;
            }
            it = gone ? downloads.erase(it) : std::next(it);
        }
    }

    void expire() {
        const auto now = Clock::now();
        for (auto it = downloads.begin(); it != downloads.end();) {
            if (it->second.sent > it->second.acked && now - it->second.last_ack > kDownloadTimeout) {
                fail(it->first.first, it->first.second, "the download stalled; retry to resume it");
                it = downloads.erase(it);
            } else {
                ++it;
            }
        }
        std::erase_if(owners, [now](const auto& entry) { return now - entry.second.since > kOwnerKept; });
        std::erase_if(uploads, [now](const auto& entry) { return now - entry.second.last_activity > kUploadTimeout; });
    }
};

FileTransfers::FileTransfers(FilesConfig config, ViewerHub& hub)
    : impl_(std::make_unique<Impl>(std::move(config), hub)) {}

FileTransfers::~FileTransfers() = default;

void FileTransfers::handle(std::uint64_t viewer, ChannelMessage message) {
    impl_->push(Request{.viewer = viewer, .message = std::move(message)});
}

void FileTransfers::set_primary_only(bool primary_only) {
    impl_->primary_only = primary_only;
}

void FileTransfers::drop_viewer(std::uint64_t viewer) {
    impl_->push(Drop{.viewer = viewer});
}

}  // namespace hawk::service
